//! What happens to an outgoing webhook delivery after an event queues it.

use app::jobs::DeliverWebhookJob;
use app::models::{User, WorkspaceRole};
use app::tenancy::with_workspace_context;
use app::webhooks::{WebhookService, hmac_sha256, sign_payload, verify_signature};
use laravel::db;
use laravel::hash;
use laravel::http::client;
use laravel::queue;
use laravel::str::{self, Uuid};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

#[path = "support/external_database.rs"]
mod external_database;
use external_database::finish_once_waited_for;
use external_database::raw_postgres::{PgConnection, query_scalar};

/// An address set aside for documentation, so that no test looks up a name.
const RECEIVER: &str = "https://203.0.113.10/books-3f9a";

struct Webhook {
    owner: User,
    workspace_id: Uuid,
    slug: String,
    endpoint_id: Uuid,
    signing_secret: String,
}

async fn owner_of_business(slug: &str) -> laravel::Result<(User, Uuid)> {
    let password = hash::make("password123").await?;
    let email = format!("{slug}@example.com");
    let user_id: i64 = db::query!(
        "INSERT INTO users (name, email, password, email_verified_at, created_at, updated_at)
         VALUES ('Webhook Owner', {email}, {password}, now(), now(), now())
         RETURNING id"
    )
    .insert_returning_id()
    .await?
    .expect("user id");
    let (workspace_id, member_id) = (str::uuid(), str::uuid());
    let slug = slug.to_string();
    db::query!(
        "INSERT INTO workspaces (id, name, slug, functional_currency, timezone, created_by)
         VALUES ({workspace_id}, 'Webhook Co', {slug}, 'PHP', 'Asia/Manila', {user_id})"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         VALUES ({member_id}, {workspace_id}, {user_id}, 'owner')"
    )
    .insert()
    .await?;
    Ok((User::find_or_fail(user_id as u64).await?, workspace_id))
}

async fn add_active_webhooks(workspace_id: Uuid, count: i32) -> laravel::Result<()> {
    db::query!(
        "INSERT INTO webhook_endpoints (id, workspace_id, url, secret_hash, signing_secret_encrypted, secret_last4, events)
         SELECT gen_random_uuid(), {workspace_id}, {RECEIVER}, 'hash', 'sealed', 'last', ARRAY['journal.posted']
         FROM generate_series(1, {count})"
    )
    .insert()
    .await?;
    Ok(())
}

