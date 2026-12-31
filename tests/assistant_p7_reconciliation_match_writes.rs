#[path = "support/external_database.rs"]
mod external_database;

use app::accounting::{
    CreateFinancialAccountInput, CreateJournalInput, CreateReconciliationInput, FinancialAccountService,
    JournalLineInput, JournalService, ReconciliationService, StatementLineInput, TransactionKind,
};
use app::models::{User, Workspace, WorkspaceRole};
use app::seeders::seed_demo_workspaces;
use app::tenancy::{with_admin_context, with_workspace_context};
use laravel::{
    db,
    foundation::Application,
    hash::Password,
    model::create,
    numeric::Decimal,
    str::{self, Uuid},
    testing::{MakesConsoleRequests, MakesHttpRequests},
    time::civil::Date,
};
use serde_json::json;

const MATCH_PREVIEW_PATH: &str = "/w/manila-trading/assistant/reconciliation-match-preview";

struct ReconFixture {
    reconciliation_id: Uuid,
    statement_line_id: Uuid,
    journal_line_id: Uuid,
    second_statement_line_id: Uuid,
    second_journal_line_id: Uuid,
}

fn dec(s: &str) -> Decimal {
    s.parse::<Decimal>().expect("valid decimal")
}

fn dt(s: &str) -> Date {
    s.parse::<Date>().expect("valid date")
}

/// The approval of a match belongs to the bank page, so it works while the chat is closed.
async fn migrated_writes_app(prefix: &str, enabled: bool) -> laravel::Result<(Application, String)> {
    let database = format!("{prefix}_{}", str::uuid().simple());
    external_database::admin_execute(format!("CREATE DATABASE {database}")).await?;
    let url = external_database::database_url(&database)?;
    let external_app = app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("DATABASE_URL", url.clone()),
            ("ADMIN_DATABASE_URL", url),
            ("BOOKS_ASSISTANT_CHAT", "false".to_string()),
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

async fn create_member(workspace_id: Uuid, email: &str, role: WorkspaceRole) -> laravel::Result<User> {
    let pw = Password::from("ReconWrite!2026");
    let user = create!(User {
        name: "Test Member",
        email,
        password: &pw,
    })
    .await?;
    let member_id = str::uuid();
    let user_id = user.id as i64;
    let role_str = role.as_str().to_string();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({member_id}, {workspace_id}, {user_id}, {role_str})"
        )
        .insert()
        .await
    })
    .await?;
    Ok(user)
}

