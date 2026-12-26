//! A change to the books and the webhook deliveries that tell of it are saved together.

use app::events::{JournalPosted, now_iso8601};
use app::jobs::DeliverWebhookJob;
use app::models::User;
use app::webhooks::WebhookService;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use laravel::{broadcast, db, queue};
use serde_json::Value;

#[path = "support/external_database.rs"]
mod external_database;
use external_database::raw_postgres::PgConnection;
#[path = "../database/migrations/2027_02_01_000051_find_webhook_deliveries_without_a_job.rs"]
mod find_deliveries_without_a_job;

/// A business with a webhook for every event.
async fn shop(app: &Application) -> laravel::Result<(User, Uuid)> {
    let owner = User::factory().create().await?;
    let created = app
        .post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "Shop", "slug": "shop" }))
        .await;
    created.assert_status(201);
    app.post("/w/shop/webhooks")
        .acting_as(&owner)
        .json(json!({ "url": "https://hooks.example.test/books", "events": ["*"] }))
        .await
        .assert_status(201);
    let ws_id = created.json()["workspace"]["id"].as_str().expect("an ID").parse();
    Ok((owner, ws_id.expect("a UUID")))
}

async fn account(app: &Application, owner: &User, number: &str) -> Value {
    let accounts = app.get("/w/shop/accounts").acting_as(owner).await.json();
    let accounts = accounts["accounts"].as_array().expect("accounts");
    let account = accounts.iter().find(|account| account["account_number"] == number);
    account.expect("the account")["id"].clone()
}

async fn post_a_sale(app: &Application, owner: &User) -> laravel::Result<()> {
    let (bank, sales) = (account(app, owner, "10200").await, account(app, owner, "40100").await);
    app.post("/w/shop/transactions")
        .acting_as(owner)
        .json(json!({
            "entry_date": "2026-12-01",
            "transaction_type": "journal",
            "description": "Sale",
            "post": true,
            "lines": [
                { "account_id": bank, "debit": "10.00", "credit": "0" },
                { "account_id": sales, "debit": "0", "credit": "10.00" },
            ],
        }))
        .await
        .assert_status(201);
    Ok(())
}

/// The event, the status, and whether the job still has to reach the queue.
async fn deliveries() -> laravel::Result<Vec<String>> {
    db::query!(
        "SELECT concat_ws(' ', event_name, status, CASE WHEN queue_again_at IS NOT NULL THEN 'without a job' END)
         FROM webhook_deliveries ORDER BY 1"
    )
    .select_as()
    .await
}

async fn queued_jobs() -> laravel::Result<i64> {
    let count: Option<i64> = db::query!("SELECT COUNT(*) FROM jobs WHERE queue = 'webhooks'")
        .scalar()
        .await?;
    Ok(count.unwrap_or(0))
}

fn journal_posted(workspace_id: Uuid) -> JournalPosted {
    JournalPosted {
        workspace_id,
        journal_id: str::uuid(),
        entry_number: "JE-1".into(),
        entry_date: "2026-12-01".into(),
        transaction_type: "journal".into(),
        occurred_at: now_iso8601(),
    }
}

/// Runs `scenario` in a database of its own, with its jobs in that database.
async fn in_own_database(
    scenario: impl AsyncFnOnce(Application, PgConnection) -> laravel::Result<()>,
) -> laravel::Result<()> {
    let (_, database) = external_database::migrated_app("webhook_deliveries").await?;
    let url = external_database::database_url(&database)?;
    let external_app = app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("DATABASE_URL", url.as_str()),
            ("ADMIN_DATABASE_URL", &url),
            ("QUEUE_CONNECTION", "database"),
        ])
        .create();
    let connection = PgConnection::connect(&url).await?;
    let app = external_app.clone();
    let outcome = external_app.scope(async move || scenario(app, connection).await).await;
    external_database::drop_database(database).await?;
    outcome
}

#[laravel::test]
async fn a_delivery_is_saved_or_undone_with_its_change(app: Application) -> laravel::Result<()> {
    let (_, ws_id) = shop(&app).await?;
    let queue = queue::fake();

    let undone: laravel::Result<()> = db::transaction(async |_| {
        journal_posted(ws_id).dispatch().await?;
        assert_eq!(deliveries().await?, ["journal.posted pending without a job"]);
        Err(laravel::Error::msg("the change is refused"))
    })
    .await;
    assert!(undone.is_err());
    assert!(deliveries().await?.is_empty());
    queue.assert_nothing_pushed();

    db::transaction(async |_| {
        journal_posted(ws_id).dispatch().await?;
        queue.assert_nothing_pushed();
        Ok(())
    })
    .await?;
    assert_eq!(deliveries().await?, ["journal.posted pending"]);
    queue.assert_pushed_times::<DeliverWebhookJob>(1);
    Ok(())
}

