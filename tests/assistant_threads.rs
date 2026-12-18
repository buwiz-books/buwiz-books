use app::assistant::threads;
use app::models::{User, Workspace, WorkspaceRole};
use app::seeders::seed_demo_workspaces;
use app::tenancy::{with_admin_context, with_workspace_context};
use laravel::{
    db,
    foundation::Application,
    str::{self, Uuid},
    testing::MakesHttpRequests,
};
use serde_json::{Value, json};

const THREADS_PATH: &str = "/w/manila-trading/assistant/threads";
const MESSAGES_PATH: &str = "/w/manila-trading/assistant/messages";

async fn demo() -> laravel::Result<(User, Workspace)> {
    seed_demo_workspaces().await?;
    with_admin_context(async move || {
        let mut users: Vec<User> = db::query!("SELECT * FROM users WHERE email='demo@books.local'")
            .select_as()
            .await?;
        let mut workspaces: Vec<Workspace> = db::query!("SELECT * FROM workspaces WHERE slug='manila-trading'")
            .select_as()
            .await?;
        Ok((users.remove(0), workspaces.remove(0)))
    })
    .await
}

#[laravel::test]
async fn assistant_threads_crud_isolation_no_answer_bodies_and_retention(app: Application) -> laravel::Result<()> {
    let (user, workspace) = demo().await?;

    // 1. Create, list, show, rename
    let created_resp = app
        .post(THREADS_PATH)
        .acting_as(&user)
        .json(json!({ "title": "December Cash Check" }))
        .await;
    created_resp.assert_status(200);
    let created: Value = created_resp.json();
    let thread_id: Uuid = created["thread"]["id"].as_str().expect("thread id").parse().unwrap();
    assert_eq!(created["thread"]["title"], "December Cash Check");

    let listed_resp = app.get(THREADS_PATH).acting_as(&user).await;
    listed_resp.assert_status(200);
    let listed: Value = listed_resp.json();
    assert_eq!(listed["threads"].as_array().unwrap().len(), 1);
    assert_eq!(listed["threads"][0]["id"], thread_id.to_string());

    let renamed_resp = app
        .patch(format!("{THREADS_PATH}/{thread_id}"))
        .acting_as(&user)
        .json(json!({ "title": "Q4 Cash Review" }))
        .await;
    renamed_resp.assert_status(200);
    let renamed: Value = renamed_resp.json();
    assert_eq!(renamed["thread"]["title"], "Q4 Cash Review");

    // 2. Cross-user isolation inside the same workspace (RLS + actor scoping)
    let other_user = User::factory()
        .state(|u, _| u.name("Colleague").email("colleague-f9@books.local"))
        .create()
        .await?;
    let ws_id = workspace.id;
    let other_id = other_user.id as i64;
    let role_str = WorkspaceRole::Admin.as_str();
    let member_id = str::uuid();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({member_id}, {ws_id}, {other_id}, {role_str})"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;

    let other_list_resp = app.get(THREADS_PATH).acting_as(&other_user).await;
    other_list_resp.assert_status(200);
    let other_list: Value = other_list_resp.json();
    assert!(other_list["threads"].as_array().unwrap().is_empty());

    app.get(format!("{THREADS_PATH}/{thread_id}"))
        .acting_as(&other_user)
        .await
        .assert_status(404);
    app.patch(format!("{THREADS_PATH}/{thread_id}"))
        .acting_as(&other_user)
        .json(json!({ "title": "Hijacked" }))
        .await
        .assert_status(404);
    app.delete(format!("{THREADS_PATH}/{thread_id}"))
        .acting_as(&other_user)
        .await
        .assert_status(404);

    // 3. Running a v2 activity read persists turn metadata + scope_ref WITHOUT financial answer bodies
    let turn_id = str::uuid();
    let read_resp = app
        .post(MESSAGES_PATH)
        .acting_as(&user)
        .json(json!({
            "version": 2,
            "thread": thread_id,
            "turn": turn_id,
            "message": {
                "kind": "operation",
                "operation": "ledger.account_activity",
                "metric_version": 1,
                "fields": {
                    "account": "10200",
                    "period": { "mode": "month", "year": 2026, "month": 12 }
                }
            }
        }))
        .await;
    read_resp.assert_status(200);
    let read_reply: Value = read_resp.json();
    let scope_ref = read_reply["result"]["scope"].as_str().expect("verified scope ref");

    let detail_resp = app.get(format!("{THREADS_PATH}/{thread_id}")).acting_as(&user).await;
    detail_resp.assert_status(200);
    let detail: Value = detail_resp.json();
    let turns = detail["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["id"], turn_id.to_string());
    assert_eq!(turns[0]["operation"], "ledger.account_activity");
    assert_eq!(turns[0]["result_kind"], "result");
    assert_eq!(turns[0]["scope_ref"], scope_ref);
    assert_eq!(turns[0]["scope_expired"], false);
    // Refresh inputs (record, period ranges, fields) are preserved without financial bodies
    assert_eq!(turns[0]["tokens"]["fields"]["account"], "10200");
    assert_eq!(turns[0]["tokens"]["resolved"]["record"]["label"], "Cash in Bank");
    assert_eq!(turns[0]["tokens"]["resolved"]["ranges"][0]["from"], "2026-12-01");

    // Batch read persists nested scope references
    let batch_turn = str::uuid();
    let batch_resp = app
        .post(MESSAGES_PATH)
        .acting_as(&user)
        .json(json!({
            "version": 2,
            "thread": thread_id,
            "turn": batch_turn,
            "message": {
                "kind": "batch",
                "actions": [
                    {
                        "operation": "ledger.account_activity",
                        "metric_version": 1,
                        "fields": { "account": "10200", "period": { "mode": "month", "year": 2026, "month": 12 } }
                    },
                    {
                        "operation": "ledger.account_activity",
                        "metric_version": 1,
                        "fields": { "account": "10200", "period": { "mode": "month", "year": 2026, "month": 11 } }
                    }
                ]
            }
        }))
        .await;
    batch_resp.assert_status(200);
    let batch_detail: Value = app
        .get(format!("{THREADS_PATH}/{thread_id}"))
        .acting_as(&user)
        .await
        .json();
    let batch_saved = batch_detail["turns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == batch_turn.to_string())
        .expect("batch turn must be persisted");
    assert!(
        batch_saved["scope_ref"].as_str().is_some(),
        "batch turn must persist a scope_ref"
    );
    assert_eq!(batch_saved["tokens"]["resolved_results"].as_array().unwrap().len(), 2);

    // Verify NO verified financial answer bodies are persisted in thread detail
    let serialized = serde_json::to_string(&batch_detail).unwrap();
    for forbidden in ["106550", "192900", "86350", "\"metrics\"", "\"journals\""] {
        assert!(
            !serialized.contains(forbidden),
            "saved thread detail must not retain financial answer body token `{forbidden}`"
        );
    }

    // 4. Expired scope reports scope_expired = true
    with_workspace_context(
        workspace.id,
        Some(user.id as i64),
        WorkspaceRole::Owner,
        async move |_| {
            db::query!(
                "UPDATE assistant_turns
                 SET scope_expires_at = NOW() - INTERVAL '1 minute'
                 WHERE id = {turn_id}"
            )
            .update()
            .await?;
            Ok(())
        },
    )
    .await?;

    let expired_resp = app.get(format!("{THREADS_PATH}/{thread_id}")).acting_as(&user).await;
    expired_resp.assert_status(200);
    let expired_detail: Value = expired_resp.json();
    let expired_turn = expired_detail["turns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == turn_id.to_string())
        .expect("first turn must be persisted");
    assert_eq!(expired_turn["scope_expired"], true);

    // 5. 30-day retention sweep excludes and removes expired threads
    with_workspace_context(
        workspace.id,
        Some(user.id as i64),
        WorkspaceRole::Owner,
        async move |_| {
            db::query!(
                "UPDATE assistant_threads
                 SET expires_at = NOW() - INTERVAL '1 day'
                 WHERE id = {thread_id}"
            )
            .update()
            .await?;
            Ok(())
        },
    )
    .await?;

    app.get(format!("{THREADS_PATH}/{thread_id}"))
        .acting_as(&user)
        .await
        .assert_status(404);

    let swept = threads::sweep_expired_threads(workspace.id, user.id as i64, WorkspaceRole::Owner).await?;
    assert_eq!(swept, 1);

    Ok(())
}