async fn setup_reconciliation_fixture(workspace: &Workspace, actor_id: i64) -> laravel::Result<ReconFixture> {
    let workspace_id = workspace.id;
    let currency = workspace.functional_currency.clone();

    with_workspace_context(workspace_id, Some(actor_id), WorkspaceRole::Owner, async move |_| {
        let bank_account_id: Uuid = db::query!(
            "SELECT id
             FROM accounts
             WHERE workspace_id = {workspace_id}
               AND is_active = true
               AND account_type = 'asset'
               AND NOT EXISTS (
                   SELECT 1 FROM financial_accounts fa
                   WHERE fa.workspace_id = accounts.workspace_id AND fa.account_id = accounts.id
               )
             ORDER BY account_number
             LIMIT 1"
        )
        .scalar()
        .await?
        .expect("unlinked asset account");
        let offset_account_id: Uuid = db::query!(
            "SELECT id
             FROM accounts
             WHERE workspace_id = {workspace_id}
               AND is_active = true
               AND id != {bank_account_id}
             ORDER BY account_number
             LIMIT 1"
        )
        .scalar()
        .await?
        .expect("offset account");

        let fa = FinancialAccountService::create(
            workspace_id,
            CreateFinancialAccountInput {
                account_id: bank_account_id,
                name: format!("Assistant Recon Bank {}", str::uuid().simple()),
                institution_name: Some("Demo Bank".into()),
                account_mask: Some("4242".into()),
                account_kind: "bank".into(),
                currency_code: Some(currency.clone()),
            },
        )
        .await?;

        let j1 = JournalService::create_journal(
            workspace_id,
            &currency,
            actor_id,
            CreateJournalInput {
                entry_date: dt("2026-12-10"),
                transaction_type: TransactionKind::Journal,
                description: "Customer deposit 1".into(),
                reference: Some("DEP-1001".into()),
                currency_code: currency.clone(),
                exchange_rate: None,
                party_id: None,
                idempotency_key: None,
                lines: vec![
                    JournalLineInput {
                        account_id: bank_account_id,
                        description: Some("Bank inflow 1".into()),
                        debit: dec("250.00"),
                        credit: dec("0.00"),
                        party_id: None,
                        tax_code_id: None,
                        dimension_id: None,
                    },
                    JournalLineInput {
                        account_id: offset_account_id,
                        description: Some("Offset 1".into()),
                        debit: dec("0.00"),
                        credit: dec("250.00"),
                        party_id: None,
                        tax_code_id: None,
                        dimension_id: None,
                    },
                ],
            },
            true,
        )
        .await?;
        let journal_line_id = j1
            .lines
            .iter()
            .find(|l| l.account_id == bank_account_id)
            .expect("bank journal line 1")
            .id;

        let j2 = JournalService::create_journal(
            workspace_id,
            &currency,
            actor_id,
            CreateJournalInput {
                entry_date: dt("2026-12-12"),
                transaction_type: TransactionKind::Journal,
                description: "Customer deposit 2".into(),
                reference: Some("DEP-1002".into()),
                currency_code: currency.clone(),
                exchange_rate: None,
                party_id: None,
                idempotency_key: None,
                lines: vec![
                    JournalLineInput {
                        account_id: bank_account_id,
                        description: Some("Bank inflow 2".into()),
                        debit: dec("100.00"),
                        credit: dec("0.00"),
                        party_id: None,
                        tax_code_id: None,
                        dimension_id: None,
                    },
                    JournalLineInput {
                        account_id: offset_account_id,
                        description: Some("Offset 2".into()),
                        debit: dec("0.00"),
                        credit: dec("100.00"),
                        party_id: None,
                        tax_code_id: None,
                        dimension_id: None,
                    },
                ],
            },
            true,
        )
        .await?;
        let second_journal_line_id = j2
            .lines
            .iter()
            .find(|l| l.account_id == bank_account_id)
            .expect("bank journal line 2")
            .id;

        let rec = ReconciliationService::create(
            workspace_id,
            CreateReconciliationInput {
                financial_account_id: fa.id,
                statement_start_date: dt("2026-12-01"),
                statement_end_date: dt("2026-12-31"),
                beginning_balance: Some(dec("0.00")),
                statement_ending_balance: dec("350.00"),
            },
        )
        .await?;

        let lines = ReconciliationService::add_statement_lines(
            workspace_id,
            rec.id,
            vec![
                StatementLineInput {
                    transaction_date: dt("2026-12-10"),
                    description: "Deposit DEP-1001".into(),
                    reference: Some("DEP-1001".into()),
                    amount: dec("250.00"),
                    external_id: Some("EXT-1001".into()),
                    bbox: None,
                    page: None,
                },
                StatementLineInput {
                    transaction_date: dt("2026-12-12"),
                    description: "Deposit DEP-1002".into(),
                    reference: Some("DEP-1002".into()),
                    amount: dec("100.00"),
                    external_id: Some("EXT-1002".into()),
                    bbox: None,
                    page: None,
                },
            ],
        )
        .await?;

        Ok(ReconFixture {
            reconciliation_id: rec.id,
            statement_line_id: lines[0].id,
            journal_line_id,
            second_statement_line_id: lines[1].id,
            second_journal_line_id,
        })
    })
    .await
}

async fn match_count(reconciliation_id: Uuid) -> laravel::Result<i64> {
    with_admin_context(async move || {
        let count: i64 = db::query!(
            "SELECT COUNT(*)::bigint FROM reconciliation_matches WHERE reconciliation_id = {reconciliation_id}"
        )
        .scalar()
        .await?
        .unwrap_or(0);
        Ok(count)
    })
    .await
}

