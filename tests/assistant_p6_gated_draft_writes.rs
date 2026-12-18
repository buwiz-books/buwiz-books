#[path = "support/external_database.rs"]
mod external_database;

use app::accounting::JournalService;
use app::models::{User, Workspace, WorkspaceRole};
use app::seeders::seed_demo_workspaces;
use app::tenancy::{with_admin_context, with_workspace_context};
use laravel::{
    db,
    foundation::Application,
    str::{self, Uuid},
    testing::{MakesConsoleRequests, MakesHttpRequests},
};
use serde_json::json;

const PREVIEW_PATH: &str = "/w/manila-trading/assistant/draft-journal-preview";

#[derive(db::FromRow)]
struct IdRow {
    id: Uuid,
}

#[derive(db::FromRow)]
struct StatusRow {
    status: String,
}

async fn migrated_draft_writes_app(prefix: &str, enabled: bool) -> laravel::Result<(Application, String)> {
    let database = format!("{prefix}_{}", str::uuid().simple());
    external_database::admin_execute(format!("CREATE DATABASE {database}")).await?;
    let url = external_database::database_url(&database)?;
    let external_app = app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("DATABASE_URL", url.clone()),
            ("ADMIN_DATABASE_URL", url),
            (
                "BOOKS_ASSISTANT_DRAFT_WRITES",
                if enabled { "true" } else { "false" }.to_string(),
            ),
        ])
        .create();
    external_app.command("migrate").await.assert_successful();
    Ok((external_app, database))
}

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

async fn two_active_accounts(workspace_id: Uuid, user_id: i64) -> laravel::Result<(Uuid, Uuid)> {
    with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        let rows: Vec<IdRow> = db::query!(
            "SELECT id FROM accounts WHERE workspace_id = {workspace_id} AND is_active = true ORDER BY account_number LIMIT 2"
        )
        .select_as()
        .await?;
        Ok((rows[0].id, rows[1].id))
    })
    .await
}

async fn journal_header_count(workspace_id: Uuid, user_id: i64) -> laravel::Result<i64> {
    with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        let count: i64 = db::query!("SELECT COUNT(*)::bigint FROM journal_headers WHERE workspace_id = {workspace_id}")
            .scalar()
            .await?
            .unwrap_or(0);
        Ok(count)
    })
    .await
}

async fn receipt_count(workspace_id: Uuid, user_id: i64) -> laravel::Result<i64> {
    with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        let count: i64 =
            db::query!("SELECT COUNT(*)::bigint FROM assistant_write_receipts WHERE workspace_id = {workspace_id}")
                .scalar()
                .await?
                .unwrap_or(0);
        Ok(count)
    })
    .await
}

#[laravel::test]
async fn p6_kill_switch_blocks_execution_by_default(app: Application) -> laravel::Result<()> {
    let (user, manila) = demo().await?;
    let (acct_a, acct_b) = two_active_accounts(manila.id, user.id as i64).await?;
    let before = journal_header_count(manila.id, user.id as i64).await?;

    let preview = app
        .post(PREVIEW_PATH)
        .acting_as(&user)
        .json(json!({
            "entry_date": "2026-12-20",
            "description": "Default kill-switch check",
            "lines": [
                { "account_id": acct_a, "debit": "500.00", "credit": "0.00" },
                { "account_id": acct_b, "debit": "0.00", "credit": "500.00" }
            ]
        }))
        .await;
    assert_eq!(preview.status().as_u16(), 200);
    let body = preview.json();
    assert_eq!(body["writes_enabled"], false);
    assert!(body.get("review").is_none());

    let fake_id = str::uuid();
    let approve = app
        .post(format!("{PREVIEW_PATH}/{fake_id}/approve"))
        .acting_as(&user)
        .json(json!({ "nonce": "anything" }))
        .await;
    assert_eq!(approve.status().as_u16(), 403);
    assert_eq!(journal_header_count(manila.id, user.id as i64).await?, before);
    Ok(())
}