#[laravel::test]
async fn an_import_makes_one_delivery_for_each_entry(app: Application) -> laravel::Result<()> {
    let (owner, _) = shop(&app).await?;
    let queue = queue::fake();
    let rows: Vec<Value> = (1..=3)
        .map(|n| json!({ "row": n, "date": "2026-12-01", "amount": format!("-{n}.00"), "description": format!("Fuel {n}") }))
        .collect();
    app.post("/w/shop/transactions/import/bank/commit")
        .acting_as(&owner)
        .json(json!({
            "bank_account_id": account(&app, &owner, "10200").await,
            "default_category_id": account(&app, &owner, "60200").await,
            "date_format": "YYYY-MM-DD",
            "positive_is_inflow": true,
            "post": true,
            "rows": rows,
        }))
        .await
        .assert_successful();

    assert_eq!(deliveries().await?, ["journal.posted pending"; 3]);
    queue.assert_pushed_times::<DeliverWebhookJob>(3);
    Ok(())
}

#[laravel::test]
async fn a_change_is_saved_while_the_queue_is_down_and_its_delivery_is_queued_later(
    _app: Application,
) -> laravel::Result<()> {
    in_own_database(async |app, mut database| {
        let (owner, _) = shop(&app).await?;
        let _live_updates = broadcast::fake();
        database.batch("ALTER TABLE jobs RENAME TO jobs_away").await?;
        post_a_sale(&app, &owner).await?;
        app.assert_database_has("journal_headers", json!({ "status": "posted" }))
            .await;
        assert_eq!(deliveries().await?, ["journal.posted pending without a job"]);
        database.batch("ALTER TABLE jobs_away RENAME TO jobs").await?;

        assert_eq!(WebhookService::queue_waiting_deliveries().await?, 0, "not due yet");
        database
            .batch("UPDATE webhook_deliveries SET queue_again_at = now() - interval '1 second'")
            .await?;
        assert_eq!(WebhookService::queue_waiting_deliveries().await?, 1);
        assert_eq!(queued_jobs().await?, 1);
        assert_eq!(deliveries().await?, ["journal.posted pending"]);
        assert_eq!(WebhookService::queue_waiting_deliveries().await?, 0, "queued once");
        Ok(())
    })
    .await
}

#[laravel::test]
async fn two_runs_at_once_queue_each_delivery_once(_app: Application) -> laravel::Result<()> {
    in_own_database(async |app, mut other_run| {
        let (owner, _) = shop(&app).await?;
        post_a_sale(&app, &owner).await?;
        post_a_sale(&app, &owner).await?;
        other_run
            .batch(
                "DELETE FROM jobs;
                 UPDATE webhook_deliveries SET queue_again_at = now() - interval '1 second'",
            )
            .await?;
        other_run.batch("BEGIN").await?;
        other_run
            .batch(
                "UPDATE webhook_deliveries SET queue_again_at = now() + interval '5 minutes'
                 WHERE id = (SELECT id FROM webhook_deliveries LIMIT 1)",
            )
            .await?;

        assert_eq!(WebhookService::queue_waiting_deliveries().await?, 1, "the other row");
        other_run.batch("COMMIT").await?;
        assert_eq!(WebhookService::queue_waiting_deliveries().await?, 0);
        assert_eq!(queued_jobs().await?, 1);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn the_migration_ends_old_deliveries_and_queues_new_ones(app: Application) -> laravel::Result<()> {
    let (_, ws_id) = shop(&app).await?;
    let rows: Vec<String> = db::transaction(async |tx| {
        db::query!(tx, "ALTER TABLE webhook_deliveries DROP COLUMN queue_again_at")
            .statement()
            .await?;
        db::query!(
            tx,
            "INSERT INTO webhook_deliveries
                 (id, workspace_id, webhook_endpoint_id, event_name, payload, status, attempt_count, updated_at)
             SELECT gen_random_uuid(), {ws_id}, e.id, old.name, '{{}}', old.status, old.attempts,
                    now() - make_interval(hours => old.hours)
             FROM webhook_endpoints e, (VALUES
                 ('a new', 'pending', 0, 1),
                 ('b tried', 'pending', 2, 1),
                 ('c old', 'pending', 0, 30),
                 ('d sent', 'delivered', 1, 30)
             ) AS old (name, status, attempts, hours)"
        )
        .insert()
        .await?;
        find_deliveries_without_a_job::migrate(tx).await?;
        db::query!(
            tx,
            "SELECT concat_ws(', ', event_name, status, CASE WHEN queue_again_at > now() THEN 'queued again' END, last_error)
             FROM webhook_deliveries ORDER BY event_name"
        )
        .select_as()
        .await
    })
    .await?;

    assert_eq!(
        rows,
        [
            "a new, pending, queued again",
            "b tried, pending",
            "c old, failed, This delivery did not finish. Replay it to try again.",
            "d sent, delivered",
        ]
    );
    Ok(())
}
