//! A read of the assistant that takes too long ends with an answer. Another connection holds the tables, so that every
//! read of them waits until its limit.

use app::models::User;
use laravel::db;
use laravel::foundation::Application;
use laravel::str;
use laravel::testing::MakesHttpRequests;
use serde_json::{Value, json};

#[path = "support/external_database.rs"]
mod external_database;
use external_database::raw_postgres::PgConnection;

#[laravel::test]
async fn a_read_that_takes_too_long_asks_for_a_shorter_period(_app: Application) -> laravel::Result<()> {
    let (app, database) = external_database::migrated_app("assistant_time_limits").await?;
    let url = external_database::database_url(&database)?;
    let external = app.clone();
    let outcome = external.scope(async move || scenario(app, &url).await).await;
    external_database::drop_database(database).await?;
    outcome
}

async fn scenario(app: Application, url: &str) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "Carwash", "slug": "carwash" }))
        .await
        .assert_status(201);
    let mut colleague = PgConnection::connect(url).await?;
    colleague
        .batch("BEGIN; LOCK TABLE journal_lines, statement_lines IN ACCESS EXCLUSIVE MODE")
        .await?;

    let ask = |operation: &str, mut fields: Value| {
        fields["period"] = json!({ "mode": "ranges", "ranges": [{ "from": "2026-11-01", "to": "2026-11-30" }] });
        app.post("/w/carwash/assistant/messages").acting_as(&owner).json(json!({
            "version": 2,
            "thread": str::uuid(),
            "turn": str::uuid(),
            "message": { "kind": "operation", "operation": operation, "metric_version": 1, "fields": fields },
        }))
    };
    let plan = json!({ "plan": {
        "dataset": "posted_ledger_lines", "measure": "net_activity", "group_by": ["account"],
        "currency_mode": "functional", "order_by": "measure_desc", "limit": 50,
    } });
    let (report, query, exceptions) = tokio::join!(
        ask("reports.profit_and_loss", json!({})),
        ask("codemode.query", plan),
        app.get("/w/carwash/assistant/exceptions")
            .acting_as(&owner)
            .header("Accept", "application/json"),
    );
    colleague.batch("ROLLBACK").await?;

    for answer in [report, query] {
        assert_eq!(answer.status(), 200, "{}", answer.text());
        assert_eq!(
            answer.json()["result"],
            json!({ "kind": "unavailable", "reason": "too_slow" })
        );
    }
    exceptions.assert_status(503);
    assert_eq!(
        exceptions.json()["message"],
        "Looking for items to review took too long. Try again later."
    );
    let saved: Option<i64> = db::query!(
        "SELECT COUNT(*) FROM assistant_turns WHERE result_kind = 'unavailable' AND tokens->>'reason' = 'too_slow'"
    )
    .scalar()
    .await?;
    assert_eq!(saved, Some(2), "both questions are in their threads");
    Ok(())
}