#[tokio::test]
async fn p6_create_draft_approve_idempotent_replay_and_fresh_discard() -> laravel::Result<()> {
    let (writes_app, db_name) = migrated_draft_writes_app("p6_flow", true).await?;
    let result: laravel::Result<()> = writes_app
        .scope(async || {
            let (user, manila) = demo().await?;
            let (acct_a, acct_b) = two_active_accounts(manila.id, user.id as i64).await?;
            let before = journal_header_count(manila.id, user.id as i64).await?;

            // 1. Preview persists a single-use review but creates zero journals.
            let preview_res = writes_app
                .post(PREVIEW_PATH)
                .acting_as(&user)
                .json(json!({
                    "entry_date": "2026-12-20",
                    "description": "P6 gated draft accrual",
                    "lines": [
                        { "account_id": acct_a, "debit": "1250.50", "credit": "0.00", "memo": "Utilities" },
                        { "account_id": acct_b, "debit": "0.00", "credit": "1250.50" }
                    ]
                }))
                .await;
            assert_eq!(preview_res.status().as_u16(), 200, "body: {}", preview_res.text());
            let preview = preview_res.json();
            assert_eq!(preview["writes_enabled"], true);
            assert_eq!(preview["mode"], "approval_gated_write");
            assert_eq!(preview["execution_status"], "approval_required");
            let review_id = preview["review"]["review_id"].as_str().unwrap().to_string();
            let nonce = preview["review"]["nonce"].as_str().unwrap().to_string();
            assert_eq!(journal_header_count(manila.id, user.id as i64).await?, before);

            // 2. Wrong nonce fails closed with 409 and zero writes.
            let bad_nonce = writes_app
                .post(format!("{PREVIEW_PATH}/{review_id}/approve"))
                .acting_as(&user)
                .json(json!({ "nonce": "wrong-nonce" }))
                .await;
            assert_eq!(bad_nonce.status().as_u16(), 409);
            assert_eq!(journal_header_count(manila.id, user.id as i64).await?, before);

            // 3. Valid approval creates exactly one draft journal with zero posted impact.
            let approve_res = writes_app
                .post(format!("{PREVIEW_PATH}/{review_id}/approve"))
                .acting_as(&user)
                .json(json!({ "nonce": nonce }))
                .await;
            assert_eq!(approve_res.status().as_u16(), 200, "body: {}", approve_res.text());
            let receipt = approve_res.json();
            assert_eq!(receipt["kind"], "draft_journal_receipt");
            assert_eq!(receipt["operation"], "journals.create_draft");
            assert_eq!(receipt["status"], "created_draft");
            assert_eq!(receipt["posted_impact"], "0.00");
            assert_eq!(receipt["replayed"], false);
            assert_eq!(receipt["can_discard"], true);
            let receipt_id = receipt["receipt_id"].as_str().unwrap().to_string();
            let journal_id: Uuid = receipt["journal_id"].as_str().unwrap().parse().unwrap();
            assert_eq!(receipt["href"], format!("/w/manila-trading/transactions/{journal_id}"));
            assert_eq!(journal_header_count(manila.id, user.id as i64).await?, before + 1);

            let status: StatusRow =
                with_workspace_context(manila.id, Some(user.id as i64), WorkspaceRole::Owner, async move |_| {
                    let mut rows: Vec<StatusRow> =
                        db::query!("SELECT status FROM journal_headers WHERE id = {journal_id}")
                            .select_as()
                            .await?;
                    Ok(rows.remove(0))
                })
                .await?;
            assert_eq!(status.status, "draft");

            // 4. Idempotent replay (lost response) returns the exact same receipt and never duplicates.
            let replay_res = writes_app
                .post(format!("{PREVIEW_PATH}/{review_id}/approve"))
                .acting_as(&user)
                .json(json!({ "nonce": nonce }))
                .await;
            assert_eq!(replay_res.status().as_u16(), 200, "body: {}", replay_res.text());
            let replay = replay_res.json();
            assert_eq!(replay["replayed"], true);
            assert_eq!(replay["receipt_id"], receipt_id);
            assert_eq!(replay["journal_id"], journal_id.to_string());
            assert_eq!(replay["href"], format!("/w/manila-trading/transactions/{journal_id}"));
            assert_eq!(journal_header_count(manila.id, user.id as i64).await?, before + 1);

            // 5. Fresh-approval discard preview + execution removes only the unchanged draft.
            let discard_preview_res = writes_app
                .post(format!(
                    "/w/manila-trading/assistant/draft-journal-receipts/{receipt_id}/discard-preview"
                ))
                .acting_as(&user)
                .await;
            assert_eq!(
                discard_preview_res.status().as_u16(),
                200,
                "body: {}",
                discard_preview_res.text()
            );
            let discard_preview = discard_preview_res.json();
            assert_eq!(discard_preview["kind"], "draft_journal_discard_preview");
            assert_eq!(discard_preview["operation"], "journals.discard_draft");
            let discard_review_id = discard_preview["review"]["review_id"].as_str().unwrap().to_string();
            let discard_nonce = discard_preview["review"]["nonce"].as_str().unwrap().to_string();

            let discard_res = writes_app
                .post(format!(
                    "/w/manila-trading/assistant/draft-journal-discard/{discard_review_id}/approve"
                ))
                .acting_as(&user)
                .json(json!({ "nonce": discard_nonce }))
                .await;
            assert_eq!(discard_res.status().as_u16(), 200, "body: {}", discard_res.text());
            let discard_receipt = discard_res.json();
            assert_eq!(discard_receipt["operation"], "journals.discard_draft");
            assert_eq!(discard_receipt["status"], "discarded_draft");
            assert_eq!(discard_receipt["posted_impact"], "0.00");
            assert_eq!(discard_receipt["replayed"], false);
            assert_eq!(discard_receipt["can_discard"], false);

            // Draft is deleted, durable receipts (create + discard) are preserved.
            assert_eq!(journal_header_count(manila.id, user.id as i64).await?, before);
            assert_eq!(receipt_count(manila.id, user.id as i64).await?, 2);

            // 6. Discard replay returns the same discard receipt cleanly.
            let discard_replay = writes_app
                .post(format!(
                    "/w/manila-trading/assistant/draft-journal-discard/{discard_review_id}/approve"
                ))
                .acting_as(&user)
                .json(json!({ "nonce": discard_nonce }))
                .await;
            assert_eq!(discard_replay.status().as_u16(), 200);
            assert_eq!(discard_replay.json()["replayed"], true);
            assert_eq!(discard_replay.json()["receipt_id"], discard_receipt["receipt_id"]);
            Ok(())
        })
        .await;
    drop(writes_app);
    external_database::drop_database(db_name).await?;
    result
}

