use app::models::{User, Workspace, WorkspaceRole};
use app::seeders::seed_demo_workspaces;
use app::tenancy::{with_admin_context, with_workspace_context};
use laravel::{
    db,
    foundation::Application,
    str::{self, Uuid},
    testing::MakesHttpRequests,
    time::ToSpan,
};
use serde_json::{Value, json};

const ACTIVITY_PATH: &str = "/w/manila-trading/assistant/messages";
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

async fn add_member(workspace_id: Uuid, email: &str, role: WorkspaceRole) -> laravel::Result<User> {
    let role_str = role.as_str().to_owned();
    with_admin_context(async move || {
        let user: User = db::query!(
            "INSERT INTO users (name, email, password, email_verified_at, created_at, updated_at)
             VALUES ('Peer User', {email}, 'hashed', NOW(), NOW(), NOW())
             RETURNING *"
        )
        .insert_returning_as()
        .await?
        .expect("inserted user");
        let member_id = str::uuid();
        let user_id = user.id;
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({member_id}, {workspace_id}, {user_id}, {role_str})"
        )
        .insert()
        .await?;
        Ok(user)
    })
    .await
}

async fn send_activity(app: &Application, user: &User, body: Value) -> Value {
    let response = app.post(ACTIVITY_PATH).acting_as(user).json(body).await;
    response.assert_status(200);
    let payload: Value = response.json();
    payload["result"].clone()
}

#[laravel::test]
async fn durable_activity_refs_and_cancellations_persist_in_postgres_with_rls(app: Application) -> laravel::Result<()> {
    let (owner, workspace) = demo().await?;
    let peer = add_member(workspace.id, "peer-ephemeral@books.local", WorkspaceRole::Owner).await?;
    let thread = str::uuid();
    let turn = str::uuid();

    // 1. Missing period creates a durable picker ref in Postgres.
    let choose = send_activity(
        &app,
        &owner,
        json!({
            "version": 2,
            "thread": thread,
            "turn": turn,
            "message": {
                "kind": "operation",
                "operation": "ledger.account_activity",
                "metric_version": 1,
                "fields": { "account": "10200" }
            }
        }),
    )
    .await;
    assert_eq!(choose["kind"], "choose");
    let draft_id: Uuid = choose["draft"].as_str().unwrap().parse().unwrap();

    // Visible to owner under RLS, invisible to another owner in the same workspace.
    let owner_id = owner.id as i64;
    let peer_id = peer.id as i64;
    let owner_purpose: Option<String> =
        with_workspace_context(workspace.id, Some(owner_id), WorkspaceRole::Owner, async move |_| {
            db::query!("SELECT purpose FROM assistant_ephemeral_refs WHERE id = {draft_id}")
                .scalar()
                .await
        })
        .await?;
    assert_eq!(owner_purpose.as_deref(), Some("picker"));

    let peer_count: i64 = with_workspace_context(workspace.id, Some(peer_id), WorkspaceRole::Owner, async move |_| {
        db::query!("SELECT COUNT(*) FROM assistant_ephemeral_refs WHERE id = {draft_id}")
            .scalar()
            .await
            .map(|v| v.unwrap_or(0))
    })
    .await?;
    assert_eq!(peer_count, 0, "RLS must isolate ephemeral refs per actor");

    // 2. Resuming consumes the picker ref atomically and stores a durable scope ref.
    let result = send_activity(
        &app,
        &owner,
        json!({
            "version": 2,
            "thread": thread,
            "turn": turn,
            "message": {
                "kind": "resume",
                "draft": draft_id,
                "fields": { "period": { "mode": "month", "year": 2026, "month": 12 } }
            }
        }),
    )
    .await;
    assert_eq!(result["kind"], "result");
    let scope_id: Uuid = result["scope"].as_str().unwrap().parse().unwrap();

    let picker_remaining: i64 =
        with_workspace_context(workspace.id, Some(owner_id), WorkspaceRole::Owner, async move |_| {
            db::query!("SELECT COUNT(*) FROM assistant_ephemeral_refs WHERE id = {draft_id}")
                .scalar()
                .await
                .map(|v| v.unwrap_or(0))
        })
        .await?;
    assert_eq!(picker_remaining, 0, "resumed picker ref must be deleted");

    let scope_purpose: Option<String> =
        with_workspace_context(workspace.id, Some(owner_id), WorkspaceRole::Owner, async move |_| {
            db::query!("SELECT purpose FROM assistant_ephemeral_refs WHERE id = {scope_id}")
                .scalar()
                .await
        })
        .await?;
    assert_eq!(scope_purpose.as_deref(), Some("scope"));

    // 3. Cancelling a turn persists durably in Postgres and blocks follow-up.
    let cancelled = send_activity(
        &app,
        &owner,
        json!({
            "version": 2,
            "thread": thread,
            "turn": turn,
            "message": { "kind": "cancel" }
        }),
    )
    .await;
    assert_eq!(cancelled["kind"], "cancelled");

    let peer_cancel_count: i64 =
        with_workspace_context(workspace.id, Some(peer_id), WorkspaceRole::Owner, async move |_| {
            db::query!("SELECT COUNT(*) FROM assistant_cancelled_turns WHERE thread_id = {thread} AND turn_id = {turn}")
                .scalar()
                .await
                .map(|v| v.unwrap_or(0))
        })
        .await?;
    assert_eq!(peer_cancel_count, 0, "RLS must isolate cancelled turns per actor");

    let blocked_follow_up = send_activity(
        &app,
        &owner,
        json!({
            "version": 2,
            "thread": thread,
            "turn": turn,
            "message": { "kind": "follow_up", "scope": scope_id }
        }),
    )
    .await;
    assert_eq!(blocked_follow_up["kind"], "unavailable");

    Ok(())
}