#[laravel::test]
async fn p7_kill_switch_blocks_execution_by_default(app: Application) -> laravel::Result<()> {
    let (user, manila) = demo().await?;
    let fx = setup_reconciliation_fixture(&manila, user.id as i64).await?;

    let preview_res = app
        .post(MATCH_PREVIEW_PATH)
        .acting_as(&user)
        .json(json!({
            "reconciliation_id": fx.reconciliation_id,
            "statement_line_id": fx.statement_line_id,
            "journal_line_ids": [fx.journal_line_id],
        }))
        .await;
    assert_eq!(preview_res.status().as_u16(), 200, "body: {}", preview_res.text());
    let body = preview_res.json();
    assert_eq!(body["kind"], "reconciliation_match_preview");
    assert_eq!(body["operation"], "reconciliation.confirm_match");
    assert_eq!(body["writes_enabled"], false);
    assert_eq!(body["mode"], "preview_only");
    assert!(body.get("review").is_none());
    assert_eq!(body["cleared_balance_before"], "0.00");
    assert_eq!(body["cleared_balance_after"], "250.00");
    assert_eq!(body["difference_before"], "350.00");
    assert_eq!(body["difference_after"], "100.00");
    assert_eq!(match_count(fx.reconciliation_id).await?, 0);

    let approve_res = app
        .post(format!("{MATCH_PREVIEW_PATH}/{}/approve", str::uuid()))
        .acting_as(&user)
        .json(json!({ "nonce": "fake-nonce" }))
        .await;
    assert_eq!(approve_res.status().as_u16(), 403);
    assert_eq!(match_count(fx.reconciliation_id).await?, 0);

    Ok(())
}

#[tokio::test]
async fn p7_happy_path_preview_approve_replay_and_fresh_approval_unmatch() -> laravel::Result<()> {
    let (writes_app, database) = migrated_writes_app("p7_recon_happy", true).await?;

    let result: laravel::Result<()> = writes_app
        .scope(async || {
            let (user, manila) = demo().await?;
            let fx = setup_reconciliation_fixture(&manila, user.id as i64).await?;

            let preview_res = writes_app
                .post(MATCH_PREVIEW_PATH)
                .acting_as(&user)
                .json(json!({
                    "reconciliation_id": fx.reconciliation_id,
                    "statement_line_id": fx.statement_line_id,
                    "journal_line_ids": [fx.journal_line_id],
                }))
                .await;
            assert_eq!(preview_res.status().as_u16(), 200, "body: {}", preview_res.text());
            let preview = preview_res.json();
            assert_eq!(preview["writes_enabled"], true);
            assert_eq!(preview["mode"], "approval_ready");
            assert_eq!(preview["difference_before"], "350.00");
            assert_eq!(preview["difference_after"], "100.00");
            let review_id = preview["review"]["review_id"].as_str().expect("review_id").to_string();
            let nonce = preview["review"]["nonce"].as_str().expect("nonce").to_string();
            assert_eq!(match_count(fx.reconciliation_id).await?, 0);

            // Wrong nonce rejected before consumption.
            let bad_nonce = writes_app
                .post(format!("{MATCH_PREVIEW_PATH}/{review_id}/approve"))
                .acting_as(&user)
                .json(json!({ "nonce": "wrong-nonce" }))
                .await;
            assert_eq!(bad_nonce.status().as_u16(), 409);
            assert_eq!(match_count(fx.reconciliation_id).await?, 0);

            // Valid approval executes match and persists receipt.
            let approve_res = writes_app
                .post(format!("{MATCH_PREVIEW_PATH}/{review_id}/approve"))
                .acting_as(&user)
                .json(json!({ "nonce": nonce }))
                .await;
            assert_eq!(approve_res.status().as_u16(), 200, "body: {}", approve_res.text());
            let receipt = approve_res.json();
            assert_eq!(receipt["status"], "matched");
            assert_eq!(receipt["replayed"], false);
            assert_eq!(receipt["can_unmatch"], true);
            assert_eq!(receipt["difference_before"], "350.00");
            assert_eq!(receipt["difference_after"], "100.00");
            assert_eq!(match_count(fx.reconciliation_id).await?, 1);
            let receipt_id = receipt["receipt_id"].as_str().expect("receipt_id").to_string();

            // Lost-response idempotent replay returns same receipt without duplicating matches.
            let replay_res = writes_app
                .post(format!("{MATCH_PREVIEW_PATH}/{review_id}/approve"))
                .acting_as(&user)
                .json(json!({ "nonce": nonce }))
                .await;
            assert_eq!(replay_res.status().as_u16(), 200, "body: {}", replay_res.text());
            let replay = replay_res.json();
            assert_eq!(replay["receipt_id"], receipt_id);
            assert_eq!(replay["replayed"], true);
            assert_eq!(match_count(fx.reconciliation_id).await?, 1);

            // Fresh-approval unmatch preview + approve reverses the match cleanly.
            let unmatch_preview_res = writes_app
                .post(format!(
                    "/w/manila-trading/assistant/reconciliation-match-receipts/{receipt_id}/unmatch-preview"
                ))
                .acting_as(&user)
                .json(json!({}))
                .await;
            assert_eq!(
                unmatch_preview_res.status().as_u16(),
                200,
                "body: {}",
                unmatch_preview_res.text()
            );
            let unmatch_preview = unmatch_preview_res.json();
            assert_eq!(unmatch_preview["operation"], "reconciliation.unmatch");
            assert_eq!(unmatch_preview["difference_before"], "100.00");
            assert_eq!(unmatch_preview["difference_after"], "350.00");
            let unmatch_review_id = unmatch_preview["review"]["review_id"]
                .as_str()
                .expect("unmatch review_id")
                .to_string();
            let unmatch_nonce = unmatch_preview["review"]["nonce"]
                .as_str()
                .expect("unmatch nonce")
                .to_string();

            let unmatch_approve_res = writes_app
                .post(format!(
                    "/w/manila-trading/assistant/reconciliation-unmatch/{unmatch_review_id}/approve"
                ))
                .acting_as(&user)
                .json(json!({ "nonce": unmatch_nonce }))
                .await;
            assert_eq!(
                unmatch_approve_res.status().as_u16(),
                200,
                "body: {}",
                unmatch_approve_res.text()
            );
            let unmatch_receipt = unmatch_approve_res.json();
            assert_eq!(unmatch_receipt["status"], "unmatched");
            assert_eq!(unmatch_receipt["can_unmatch"], false);
            assert_eq!(unmatch_receipt["difference_before"], "100.00");
            assert_eq!(unmatch_receipt["difference_after"], "350.00");
            assert_eq!(match_count(fx.reconciliation_id).await?, 0);

            // Second unmatch preview on already-unmatched receipt fails with 409.
            let second_unmatch = writes_app
                .post(format!(
                    "/w/manila-trading/assistant/reconciliation-match-receipts/{receipt_id}/unmatch-preview"
                ))
                .acting_as(&user)
                .json(json!({}))
                .await;
            assert_eq!(second_unmatch.status().as_u16(), 409);

            Ok(())
        })
        .await;

    let _ = external_database::admin_execute(format!("DROP DATABASE IF EXISTS {database} WITH (FORCE)")).await;
    result
}

