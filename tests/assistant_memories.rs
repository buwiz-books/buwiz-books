use app::models::{User, Workspace, WorkspaceRole};
use app::seeders::seed_demo_workspaces;
use app::tenancy::with_admin_context;
use laravel::{
    db,
    foundation::Application,
    str::{self, Uuid},
    testing::MakesHttpRequests,
};
use serde_json::{Value, json};

const MEMORIES_PATH: &str = "/w/manila-trading/assistant/memories";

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
async fn assistant_memories_require_approval_stay_personal_and_resolve_preferences(
    app: Application,
) -> laravel::Result<()> {
    let (user, workspace) = demo().await?;

    // 1. Proposing a memory NEVER saves it silently
    let propose_resp = app
        .post(format!("{MEMORIES_PATH}/propose"))
        .acting_as(&user)
        .json(json!({
            "key": "reporting_period",
            "value": "Prefer monthly PHP summaries",
            "kind": "preference"
        }))
        .await;
    propose_resp.assert_status(200);
    let proposed: Value = propose_resp.json();
    let proposal_id = proposed["proposal"]["proposal_id"].as_str().unwrap().to_string();
    let nonce = proposed["proposal"]["nonce"].as_str().unwrap().to_string();

    let before_approve: Value = app.get(MEMORIES_PATH).acting_as(&user).await.json();
    assert!(
        before_approve["memories"].as_array().unwrap().is_empty(),
        "proposing must not persist memory before explicit approval"
    );

    // 2. Dismissing a proposal saves nothing and invalidates the proposal
    let dismiss_propose: Value = app
        .post(format!("{MEMORIES_PATH}/propose"))
        .acting_as(&user)
        .json(json!({ "key": "temp_pref", "value": "Do not save" }))
        .await
        .json();
    let dismissed_id = dismiss_propose["proposal"]["proposal_id"].as_str().unwrap().to_string();
    let dismissed_nonce = dismiss_propose["proposal"]["nonce"].as_str().unwrap().to_string();

    let dismiss_resp = app
        .post(format!("{MEMORIES_PATH}/dismiss"))
        .acting_as(&user)
        .json(json!({ "proposal_id": dismissed_id }))
        .await;
    dismiss_resp.assert_status(200);
    assert_eq!(dismiss_resp.json()["dismissed"], true);

    app.post(format!("{MEMORIES_PATH}/approve"))
        .acting_as(&user)
        .json(json!({ "proposal_id": dismissed_id, "nonce": dismissed_nonce }))
        .await
        .assert_status(403);

    // 3. Wrong nonce fails closed
    app.post(format!("{MEMORIES_PATH}/approve"))
        .acting_as(&user)
        .json(json!({ "proposal_id": proposal_id, "nonce": "wrong-nonce" }))
        .await
        .assert_status(403);

    // 4. Cross-user approval attempt fails closed (same workspace, different actor)
    let other_user = User::factory()
        .state(|u, _| u.name("Colleague").email("colleague-mem@books.local"))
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

    app.post(format!("{MEMORIES_PATH}/approve"))
        .acting_as(&other_user)
        .json(json!({ "proposal_id": proposal_id, "nonce": nonce }))
        .await
        .assert_status(403);

    // 5. Legitimate owner approval persists once; replay is rejected
    let approved_resp = app
        .post(format!("{MEMORIES_PATH}/approve"))
        .acting_as(&user)
        .json(json!({ "proposal_id": proposal_id, "nonce": nonce }))
        .await;
    approved_resp.assert_status(200);
    let approved: Value = approved_resp.json();
    let memory_id: Uuid = approved["memory"]["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(approved["memory"]["key"], "reporting_period");

    app.post(format!("{MEMORIES_PATH}/approve"))
        .acting_as(&user)
        .json(json!({ "proposal_id": proposal_id, "nonce": nonce }))
        .await
        .assert_status(403);

    // 6. memory:preferences resolver returns non-authoritative preferences for owner only
    let index_resp = app.get(MEMORIES_PATH).acting_as(&user).await;
    index_resp.assert_status(200);
    let index_body: Value = index_resp.json();
    assert_eq!(index_body["memories"].as_array().unwrap().len(), 1);
    assert_eq!(index_body["preferences"]["resolver"], "memory:preferences");
    assert_eq!(index_body["preferences"]["authoritative"], false);
    assert_eq!(index_body["preferences"]["preferences"][0]["key"], "reporting_period");

    // Each person sees and changes only their own memories
    let other_index: Value = app.get(MEMORIES_PATH).acting_as(&other_user).await.json();
    assert!(other_index["memories"].as_array().unwrap().is_empty());
    assert!(other_index["preferences"]["preferences"].as_array().unwrap().is_empty());

    app.patch(format!("{MEMORIES_PATH}/{memory_id}"))
        .acting_as(&other_user)
        .json(json!({ "value": "Hijacked" }))
        .await
        .assert_status(404);
    app.delete(format!("{MEMORIES_PATH}/{memory_id}"))
        .acting_as(&other_user)
        .await
        .assert_status(404);

    // 7. Owner can edit and delete their memory
    let updated_resp = app
        .patch(format!("{MEMORIES_PATH}/{memory_id}"))
        .acting_as(&user)
        .json(json!({ "value": "Prefer quarterly PHP summaries" }))
        .await;
    updated_resp.assert_status(200);
    assert_eq!(updated_resp.json()["memory"]["value"], "Prefer quarterly PHP summaries");

    app.delete(format!("{MEMORIES_PATH}/{memory_id}"))
        .acting_as(&user)
        .await
        .assert_status(200);

    let after_delete: Value = app.get(MEMORIES_PATH).acting_as(&user).await.json();
    assert!(after_delete["memories"].as_array().unwrap().is_empty());

    Ok(())
}