#[laravel::test]
async fn durable_memory_proposals_hash_nonce_enforce_rls_and_expire(app: Application) -> laravel::Result<()> {
    let (owner, workspace) = demo().await?;
    let peer = add_member(workspace.id, "peer-mem@books.local", WorkspaceRole::Owner).await?;

    let propose: Value = app
        .post(format!("{MEMORIES_PATH}/propose"))
        .acting_as(&owner)
        .json(json!({
            "key": "currency_note",
            "value": "Show PHP amounts first",
            "kind": "preference"
        }))
        .await
        .json();
    let proposal_id: Uuid = propose["proposal"]["proposal_id"].as_str().unwrap().parse().unwrap();
    let nonce = propose["proposal"]["nonce"].as_str().unwrap().to_owned();

    // Stored as SHA-256 hash, never plaintext nonce; isolated by RLS.
    let owner_id = owner.id as i64;
    let peer_id = peer.id as i64;
    let stored_hash: Option<String> =
        with_workspace_context(workspace.id, Some(owner_id), WorkspaceRole::Owner, async move |_| {
            db::query!("SELECT nonce_hash FROM assistant_memory_proposals WHERE id = {proposal_id}")
                .scalar()
                .await
        })
        .await?;
    let hash = stored_hash.expect("proposal must exist in Postgres");
    assert_eq!(hash.len(), 64);
    assert_ne!(hash, nonce, "plaintext nonce must never be stored in Postgres");

    let peer_visible: i64 =
        with_workspace_context(workspace.id, Some(peer_id), WorkspaceRole::Owner, async move |_| {
            db::query!("SELECT COUNT(*) FROM assistant_memory_proposals WHERE id = {proposal_id}")
                .scalar()
                .await
                .map(|v| v.unwrap_or(0))
        })
        .await?;
    assert_eq!(peer_visible, 0, "RLS must isolate memory proposals per actor");

    // Expired proposals are rejected even with the valid nonce.
    app.travel(6.minutes());
    app.post(format!("{MEMORIES_PATH}/approve"))
        .acting_as(&owner)
        .json(json!({ "proposal_id": proposal_id, "nonce": nonce }))
        .await
        .assert_status(403);

    // Scheduled retention sweep purges abandoned expired proposals even if the actor never returns.
    let swept = app::assistant::threads::sweep_all_expired_ephemeral().await?;
    assert!(swept >= 1, "expired abandoned proposals must be purged by sweep");
    let remaining: i64 = with_workspace_context(workspace.id, Some(owner_id), WorkspaceRole::Owner, async move |_| {
        db::query!("SELECT COUNT(*) FROM assistant_memory_proposals WHERE id = {proposal_id}")
            .scalar()
            .await
            .map(|v| v.unwrap_or(0))
    })
    .await?;
    assert_eq!(remaining, 0);

    Ok(())
}
