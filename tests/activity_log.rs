//! What the activity log records, and that the app can only add to it.

use app::jobs::ProcessInboundWebhookJob;
use app::models::{User, WorkspaceRole};
use app::tenancy::with_workspace_context;
use laravel::db;
use laravel::hash;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;

async fn user(email: &str) -> laravel::Result<i64> {
    let password = hash::make("password123").await?;
    Ok(db::query!(
        "INSERT INTO users (name, email, password, email_verified_at, created_at, updated_at)
         VALUES ('Activity Owner', {email}, {password}, now(), now(), now())
         RETURNING id"
    )
    .insert_returning_id()
    .await?
    .expect("user id"))
}

async fn business(owner_id: i64, slug: &str) -> laravel::Result<Uuid> {
    let (workspace_id, member_id) = (str::uuid(), str::uuid());
    db::query!(
        "INSERT INTO workspaces (id, name, slug, functional_currency, timezone, created_by)
         VALUES ({workspace_id}, 'Activity Co', {slug}, 'PHP', 'Asia/Manila', {owner_id})"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         VALUES ({member_id}, {workspace_id}, {owner_id}, 'owner')"
    )
    .insert()
    .await?;
    Ok(workspace_id)
}

#[derive(Debug, PartialEq, db::FromRow)]
struct Entry {
    action: String,
    entity_type: String,
    entity_id: Option<Uuid>,
    actor_user_id: Option<i64>,
    metadata: serde_json::Value,
}

async fn entries(workspace_id: Uuid) -> laravel::Result<Vec<Entry>> {
    db::query!(
        "SELECT action, entity_type, entity_id, actor_user_id, metadata FROM activity_logs
         WHERE workspace_id = {workspace_id}
         ORDER BY action"
    )
    .select_as()
    .await
}

#[laravel::test]
async fn only_a_real_change_to_a_webhook_or_a_token_adds_an_entry(app: Application) -> laravel::Result<()> {
    let owner_id = user("activity-owner@example.com").await?;
    let workspace_id = business(owner_id, "activity-co").await?;
    let owner = User::find_or_fail(owner_id as u64).await?;

    let created = app
        .post("/w/activity-co/webhooks")
        .acting_as(&owner)
        .json(json!({ "url": "https://hooks.example.test/books", "events": ["journal.posted"] }))
        .await;
    created.assert_status(201);
    let webhook = created.json()["endpoint"]["id"].as_str().unwrap().to_string();
    let path = format!("/w/activity-co/webhooks/{webhook}");
    for is_active in [true, false, false, true, true] {
        app.patch(path.clone())
            .acting_as(&owner)
            .json(json!({ "is_active": is_active }))
            .await
            .assert_status(200);
    }
    app.delete(path.clone()).acting_as(&owner).await.assert_status(200);
    app.delete(path).acting_as(&owner).await.assert_status(404);

    let created = app
        .post("/w/activity-co/api-tokens")
        .acting_as(&owner)
        .json(json!({ "name": "Tax forms", "scopes": ["tax:read"] }))
        .await;
    created.assert_status(201);
    let token = created.json()["token"]["id"].as_str().unwrap().to_string();
    let path = format!("/w/activity-co/api-tokens/{token}");
    app.delete(path.clone()).acting_as(&owner).await.assert_status(200);
    app.delete(path).acting_as(&owner).await.assert_status(404);

    let entry = |action: &str, entity_type: &str, entity_id: &str, metadata| Entry {
        action: action.into(),
        entity_type: entity_type.into(),
        entity_id: Some(entity_id.parse().unwrap()),
        actor_user_id: Some(owner_id),
        metadata,
    };
    let of_token = |action| entry(action, "workspace_api_token", &token, json!({ "name": "Tax forms" }));
    let of_webhook = |action| {
        let metadata = json!({ "url": "https://hooks.example.test/books" });
        entry(action, "webhook_endpoint", &webhook, metadata)
    };
    assert_eq!(
        entries(workspace_id).await?,
        [
            of_token("api_token.created"),
            of_token("api_token.revoked"),
            of_webhook("webhook_endpoint.created"),
            of_webhook("webhook_endpoint.deleted"),
            of_webhook("webhook_endpoint.paused"),
            of_webhook("webhook_endpoint.resumed"),
        ]
    );
    Ok(())
}

#[laravel::test]
async fn an_entry_that_a_job_writes_names_the_job(_app: Application) -> laravel::Result<()> {
    let owner_id = user("activity-job@example.com").await?;
    let workspace_id = business(owner_id, "activity-job").await?;
    let inbound_event_id = str::uuid();
    db::query!(
        "INSERT INTO inbound_webhook_events (id, provider, external_event_id, workspace_id, event_type, payload)
         VALUES ({inbound_event_id}, 'forms', 'evt-1', {workspace_id}, 'tax.filed', '{{}}'::jsonb)"
    )
    .insert()
    .await?;
    ProcessInboundWebhookJob { inbound_event_id }.handle().await?;

    let [entry] = &entries(workspace_id).await?[..] else {
        panic!("one entry");
    };
    assert_eq!(
        (entry.action.as_str(), entry.actor_user_id),
        ("webhook.inbound_processed", None)
    );
    assert_eq!(entry.metadata["started_by"], "job");
    assert_eq!(entry.metadata["job"], "process_inbound_webhook");
    Ok(())
}

#[laravel::test]
async fn the_app_can_add_entries_but_not_change_or_remove_them(_app: Application) -> laravel::Result<()> {
    let owner_id = user("activity-kept@example.com").await?;
    let former_id = user("activity-former@example.com").await?;
    let workspace_id = business(owner_id, "activity-kept").await?;
    let entry_id = str::uuid();
    let as_app = async |statement: &'static str| {
        with_workspace_context(workspace_id, Some(owner_id), WorkspaceRole::Owner, async move |_ctx| {
            db::default_connection()?
                .query(db::AssertSqlSafe(statement.to_string()))
                .statement()
                .await
        })
        .await
    };

    with_workspace_context(workspace_id, Some(owner_id), WorkspaceRole::Owner, async move |_ctx| {
        db::query!(
            "INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type)
             VALUES ({entry_id}, {workspace_id}, {former_id}, 'period.closed', 'period')"
        )
        .insert()
        .await
    })
    .await?;
    for statement in ["UPDATE activity_logs SET action = 'x'", "DELETE FROM activity_logs"] {
        let refused = as_app(statement).await.unwrap_err();
        assert!(format!("{refused:?}").contains("permission denied"), "{refused:?}");
    }

    with_workspace_context(workspace_id, Some(owner_id), WorkspaceRole::Owner, async move |_ctx| {
        db::query!("DELETE FROM users WHERE id = {former_id}").delete().await
    })
    .await?;
    let kept: Option<(String, Option<i64>)> =
        db::query!("SELECT action, actor_user_id FROM activity_logs WHERE id = {entry_id}")
            .select_one_as()
            .await?;
    assert_eq!(kept, Some(("period.closed".to_string(), None)));
    Ok(())
}