#[tokio::test]
async fn p6_stale_account_edited_posted_and_cross_actor_fail_closed() -> laravel::Result<()> {
    let (writes_app, db_name) = migrated_draft_writes_app("p6_guards", true).await?;
    let result: laravel::Result<()> = writes_app
        .scope(async || {
            let (owner, manila) = demo().await?;
            let (acct_a, acct_b) = two_active_accounts(manila.id, owner.id as i64).await?;
            let before = journal_header_count(manila.id, owner.id as i64).await?;

            // A. Cross-actor isolation: second accountant in same workspace cannot approve owner's review.
            let other_user = with_admin_context(async move || {
                let mut created: Vec<User> = db::query!(
                    "INSERT INTO users (name, email, password, created_at, updated_at)
                     VALUES ('Second Accountant', 'second@books.local', 'hash', NOW(), NOW())
                     RETURNING *"
                )
                .select_as()
                .await?;
                let second = created.remove(0);
                let second_id = second.id as i64;
                let member_id = str::uuid();
                db::query!(
                    "INSERT INTO workspace_members (id, workspace_id, user_id, role, created_at, updated_at)
                     VALUES ({member_id}, {manila.id}, {second_id}, 'accountant', NOW(), NOW())"
                )
                .insert()
                .await?;
                Ok(second)
            })
            .await?;

            let owner_preview = writes_app
                .post(PREVIEW_PATH)
                .acting_as(&owner)
                .json(json!({
                    "entry_date": "2026-12-20",
                    "description": "Owner-bound review",
                    "lines": [
                        { "account_id": acct_a, "debit": "50.00", "credit": "0.00" },
                        { "account_id": acct_b, "debit": "0.00", "credit": "50.00" }
                    ]
                }))
                .await
                .json();
            let foreign = writes_app
                .post(format!(
                    "{PREVIEW_PATH}/{}/approve",
                    owner_preview["review"]["review_id"].as_str().unwrap()
                ))
                .acting_as(&other_user)
                .json(json!({ "nonce": owner_preview["review"]["nonce"].as_str().unwrap() }))
                .await;
            assert_eq!(foreign.status().as_u16(), 409, "body: {}", foreign.text());
            assert_eq!(journal_header_count(manila.id, owner.id as i64).await?, before);

            // B. Edited draft blocks discard (409).
            let p1 = writes_app
                .post(PREVIEW_PATH)
                .acting_as(&owner)
                .json(json!({
                    "entry_date": "2026-12-20",
                    "description": "Draft to be edited",
                    "lines": [
                        { "account_id": acct_a, "debit": "200.00", "credit": "0.00" },
                        { "account_id": acct_b, "debit": "0.00", "credit": "200.00" }
                    ]
                }))
                .await
                .json();
            let r1 = writes_app
                .post(format!(
                    "{PREVIEW_PATH}/{}/approve",
                    p1["review"]["review_id"].as_str().unwrap()
                ))
                .acting_as(&owner)
                .json(json!({ "nonce": p1["review"]["nonce"].as_str().unwrap() }))
                .await
                .json();
            let j1: Uuid = r1["journal_id"].as_str().unwrap().parse().unwrap();
            let rec1 = r1["receipt_id"].as_str().unwrap();

            with_workspace_context(
                manila.id,
                Some(owner.id as i64),
                WorkspaceRole::Owner,
                async move |_| {
                    db::query!("UPDATE journal_headers SET description = 'Edited manually' WHERE id = {j1}")
                        .update()
                        .await?;
                    Ok(())
                },
            )
            .await?;

            let edited_discard = writes_app
                .post(format!(
                    "/w/manila-trading/assistant/draft-journal-receipts/{rec1}/discard-preview"
                ))
                .acting_as(&owner)
                .await;
            assert_eq!(edited_discard.status().as_u16(), 409, "body: {}", edited_discard.text());

            // C. Posted draft blocks discard (409) and is never deleted.
            let p2 = writes_app
                .post(PREVIEW_PATH)
                .acting_as(&owner)
                .json(json!({
                    "entry_date": "2026-12-20",
                    "description": "Draft to be posted",
                    "lines": [
                        { "account_id": acct_a, "debit": "300.00", "credit": "0.00" },
                        { "account_id": acct_b, "debit": "0.00", "credit": "300.00" }
                    ]
                }))
                .await
                .json();
            let r2 = writes_app
                .post(format!(
                    "{PREVIEW_PATH}/{}/approve",
                    p2["review"]["review_id"].as_str().unwrap()
                ))
                .acting_as(&owner)
                .json(json!({ "nonce": p2["review"]["nonce"].as_str().unwrap() }))
                .await
                .json();
            let j2: Uuid = r2["journal_id"].as_str().unwrap().parse().unwrap();
            let rec2 = r2["receipt_id"].as_str().unwrap();

            with_workspace_context(
                manila.id,
                Some(owner.id as i64),
                WorkspaceRole::Owner,
                async move |_| {
                    JournalService::post_draft(manila.id, owner.id as i64, j2).await?;
                    Ok(())
                },
            )
            .await?;

            let posted_discard = writes_app
                .post(format!(
                    "/w/manila-trading/assistant/draft-journal-receipts/{rec2}/discard-preview"
                ))
                .acting_as(&owner)
                .await;
            assert_eq!(posted_discard.status().as_u16(), 409, "body: {}", posted_discard.text());

            // D. Stale account deactivation between preview and approval returns 409.
            let count_before_stale = journal_header_count(manila.id, owner.id as i64).await?;
            let p3 = writes_app
                .post(PREVIEW_PATH)
                .acting_as(&owner)
                .json(json!({
                    "entry_date": "2026-12-20",
                    "description": "Will become stale",
                    "lines": [
                        { "account_id": acct_a, "debit": "100.00", "credit": "0.00" },
                        { "account_id": acct_b, "debit": "0.00", "credit": "100.00" }
                    ]
                }))
                .await
                .json();
            with_workspace_context(
                manila.id,
                Some(owner.id as i64),
                WorkspaceRole::Owner,
                async move |_| {
                    db::query!("UPDATE accounts SET is_active = false WHERE id = {acct_a}")
                        .update()
                        .await?;
                    Ok(())
                },
            )
            .await?;
            let stale_approve = writes_app
                .post(format!(
                    "{PREVIEW_PATH}/{}/approve",
                    p3["review"]["review_id"].as_str().unwrap()
                ))
                .acting_as(&owner)
                .json(json!({ "nonce": p3["review"]["nonce"].as_str().unwrap() }))
                .await;
            assert_eq!(stale_approve.status().as_u16(), 409, "body: {}", stale_approve.text());
            assert_eq!(
                journal_header_count(manila.id, owner.id as i64).await?,
                count_before_stale
            );
            Ok(())
        })
        .await;
    drop(writes_app);
    external_database::drop_database(db_name).await?;
    result
}