/// Commits the colleague's open transaction once two requests wait for a lock.
async fn commit_once_two_wait(colleague: &mut PgConnection) -> laravel::Result<()> {
    for _ in 0..500 {
        // A transaction keeps seeing the connections of its first look, unless it clears them.
        colleague.batch("SELECT pg_stat_clear_snapshot()").await?;
        let waiting: i64 = query_scalar(
            "SELECT COUNT(*) FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_one(colleague)
        .await?;
        if waiting == 2 {
            return Ok(colleague.batch("COMMIT").await?);
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    Err(laravel::Error::msg("two requests never waited at the same time"))
}

async fn webhook(app: &Application, slug: &str) -> laravel::Result<Webhook> {
    let (owner, workspace_id) = owner_of_business(slug).await?;
    let created = app
        .post(format!("/w/{slug}/webhooks"))
        .acting_as(&owner)
        .json(json!({ "url": RECEIVER, "events": ["journal.posted"] }))
        .await;
    created.assert_status(201);
    Ok(Webhook {
        owner,
        workspace_id,
        slug: slug.to_string(),
        endpoint_id: created.json()["endpoint"]["id"].as_str().unwrap().parse().unwrap(),
        signing_secret: created.json()["signing_secret"].as_str().unwrap().to_string(),
    })
}

impl Webhook {
    async fn queue_delivery(&self) -> laravel::Result<Uuid> {
        let entry_id = str::uuid().to_string();
        let payload = json!({ "entry_id": entry_id });
        let queued = WebhookService::enqueue_for_event(self.workspace_id, "journal.posted", payload).await?;
        assert_eq!(queued, 1);
        Ok(
            db::query!("SELECT id FROM webhook_deliveries WHERE payload->'data'->>'entry_id' = {entry_id}")
                .scalar()
                .await?
                .expect("delivery"),
        )
    }

    async fn deliver(&self, delivery_id: Uuid) -> laravel::Result<()> {
        DeliverWebhookJob {
            workspace_id: self.workspace_id,
            delivery_id,
        }
        .handle()
        .await
    }

    async fn replay(&self, app: &Application, delivery_id: Uuid) -> TestResponse {
        app.post(format!(
            "/w/{}/webhooks/{}/deliveries/{delivery_id}/replay",
            self.slug, self.endpoint_id
        ))
        .acting_as(&self.owner)
        .json(json!({}))
        .await
    }
}

#[derive(Debug, db::FromRow)]
struct DeliveryState {
    status: String,
    attempt_count: i32,
    last_http_status: Option<i16>,
    last_error: Option<String>,
    next_retry_at: Option<Timestamp>,
}

async fn state(delivery_id: Uuid) -> laravel::Result<DeliveryState> {
    Ok(db::query!(
        "SELECT status, attempt_count, last_http_status, last_error, next_retry_at
         FROM webhook_deliveries WHERE id = {delivery_id}"
    )
    .select_one_as()
    .await?
    .expect("delivery"))
}

/// The app with jobs in the database, where a test can run the worker itself.
fn with_database_queue() -> Application {
    app::testing::configure()
        .with_env("QUEUE_CONNECTION", "database")
        .create()
}

async fn work_webhooks(app: &Application) {
    app.command("queue:work --queue webhooks --stop-when-empty")
        .await
        .assert_successful();
}

#[laravel::test]
async fn each_failed_try_waits_longer_and_the_fifth_is_the_last(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let _http = client::fake().with("203.0.113.10/*", 503);
    let webhook = webhook(&app, "wd-waits").await?;
    let delivery = webhook.queue_delivery().await?;

    let mut waits = Vec::new();
    for attempt in 1..=4 {
        assert!(webhook.deliver(delivery).await.is_err());
        let row = state(delivery).await?;
        assert_eq!((row.status.as_str(), row.attempt_count), ("pending", attempt));
        assert_eq!(row.last_http_status, Some(503));
        assert_eq!(row.last_error.as_deref(), Some("Webhook target returned HTTP 503"));
        let next_retry_at = row
            .next_retry_at
            .expect("a waiting delivery says when it is tried again");
        waits.push(next_retry_at.as_second() - Timestamp::now().as_second());
    }
    assert!(waits[0] >= 10, "{waits:?}");
    assert!(waits.is_sorted_by(|earlier, later| earlier < later), "{waits:?}");

    assert!(webhook.deliver(delivery).await.is_err());
    let row = state(delivery).await?;
    assert_eq!((row.status.as_str(), row.attempt_count), ("failed", 5));
    assert_eq!(row.next_retry_at, None);
    Ok(())
}

#[laravel::test(app = with_database_queue)]
async fn the_queue_holds_a_failed_delivery_until_the_shown_time(app: Application) -> laravel::Result<()> {
    let http = client::fake().with("203.0.113.10/*", 503);
    let webhook = webhook(&app, "wd-held").await?;
    let delivery = webhook.queue_delivery().await?;

    work_webhooks(&app).await;

    http.assert_sent_count(1);
    let shown = state(delivery).await?.next_retry_at.expect("next try");
    let held_until: Timestamp = db::query!("SELECT available_at FROM jobs WHERE queue = 'webhooks'")
        .scalar()
        .await?
        .expect("the job waits in the queue");
    assert!(
        (held_until.as_second() - shown.as_second()).abs() <= 5,
        "{held_until} {shown}"
    );
    Ok(())
}

#[laravel::test]
async fn a_replayed_delivery_has_all_its_tries_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let _http = client::fake().with("203.0.113.10/*", 500);
    let webhook = webhook(&app, "wd-replay").await?;
    let delivery = webhook.queue_delivery().await?;
    for _ in 1..=5 {
        assert!(webhook.deliver(delivery).await.is_err());
    }
    assert_eq!(state(delivery).await?.status, "failed");

    webhook.replay(&app, delivery).await.assert_status(200);
    assert!(webhook.deliver(delivery).await.is_err());

    let row = state(delivery).await?;
    assert_eq!((row.status.as_str(), row.attempt_count), ("pending", 1));
    assert!(row.next_retry_at.is_some());
    Ok(())
}

#[laravel::test(app = with_database_queue)]
async fn a_delivery_whose_job_gives_up_says_so_and_can_be_replayed(app: Application) -> laravel::Result<()> {
    let http = client::fake();
    let webhook = webhook(&app, "wd-gives-up").await?;
    let endpoint_id = webhook.endpoint_id;
    db::query!(
        "UPDATE webhook_endpoints SET signing_secret_encrypted = 'sealed with another key' WHERE id = {endpoint_id}"
    )
    .update()
    .await?;
    let delivery = webhook.queue_delivery().await?;

    for _ in 1..=5 {
        assert_eq!(state(delivery).await?.status, "pending");
        db::query!("UPDATE jobs SET available_at = now()").update().await?;
        work_webhooks(&app).await;
    }

    http.assert_nothing_sent();
    let row = state(delivery).await?;
    assert_eq!(row.status, "failed");
    assert_eq!(
        row.last_error.as_deref(),
        Some("This delivery did not finish. Replay it to try again.")
    );
    webhook.replay(&app, delivery).await.assert_status(200);
    assert_eq!(state(delivery).await?.status, "pending");
    Ok(())
}

#[laravel::test]
async fn giving_up_changes_only_a_delivery_that_still_waits(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let _http = client::fake().with("203.0.113.10/*", client::sequence().push(200).push(410));
    let webhook = webhook(&app, "wd-settled").await?;
    let workspace_id = webhook.workspace_id;
    let (delivered, refused) = (webhook.queue_delivery().await?, webhook.queue_delivery().await?);
    webhook.deliver(delivered).await?;
    webhook.deliver(refused).await?;

    for delivery_id in [delivered, refused] {
        with_workspace_context(workspace_id, None, WorkspaceRole::Owner, async move |_ctx| {
            WebhookService::abandon_delivery(workspace_id, delivery_id).await
        })
        .await?;
    }

    let row = state(delivered).await?;
    assert_eq!((row.status.as_str(), row.last_error), ("delivered", None));
    let row = state(refused).await?;
    assert_eq!(row.last_error.as_deref(), Some("Webhook target returned HTTP 410"));
    Ok(())
}

#[laravel::test]
async fn giving_up_keeps_the_reason_of_the_last_try(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let _http = client::fake().with("203.0.113.10/*", 503);
    let webhook = webhook(&app, "wd-reason").await?;
    let workspace_id = webhook.workspace_id;
    let delivery = webhook.queue_delivery().await?;
    assert!(webhook.deliver(delivery).await.is_err());

    with_workspace_context(workspace_id, None, WorkspaceRole::Owner, async move |_ctx| {
        WebhookService::abandon_delivery(workspace_id, delivery).await
    })
    .await?;

    let row = state(delivery).await?;
    assert_eq!((row.status.as_str(), row.next_retry_at), ("failed", None));
    assert_eq!(row.last_error.as_deref(), Some("Webhook target returned HTTP 503"));
    Ok(())
}

#[laravel::test]
async fn a_late_try_leaves_a_delivered_delivery_as_it_is(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let http = client::fake().with("203.0.113.10/*", client::sequence().push(200).push(500));
    let webhook = webhook(&app, "wd-late").await?;
    let delivery = webhook.queue_delivery().await?;
    webhook.deliver(delivery).await?;

    webhook.deliver(delivery).await?;

    http.assert_sent_count(1);
    let row = state(delivery).await?;
    assert_eq!((row.status.as_str(), row.attempt_count), ("delivered", 1));
    assert_eq!(row.last_http_status, Some(200));
    Ok(())
}

#[laravel::test]
async fn a_business_has_at_most_twenty_active_webhooks(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, workspace_id) = owner_of_business("wd-limit").await?;
    let create = async || {
        app.post("/w/wd-limit/webhooks")
            .acting_as(&owner)
            .json(json!({ "url": RECEIVER, "events": ["journal.posted"] }))
            .await
    };
    let set_active = async |id: &str, is_active: bool| {
        app.patch(format!("/w/wd-limit/webhooks/{id}"))
            .acting_as(&owner)
            .json(json!({ "is_active": is_active }))
            .await
    };

    let mut ids = Vec::new();
    for _ in 1..=20 {
        let created = create().await;
        created.assert_status(201);
        ids.push(created.json()["endpoint"]["id"].as_str().unwrap().to_string());
    }
    let refused = create().await;
    refused.assert_status(422);
    assert!(refused.text().contains("20 active webhooks"), "{}", refused.text());

    set_active(&ids[0], false).await.assert_status(200);
    create().await.assert_status(201);
    set_active(&ids[0], true).await.assert_status(422);
    set_active(&ids[1], true).await.assert_status(200);

    let saved: i64 = db::query!("SELECT COUNT(*) FROM webhook_endpoints WHERE workspace_id = {workspace_id}")
        .scalar()
        .await?
        .unwrap();
    assert_eq!(saved, 21);
    let queued = WebhookService::enqueue_for_event(workspace_id, "journal.posted", json!({})).await?;
    assert_eq!(queued, 20);
    queue.assert_pushed_times::<DeliverWebhookJob>(20);
    Ok(())
}

#[laravel::test]
async fn a_business_over_the_limit_can_repeat_a_resume_but_not_add_one(app: Application) -> laravel::Result<()> {
    let webhook = webhook(&app, "wd-over").await?;
    add_active_webhooks(webhook.workspace_id, 21).await?;
    let set_active = async |is_active: bool| {
        app.patch(format!("/w/wd-over/webhooks/{}", webhook.endpoint_id))
            .acting_as(&webhook.owner)
            .json(json!({ "is_active": is_active }))
            .await
    };

    let repeated = set_active(true).await;
    repeated.assert_status(200);
    assert_eq!(repeated.json()["endpoint"]["is_active"], true);

    set_active(false).await.assert_status(200);
    set_active(true).await.assert_status(422);
    Ok(())
}

#[laravel::test]
async fn two_webhooks_created_at_the_same_moment_keep_to_the_limit(_app: Application) -> laravel::Result<()> {
    // A database of its own, where every request has its own connection.
    let (external_app, database) = external_database::migrated_app("webhook_limit").await?;
    let url = external_database::database_url(&database)?;
    let app = external_app.clone();
    let outcome = external_app
        .scope(async move || {
            let (owner, workspace_id) = owner_of_business("wd-same-moment").await?;
            add_active_webhooks(workspace_id, 19).await?;
            // Each request writes its log entry last, so this keeps the first one open until the second one waits too.
            let mut colleague = PgConnection::connect(&url).await?;
            colleague.batch("BEGIN; LOCK TABLE activity_logs IN SHARE MODE").await?;
            let create = || {
                app.post("/w/wd-same-moment/webhooks")
                    .acting_as(&owner)
                    .json(json!({ "url": RECEIVER, "events": ["journal.posted"] }))
            };

            let (one, other, released) = tokio::join!(create(), create(), commit_once_two_wait(&mut colleague));

            released?;
            let mut statuses = [one.status(), other.status()];
            statuses.sort();
            assert_eq!(statuses, [201, 422], "{} {}", one.text(), other.text());
            let active: Option<i64> =
                db::query!("SELECT COUNT(*) FROM webhook_endpoints WHERE workspace_id = {workspace_id} AND is_active")
                    .scalar()
                    .await?;
            assert_eq!(active, Some(20));
            Ok(())
        })
        .await;
    external_database::drop_database(database).await?;
    outcome
}

#[laravel::test]
async fn a_failed_connection_names_the_host_but_not_the_path(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let _http = client::fake().with("203.0.113.10/*", client::failed_connection());
    let webhook = webhook(&app, "wd-path").await?;
    let delivery = webhook.queue_delivery().await?;

    let error = webhook.deliver(delivery).await.unwrap_err();

    let row = state(delivery).await?;
    assert_eq!((row.status.as_str(), row.attempt_count), ("pending", 1));
    for text in [format!("{error:?} {error}"), row.last_error.unwrap()] {
        assert!(text.contains("https://203.0.113.10"), "{text}");
        assert!(!text.contains("books-3f9a"), "{text}");
    }
    Ok(())
}

#[laravel::test]
async fn a_refused_address_gets_one_fixed_answer(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let http = client::fake();
    let webhook = webhook(&app, "wd-address").await?;
    let endpoint_id = webhook.endpoint_id;

    for url in ["https://10.20.30.40/books", "https://ledger.internal/books"] {
        db::query!("UPDATE webhook_endpoints SET url = {url} WHERE id = {endpoint_id}")
            .update()
            .await?;
        let delivery = webhook.queue_delivery().await?;
        webhook.deliver(delivery).await?;

        let row = state(delivery).await?;
        assert_eq!((row.status.as_str(), row.attempt_count), ("failed", 1));
        assert_eq!(row.last_error.as_deref(), Some("This address cannot be used."));
    }

    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn the_signature_fits_the_sent_body_and_the_created_secret(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let http = client::fake();
    let webhook = webhook(&app, "wd-signature").await?;
    let delivery = webhook.queue_delivery().await?;

    webhook.deliver(delivery).await?;

    let [request] = http.sent().try_into().unwrap();
    let body = std::str::from_utf8(request.body()).unwrap();
    let signature = request.header("x-books-signature").unwrap();
    let now = Timestamp::now().as_second();
    let signed_at = verify_signature(&webhook.signing_secret, signature, body, now, 60)?;
    assert_eq!(
        request.header("x-books-timestamp"),
        Some(signed_at.to_string().as_str())
    );
    let delivery = delivery.to_string();
    assert_eq!(request.header("x-books-delivery-id"), Some(delivery.as_str()));
    assert_eq!(request.data()["delivery_id"], delivery);
    assert_eq!(request.data()["event"], "journal.posted");
    Ok(())
}

#[laravel::test]
async fn only_an_answer_that_may_change_is_tried_again(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let answers = [
        (500, "pending"),
        (429, "pending"),
        (408, "pending"),
        (410, "failed"),
        (404, "failed"),
    ];
    let _http = client::fake().with(
        "203.0.113.10/*",
        answers
            .iter()
            .fold(client::sequence(), |sequence, (code, _)| sequence.push(*code)),
    );
    let webhook = webhook(&app, "wd-answers").await?;

    for (code, status) in answers {
        let delivery = webhook.queue_delivery().await?;
        let tried_again = webhook.deliver(delivery).await.is_err();

        let row = state(delivery).await?;
        assert_eq!((row.status.as_str(), row.attempt_count), (status, 1), "HTTP {code}");
        assert_eq!(row.last_http_status, Some(code as i16));
        assert_eq!(tried_again, status == "pending", "HTTP {code}");
        assert_eq!(row.next_retry_at.is_some(), tried_again, "HTTP {code}");
    }
    Ok(())
}

/// Test cases 2 and 6 of RFC 4231: a short key, and one that is longer than a block of the hash.
#[test]
fn the_hash_matches_the_published_examples() {
    assert_eq!(
        hex::encode(hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    assert_eq!(
        hex::encode(hmac_sha256(
            &[0xaa; 131],
            b"Test Using Larger Than Block-Size Key - Hash Key First"
        )),
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    );
}

#[test]
fn a_signature_covers_the_time_and_the_body() {
    assert_eq!(
        sign_payload(
            "whsec_0123456789abcdef",
            1_770_000_000,
            r#"{"event":"journal.posted","data":{"entry_number":"JE-1"}}"#
        ),
        "t=1770000000,v1=93f18ac56797318b4275ad97142bb2187af267c83824d2503f9b2bf54f121eb6"
    );
}

#[laravel::test]
async fn a_webhook_is_paused_while_an_import_queues_a_delivery_to_it(_app: Application) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app("webhook_pause").await?;
    let url = external_database::database_url(&database)?;
    let app = external_app.clone();
    let outcome = external_app
        .scope(async move || {
            let (owner, workspace_id) = owner_of_business("wd-pause-import").await?;
            add_active_webhooks(workspace_id, 1).await?;
            let endpoint_id: Uuid = db::query!("SELECT id FROM webhook_endpoints WHERE workspace_id = {workspace_id}")
                .scalar()
                .await?
                .expect("the webhook");
            // An import locks the business and then queues a delivery for each entry that it posts.
            let mut import = PgConnection::connect(&url).await?;
            import
                .batch(&format!(
                    "BEGIN; SELECT id FROM workspaces WHERE id = '{workspace_id}' FOR UPDATE"
                ))
                .await?;
            let queue_delivery = format!(
                "INSERT INTO webhook_deliveries (id, workspace_id, webhook_endpoint_id, event_name, payload)
                 VALUES (gen_random_uuid(), '{workspace_id}', '{endpoint_id}', 'journal.posted', '{{}}')"
            );
            let (paused, imported) = tokio::join!(
                app.patch(format!("/w/wd-pause-import/webhooks/{endpoint_id}"))
                    .acting_as(&owner)
                    .json(json!({ "is_active": false })),
                finish_once_waited_for(&mut import, 1, &queue_delivery),
            );
            imported?;
            assert_eq!(paused.status(), 200, "{}", paused.text());
            assert_eq!(paused.json()["endpoint"]["is_active"], false);
            Ok(())
        })
        .await;
    external_database::drop_database(database).await?;
    outcome
}