#[tokio::test]
async fn p7_role_and_cross_actor_isolation_enforced() -> laravel::Result<()> {
    let (writes_app, database) = migrated_writes_app("p7_recon_rbac", true).await?;

    let result: laravel::Result<()> = writes_app
        .scope(async || {
            let (owner, manila) = demo().await?;
            let viewer = create_member(manila.id, "recon-viewer@books.local", WorkspaceRole::Viewer).await?;
            let other_owner = create_member(manila.id, "recon-owner2@books.local", WorkspaceRole::Owner).await?;
            let fx = setup_reconciliation_fixture(&manila, owner.id as i64).await?;

            // Viewer cannot preview reconciliation matches.
            let viewer_res = writes_app
                .post(MATCH_PREVIEW_PATH)
                .acting_as(&viewer)
                .json(json!({
                    "reconciliation_id": fx.reconciliation_id,
                    "statement_line_id": fx.statement_line_id,
                    "journal_line_ids": [fx.journal_line_id],
                }))
                .await;
            assert_eq!(viewer_res.status().as_u16(), 403);

            // Owner creates preview; another owner cannot approve it.
            let preview_res = writes_app
                .post(MATCH_PREVIEW_PATH)
                .acting_as(&owner)
                .json(json!({
                    "reconciliation_id": fx.reconciliation_id,
                    "statement_line_id": fx.statement_line_id,
                    "journal_line_ids": [fx.journal_line_id],
                }))
                .await;
            assert_eq!(preview_res.status().as_u16(), 200);
            let preview = preview_res.json();
            let review_id = preview["review"]["review_id"].as_str().expect("review_id").to_string();
            let nonce = preview["review"]["nonce"].as_str().expect("nonce").to_string();

            let cross_approve = writes_app
                .post(format!("{MATCH_PREVIEW_PATH}/{review_id}/approve"))
                .acting_as(&other_owner)
                .json(json!({ "nonce": nonce }))
                .await;
            assert_eq!(cross_approve.status().as_u16(), 409);
            assert_eq!(match_count(fx.reconciliation_id).await?, 0);

            // Original owner approves; other owner cannot see or unmatch-preview their receipt (RLS).
            let receipt_res = writes_app
                .post(format!("{MATCH_PREVIEW_PATH}/{review_id}/approve"))
                .acting_as(&owner)
                .json(json!({ "nonce": nonce }))
                .await;
            assert_eq!(receipt_res.status().as_u16(), 200);
            let receipt = receipt_res.json();
            let receipt_id = receipt["receipt_id"].as_str().expect("receipt_id").to_string();

            let cross_unmatch = writes_app
                .post(format!(
                    "/w/manila-trading/assistant/reconciliation-match-receipts/{receipt_id}/unmatch-preview"
                ))
                .acting_as(&other_owner)
                .json(json!({}))
                .await;
            assert_eq!(cross_unmatch.status().as_u16(), 404);

            Ok(())
        })
        .await;

    let _ = external_database::admin_execute(format!("DROP DATABASE IF EXISTS {database} WITH (FORCE)")).await;
    result
}