#[tokio::test]
async fn p6_rejected_review_location_edit_and_currency_change_fail_closed() -> laravel::Result<()> {
    let (writes_app, db_name) = migrated_draft_writes_app("p6_regression", true).await?;
    let result: laravel::Result<()> = writes_app
        .scope(async || {
            let (owner, manila) = demo().await?;
            let (acct_a, acct_b) = two_active_accounts(manila.id, owner.id as i64).await?;
            let count_before_stale = journal_header_count(manila.id, owner.id as i64).await?;

            // E. Rejected review remains permanently consumed even after restoring acct_a to active.
            let p3 = writes_app
                .post(PREVIEW_PATH)
                .acting_as(&owner)
                .json(json!({
                    "entry_date": "2026-12-20",
                    "description": "Will become stale then restored",
                    "lines": [
                        { "account_id": acct_a, "debit": "100.00", "credit": "0.00" },
                        { "account_id": acct_b, "debit": "0.00", "credit": "100.00" }
                    ]
                }))
                .await
                .json();
            with_workspace_context(manila.id, Some(owner.id as i64), WorkspaceRole::Owner, async move |_| {
                db::query!("UPDATE accounts SET is_active = false WHERE id = {acct_a}")
                    .update()
                    .await?;
                Ok(())
            })
            .await?;
            let stale_approve = writes_app
                .post(format!(
                    "{PREVIEW_PATH}/{}/approve",
                    p3["review"]["review_id"].as_str().unwrap()
                ))
                .acting_as(&owner)
                .json(json!({ "nonce": p3["review"]["nonce"].as_str().unwrap() }))
                .await;
            assert_eq!(stale_approve.status().as_u16(), 409, "body: {}", stale_approve.text());

            with_workspace_context(manila.id, Some(owner.id as i64), WorkspaceRole::Owner, async move |_| {
                db::query!("UPDATE accounts SET is_active = true WHERE id = {acct_a}")
                    .update()
                    .await?;
                Ok(())
            })
            .await?;
            let retry_after_restore = writes_app
                .post(format!(
                    "{PREVIEW_PATH}/{}/approve",
                    p3["review"]["review_id"].as_str().unwrap()
                ))
                .acting_as(&owner)
                .json(json!({ "nonce": p3["review"]["nonce"].as_str().unwrap() }))
                .await;
            assert_eq!(
                retry_after_restore.status().as_u16(),
                409,
                "rejected review must not become reusable: {}",
                retry_after_restore.text()
            );
            assert_eq!(
                journal_header_count(manila.id, owner.id as i64).await?,
                count_before_stale
            );

            // F. Location-only line edit (updating journal_lines.updated_at) blocks discard.
            let p4 = writes_app
                .post(PREVIEW_PATH)
                .acting_as(&owner)
                .json(json!({
                    "entry_date": "2026-12-20",
                    "description": "Draft for location edit check",
                    "lines": [
                        { "account_id": acct_a, "debit": "75.00", "credit": "0.00" },
                        { "account_id": acct_b, "debit": "0.00", "credit": "75.00" }
                    ]
                }))
                .await
                .json();
            let r4 = writes_app
                .post(format!(
                    "{PREVIEW_PATH}/{}/approve",
                    p4["review"]["review_id"].as_str().unwrap()
                ))
                .acting_as(&owner)
                .json(json!({ "nonce": p4["review"]["nonce"].as_str().unwrap() }))
                .await
                .json();
            let j4: Uuid = r4["journal_id"].as_str().unwrap().parse().unwrap();
            let rec4 = r4["receipt_id"].as_str().unwrap();
            with_workspace_context(manila.id, Some(owner.id as i64), WorkspaceRole::Owner, async move |_| {
                db::query!(
                    "UPDATE journal_lines SET updated_at = updated_at + INTERVAL '5 seconds' WHERE journal_header_id = {j4}"
                )
                .update()
                .await?;
                Ok(())
            })
            .await?;
            let loc_edited_discard = writes_app
                .post(format!(
                    "/w/manila-trading/assistant/draft-journal-receipts/{rec4}/discard-preview"
                ))
                .acting_as(&owner)
                .await;
            assert_eq!(
                loc_edited_discard.status().as_u16(),
                409,
                "location/line edit must block discard: {}",
                loc_edited_discard.text()
            );

            // G. Workspace currency change between preview and approval rejects with 409.
            let count_before_fx = journal_header_count(manila.id, owner.id as i64).await?;
            let p5 = writes_app
                .post(PREVIEW_PATH)
                .acting_as(&owner)
                .json(json!({
                    "entry_date": "2026-12-20",
                    "description": "Draft before currency change",
                    "lines": [
                        { "account_id": acct_a, "debit": "90.00", "credit": "0.00" },
                        { "account_id": acct_b, "debit": "0.00", "credit": "90.00" }
                    ]
                }))
                .await
                .json();
            with_workspace_context(manila.id, Some(owner.id as i64), WorkspaceRole::Owner, async move |_| {
                db::query!("UPDATE workspaces SET functional_currency = 'USD' WHERE id = {manila.id}")
                    .update()
                    .await?;
                Ok(())
            })
            .await?;
            let currency_stale = writes_app
                .post(format!(
                    "{PREVIEW_PATH}/{}/approve",
                    p5["review"]["review_id"].as_str().unwrap()
                ))
                .acting_as(&owner)
                .json(json!({ "nonce": p5["review"]["nonce"].as_str().unwrap() }))
                .await;
            assert_eq!(
                currency_stale.status().as_u16(),
                409,
                "currency change must invalidate preview: {}",
                currency_stale.text()
            );
            assert_eq!(
                journal_header_count(manila.id, owner.id as i64).await?,
                count_before_fx
            );
            Ok(())
        })
        .await;
    drop(writes_app);
    external_database::drop_database(db_name).await?;
    result
}
