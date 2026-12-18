use app::assistant::exceptions::MAX_EXCEPTION_ITEMS;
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

const EXCEPTIONS_PATH: &str = "/w/manila-trading/assistant/exceptions";
const ACTIVITY_PATH: &str = "/w/manila-trading/assistant/messages";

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
async fn assistant_exceptions_return_full_server_counts_grouped_by_source(app: Application) -> laravel::Result<()> {
    let (user, workspace) = demo().await?;

    // Baseline overview works with zero model calls
    let baseline = app.get(EXCEPTIONS_PATH).acting_as(&user).await;
    baseline.assert_status(200);
    let base_json: Value = baseline.json();
    let base_reports = base_json["reports"].as_array().unwrap();
    assert_eq!(base_reports.len(), 4);
    let base_stmt_count = base_reports
        .iter()
        .find(|r| r["operation"] == "exceptions.statement_lines")
        .unwrap()["total_count"]
        .as_i64()
        .unwrap();
    let base_prop_count = base_reports
        .iter()
        .find(|r| r["operation"] == "exceptions.stale_proposals")
        .unwrap()["total_count"]
        .as_i64()
        .unwrap();

    // Seed 28 unmatched statement lines on an in_progress reconciliation (> MAX_EXCEPTION_ITEMS = 25)
    // plus 2 lines on a completed reconciliation (must be excluded).
    let open_rec_id = str::uuid();
    let done_rec_id = str::uuid();
    let stale_prop_id = str::uuid();
    let ok_prop_id = str::uuid();
    let ws_id = workspace.id;
    let uid = i64::try_from(user.id).unwrap();

    with_workspace_context(ws_id, Some(uid), WorkspaceRole::Owner, async move |_| {
        #[derive(db::FromRow)]
        struct FaRow {
            id: Uuid,
        }
        let fa: FaRow = db::query!("SELECT id FROM financial_accounts WHERE workspace_id = {ws_id} LIMIT 1")
            .select_as()
            .await?
            .remove(0);
        let fa_id = fa.id;

        db::query!(
            "INSERT INTO reconciliations (id, workspace_id, financial_account_id, statement_start_date, statement_end_date, statement_ending_balance, status)
             VALUES ({open_rec_id}, {ws_id}, {fa_id}, DATE '2026-12-01', DATE '2026-12-31', 100000.00, 'in_progress')"
        )
        .statement()
        .await?;

        db::query!(
            "INSERT INTO reconciliations (id, workspace_id, financial_account_id, statement_start_date, statement_end_date, statement_ending_balance, status)
             VALUES ({done_rec_id}, {ws_id}, {fa_id}, DATE '2026-11-01', DATE '2026-11-30', 50000.00, 'completed')"
        )
        .statement()
        .await?;

        for i in 0..28 {
            let line_id = str::uuid();
            let desc = format!("Unmatched bank line #{i}");
            let ref_no = format!("REF-{i:03}");
            db::query!(
                "INSERT INTO statement_lines (id, workspace_id, reconciliation_id, transaction_date, description, reference, amount)
                 VALUES ({line_id}, {ws_id}, {open_rec_id}, DATE '2026-12-10', {desc}, {ref_no}, -250.00)"
            )
            .statement()
            .await?;
        }
        for i in 0..2 {
            let line_id = str::uuid();
            let desc = format!("Completed rec line #{i}");
            db::query!(
                "INSERT INTO statement_lines (id, workspace_id, reconciliation_id, transaction_date, description, amount)
                 VALUES ({line_id}, {ws_id}, {done_rec_id}, DATE '2026-11-10', {desc}, -100.00)"
            )
            .statement()
            .await?;
        }

        // Seed 1 stale proposal (must appear) and 1 approved proposal (must be excluded)
        let sha = "a".repeat(64);
        let p_ver1 = str::uuid();
        let p_ver2 = str::uuid();
        let corr1 = str::uuid();
        let corr2 = str::uuid();
        let idem1 = format!("test-stale-{stale_prop_id}");
        let idem2 = format!("test-ok-{ok_prop_id}");
        db::query!(
            "INSERT INTO proposals (id, workspace_id, proposal_type, status, active_payload_version_id, active_payload_sha256, base_state_sha256, creation_idempotency_key, actor_type, actor_user_id, correlation_id)
             VALUES ({stale_prop_id}, {ws_id}, 'staged_row_effects', 'stale', {p_ver1}, {sha}, {sha}, {idem1}, 'user', {uid}, {corr1})"
        )
        .statement()
        .await?;
        db::query!(
            "INSERT INTO proposal_payload_versions (id, workspace_id, proposal_id, version_number, schema_version, canonical_payload_json, payload_sha256, canonical_base_state_json, base_state_sha256, actor_type, actor_user_id, correlation_id, sealed_at)
             VALUES ({p_ver1}, {ws_id}, {stale_prop_id}, 1, 'books.proposal.payload.v1', '{{}}', {sha}, '{{}}', {sha}, 'user', {uid}, {corr1}, NOW())"
        )
        .statement()
        .await?;
        db::query!(
            "INSERT INTO proposals (id, workspace_id, proposal_type, status, active_payload_version_id, active_payload_sha256, base_state_sha256, creation_idempotency_key, actor_type, actor_user_id, correlation_id)
             VALUES ({ok_prop_id}, {ws_id}, 'staged_row_effects', 'approved', {p_ver2}, {sha}, {sha}, {idem2}, 'user', {uid}, {corr2})"
        )
        .statement()
        .await?;
        db::query!(
            "INSERT INTO proposal_payload_versions (id, workspace_id, proposal_id, version_number, schema_version, canonical_payload_json, payload_sha256, canonical_base_state_json, base_state_sha256, actor_type, actor_user_id, correlation_id, sealed_at)
             VALUES ({p_ver2}, {ws_id}, {ok_prop_id}, 1, 'books.proposal.payload.v1', '{{}}', {sha}, '{{}}', {sha}, 'user', {uid}, {corr2}, NOW())"
        )
        .statement()
        .await?;

        Ok(())
    })
    .await?;

    // 1. Overview endpoint reports exact full server count (28) while bounding items to 25 and grouping by source_id
    let resp = app.get(EXCEPTIONS_PATH).acting_as(&user).await;
    resp.assert_status(200);
    let body: Value = resp.json();
    let reports = body["reports"].as_array().unwrap();
    let stmt = reports
        .iter()
        .find(|r| r["operation"] == "exceptions.statement_lines")
        .unwrap();
    assert_eq!(stmt["total_count"], base_stmt_count + 28);
    assert_eq!(stmt["truncated"], true);
    let groups = stmt["groups"].as_array().unwrap();
    let seeded_group = groups
        .iter()
        .find(|g| g["source_id"] == open_rec_id.to_string())
        .expect("seeded open reconciliation group present");
    assert!(seeded_group["items"].as_array().unwrap().len() <= MAX_EXCEPTION_ITEMS as usize);
    let total_returned_items: usize = groups.iter().map(|g| g["items"].as_array().unwrap().len()).sum();
    assert_eq!(total_returned_items, MAX_EXCEPTION_ITEMS as usize);
    assert!(
        !groups.iter().any(|g| g["source_id"] == done_rec_id.to_string()),
        "completed reconciliation must be excluded"
    );

    let props = reports
        .iter()
        .find(|r| r["operation"] == "exceptions.stale_proposals")
        .unwrap();
    assert_eq!(props["total_count"], base_prop_count + 1);
    assert!(
        props["groups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["source_id"] == stale_prop_id.to_string())
    );

    // 2. Dispatch exceptions.statement_lines via POST /assistant/activity
    let act_resp = app
        .post(ACTIVITY_PATH)
        .acting_as(&user)
        .json(json!({
            "version": 2,
            "thread": str::uuid(),
            "turn": str::uuid(),
            "message": {
                "kind": "operation",
                "operation": "exceptions.statement_lines",
                "metric_version": 1,
                "fields": {}
            }
        }))
        .await;
    act_resp.assert_status(200);
    let act_body: Value = act_resp.json();
    let act = &act_body["result"];
    assert_eq!(act["kind"], "result");
    assert_eq!(act["card"], "exceptions");
    assert_eq!(act["total_count"], base_stmt_count + 28);
    assert_eq!(act["truncated"], true);
    assert!(
        act["groups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["source_id"] == open_rec_id.to_string())
    );

    // 3. Empty category returns kind=empty via activity dispatch
    let empty_resp = app
        .post(ACTIVITY_PATH)
        .acting_as(&user)
        .json(json!({
            "version": 2,
            "thread": str::uuid(),
            "turn": str::uuid(),
            "message": {
                "kind": "operation",
                "operation": "exceptions.duplicates",
                "metric_version": 1,
                "fields": {}
            }
        }))
        .await;
    empty_resp.assert_status(200);
    let empty_body: Value = empty_resp.json();
    let empty_json = &empty_body["result"];
    assert_eq!(empty_json["kind"], "empty");
    assert_eq!(empty_json["total_count"], 0);

    // 4. Viewer role is denied
    let viewer = User::factory().create().await?;
    let vid = i64::try_from(viewer.id).unwrap();
    let mem_id = str::uuid();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({mem_id}, {ws_id}, {vid}, 'viewer')"
        )
        .statement()
        .await
    })
    .await?;
    let denied = app.get(EXCEPTIONS_PATH).acting_as(&viewer).await;
    denied.assert_status(403);

    Ok(())
}