#[tokio::test]
async fn p7_stale_preview_and_modified_match_rejected() -> laravel::Result<()> {
    let (writes_app, database) = migrated_writes_app("p7_recon_stale", true).await?;

    let result: laravel::Result<()> = writes_app
        .scope(async || {
            let (owner, manila) = demo().await?;
            let fx = setup_reconciliation_fixture(&manila, owner.id as i64).await?;

            // Preview line 1, then ignore line 1 before approving -> 409 stale.
            let preview_res = writes_app
                .post(MATCH_PREVIEW_PATH)
                .acting_as(&owner)
                .json(json!({
                    "reconciliation_id": fx.reconciliation_id,
                    "statement_line_id": fx.statement_line_id,
                    "journal_line_ids": [fx.journal_line_id],
                }))
                .await;
            assert_eq!(preview_res.status().as_u16(), 200);
            let preview = preview_res.json();
            let review_id = preview["review"]["review_id"].as_str().expect("review_id").to_string();
            let nonce = preview["review"]["nonce"].as_str().expect("nonce").to_string();

            with_workspace_context(
                manila.id,
                Some(owner.id as i64),
                WorkspaceRole::Owner,
                async move |_| {
                    ReconciliationService::set_statement_line_ignored(
                        manila.id,
                        owner.id as i64,
                        fx.reconciliation_id,
                        fx.statement_line_id,
                        true,
                    )
                    .await?;
                    Ok(())
                },
            )
            .await?;

            let stale_approve = writes_app
                .post(format!("{MATCH_PREVIEW_PATH}/{review_id}/approve"))
                .acting_as(&owner)
                .json(json!({ "nonce": nonce }))
                .await;
            assert_eq!(stale_approve.status().as_u16(), 409);
            assert_eq!(match_count(fx.reconciliation_id).await?, 0);

            // Match line 2 via assistant, then replace its match manually -> unmatch-preview rejects 409.
            let p2_res = writes_app
                .post(MATCH_PREVIEW_PATH)
                .acting_as(&owner)
                .json(json!({
                    "reconciliation_id": fx.reconciliation_id,
                    "statement_line_id": fx.second_statement_line_id,
                    "journal_line_ids": [fx.second_journal_line_id],
                }))
                .await;
            assert_eq!(p2_res.status().as_u16(), 200);
            let p2 = p2_res.json();
            let r2 = p2["review"]["review_id"].as_str().expect("r2").to_string();
            let n2 = p2["review"]["nonce"].as_str().expect("n2").to_string();

            let rec2_res = writes_app
                .post(format!("{MATCH_PREVIEW_PATH}/{r2}/approve"))
                .acting_as(&owner)
                .json(json!({ "nonce": n2 }))
                .await;
            assert_eq!(rec2_res.status().as_u16(), 200);
            let rec2 = rec2_res.json();
            let receipt_id = rec2["receipt_id"].as_str().expect("receipt_id").to_string();

            // Manually re-match line 2 so a new match UUID is minted (snapshot_hash changes).
            with_workspace_context(
                manila.id,
                Some(owner.id as i64),
                WorkspaceRole::Owner,
                async move |_| {
                    ReconciliationService::match_statement_line(
                        manila.id,
                        owner.id as i64,
                        fx.reconciliation_id,
                        fx.second_statement_line_id,
                        vec![fx.second_journal_line_id],
                    )
                    .await?;
                    Ok(())
                },
            )
            .await?;

            let modified_unmatch = writes_app
                .post(format!(
                    "/w/manila-trading/assistant/reconciliation-match-receipts/{receipt_id}/unmatch-preview"
                ))
                .acting_as(&owner)
                .json(json!({}))
                .await;
            assert_eq!(modified_unmatch.status().as_u16(), 409);

            Ok(())
        })
        .await;

    let _ = external_database::admin_execute(format!("DROP DATABASE IF EXISTS {database} WITH (FORCE)")).await;
    result
}

#[tokio::test]
async fn p7_unmatch_succeeds_even_after_matched_journal_is_voided() -> laravel::Result<()> {
    let (writes_app, database) = migrated_writes_app("p7_recon_voided_undo", true).await?;

    let result: laravel::Result<()> = writes_app
        .scope(async || {
            let (owner, manila) = demo().await?;
            let fx = setup_reconciliation_fixture(&manila, owner.id as i64).await?;

            // Match line 1 via assistant.
            let preview = writes_app
                .post(MATCH_PREVIEW_PATH)
                .acting_as(&owner)
                .json(json!({
                    "reconciliation_id": fx.reconciliation_id,
                    "statement_line_id": fx.statement_line_id,
                    "journal_line_ids": [fx.journal_line_id],
                }))
                .await
                .json();
            let review_id = preview["review"]["review_id"].as_str().expect("review_id").to_string();
            let nonce = preview["review"]["nonce"].as_str().expect("nonce").to_string();

            let receipt_res = writes_app
                .post(format!("{MATCH_PREVIEW_PATH}/{review_id}/approve"))
                .acting_as(&owner)
                .json(json!({ "nonce": nonce }))
                .await;
            assert_eq!(receipt_res.status().as_u16(), 200);
            let receipt_id = receipt_res.json()["receipt_id"]
                .as_str()
                .expect("receipt_id")
                .to_string();

            // Void the matched journal directly so ReconciliationService::get_detail would fail.
            with_workspace_context(
                manila.id,
                Some(owner.id as i64),
                WorkspaceRole::Owner,
                async move |_| {
                    let jh_id: Uuid = db::query!(
                        "SELECT journal_header_id FROM journal_lines
                     WHERE id = {fx.journal_line_id} AND workspace_id = {manila.id}"
                    )
                    .scalar()
                    .await?
                    .expect("journal_header_id");
                    JournalService::void_journal(manila.id, owner.id as i64, jh_id).await?;
                    Ok(())
                },
            )
            .await?;

            // Fresh-approval unmatch preview & approve still succeed to clear the voided match.
            let unmatch_preview_res = writes_app
                .post(format!(
                    "/w/manila-trading/assistant/reconciliation-match-receipts/{receipt_id}/unmatch-preview"
                ))
                .acting_as(&owner)
                .json(json!({}))
                .await;
            assert_eq!(
                unmatch_preview_res.status().as_u16(),
                200,
                "body: {}",
                unmatch_preview_res.text()
            );
            let up = unmatch_preview_res.json();
            let ur = up["review"]["review_id"].as_str().expect("ur").to_string();
            let un = up["review"]["nonce"].as_str().expect("un").to_string();

            let unmatch_approve_res = writes_app
                .post(format!(
                    "/w/manila-trading/assistant/reconciliation-unmatch/{ur}/approve"
                ))
                .acting_as(&owner)
                .json(json!({ "nonce": un }))
                .await;
            assert_eq!(
                unmatch_approve_res.status().as_u16(),
                200,
                "body: {}",
                unmatch_approve_res.text()
            );
            assert_eq!(unmatch_approve_res.json()["status"], "unmatched");
            assert_eq!(match_count(fx.reconciliation_id).await?, 0);

            Ok(())
        })
        .await;

    let _ = external_database::admin_execute(format!("DROP DATABASE IF EXISTS {database} WITH (FORCE)")).await;
    result
}
