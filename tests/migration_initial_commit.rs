use std::io::Write;

use app::migration::reference_data::ReferenceDataApplicationService;
use app::models::{User, WorkspaceRole};
use app::tenancy::with_workspace_context;
use laravel::Application;
use laravel::db;
use laravel::str::Uuid;
use laravel::testing::MakesHttpRequests;
use serde_json::json;
use zip::write::SimpleFileOptions;

async fn create_user(email: &str) -> User {
    let email = email.to_string();
    User::factory()
        .state(move |user, _| user.email(email.clone()))
        .create()
        .await
        .expect("create user")
}

fn build_qbo_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in entries {
            zip.start_file(*name, options).expect("start zip entry");
            zip.write_all(bytes).expect("write zip entry");
        }
        zip.finish().expect("finish zip");
    }
    cursor.into_inner()
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr_c_end_to_end_http_initial_commit_and_post_commit_verification_without_sql_shortcuts(
    app: Application,
) -> laravel::Result<()> {
    let owner = create_user("pr-c-owner@example.com").await;

    // 1. Create blank migration workspace via HTTP.
    let ws_res = app
        .post("/workspaces")
        .acting_as(&owner)
        .json(json!({
            "name": "PR C Migration Co",
            "slug": "pr-c-e2e",
            "functional_currency": "PHP",
            "timezone": "Asia/Manila",
            "blank_for_migration": true,
        }))
        .await;
    ws_res.assert_status(201);
    let ws_id: Uuid = ws_res.json()["workspace"]["id"].as_str().unwrap().parse().unwrap();

    // 2. Upload a multi-family QBO ZIP (accounts + journal + bank transactions) via HTTP.
    let zip_bytes = build_qbo_zip(&[
        (
            "ChartOfAccounts.csv",
            b"Account Number,Account Name,Account Type,Detail Type,Currency\n1010,Operating Bank,asset,bank,PHP\n4000,Sales Revenue,revenue,Sales of Product Income,PHP\n",
        ),
        (
            "Journal.csv",
            b"Date,Transaction Type,Num,Account,Debit,Credit,Memo,Currency\n2026-11-05,Journal Entry,JE-1,Operating Bank,500.00,,Initial sale,PHP\n2026-11-05,Journal Entry,JE-1,Sales Revenue,,500.00,Initial sale,PHP\n",
        ),
        (
            "Operating Bank.csv",
            b"Date,Description,Amount,Account Name,Currency\n2026-11-06,Customer Deposit,250.00,Operating Bank,PHP\n",
        ),
    ]);
    let zip_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &zip_bytes);

    let import_res = app
        .post("/w/pr-c-e2e/migration/imports")
        .acting_as(&owner)
        .json(json!({
            "filename": "qbo-export.zip",
            "content_type": "application/zip",
            "content_base64": zip_b64,
            "idempotency_key": "pr-c-e2e-import-1",
            "migration_mode": "full_history",
            "cutoff_date": "2026-11-30",
        }))
        .await;
    import_res.assert_status(201);
    let batch_id: Uuid = import_res.json()["import"]["batch_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(import_res.json()["import"]["status"], "mapping_review");

    // 3. Generate mapping proposals via HTTP.
    let gen_res = app
        .post(format!("/w/pr-c-e2e/migration/batches/{batch_id}/mapping-proposals"))
        .acting_as(&owner)
        .json(json!({}))
        .await;
    gen_res.assert_status(201);

    // 4. List and approve every pending mapping proposal via HTTP.
    let list_res = app
        .get(format!("/w/pr-c-e2e/migration/batches/{batch_id}/mappings"))
        .acting_as(&owner)
        .await;
    list_res.assert_status(200);
    let mappings = list_res.json()["mappings"].as_array().unwrap().clone();
    assert!(!mappings.is_empty());
    for (idx, mapping) in mappings.iter().enumerate() {
        let mapping_id = mapping["mapping_id"].as_str().unwrap();
        let version = mapping["mapping_version"].as_i64().unwrap();
        let dep_sha = mapping["dependency_input_sha256"].as_str().unwrap();
        let signoff_res = app
            .post(format!("/w/pr-c-e2e/migration/mappings/{mapping_id}/signoff"))
            .acting_as(&owner)
            .json(json!({
                "decision_type": "create_new",
                "expected_mapping_version": version,
                "expected_dependency_input_sha256": dep_sha,
                "idempotency_key": format!("pr-c-signoff-{idx}"),
                "accountant_note": "Approved in E2E HTTP flow",
            }))
            .await;
        signoff_res.assert_status(201);
    }

    // 5. Run pre-commit validation via HTTP -> reaches ready_for_commit.
    let pre_res = app
        .post(format!(
            "/w/pr-c-e2e/migration/batches/{batch_id}/pre-commit-validation"
        ))
        .acting_as(&owner)
        .json(json!({}))
        .await;
    pre_res.assert_status(201);
    if pre_res.json()["verification"]["overall_result"] != "passed" {
        let report_id = pre_res.json()["verification"]["verification_report_id"]
            .as_str()
            .unwrap()
            .to_string();
        let report_detail = app
            .get(format!("/w/pr-c-e2e/migration/verification-reports/{report_id}"))
            .acting_as(&owner)
            .await;
        panic!(
            "pre-commit failed: {} | detail: {}",
            pre_res.json(),
            report_detail.json()
        );
    }

    // 6. Fetch initial-commit preview via HTTP.
    let preview_res = app
        .get(format!(
            "/w/pr-c-e2e/migration/batches/{batch_id}/initial-commit-preview"
        ))
        .acting_as(&owner)
        .await;
    preview_res.assert_status(200);
    let preview = &preview_res.json()["preview"];
    assert_eq!(preview["can_commit"], true);
    assert_eq!(preview["resumable"], false);
    assert_eq!(preview["batch_status"], "ready_for_commit");
    assert_eq!(preview["reference_object_count"], 2);
    assert_eq!(preview["journal_object_count"], 2);
    assert_eq!(preview["bank_object_count"], 1);
    let report_id = preview["pre_commit_verification_report_id"]
        .as_str()
        .unwrap()
        .to_string();
    let approval_hash = preview["approval_hash"].as_str().unwrap().to_string();

    // 7. Missing explicit approval fails closed with 422.
    let no_approval_res = app
        .post(format!("/w/pr-c-e2e/migration/batches/{batch_id}/initial-commit"))
        .acting_as(&owner)
        .json(json!({
            "pre_commit_verification_report_id": report_id,
            "approval_hash": approval_hash,
            "explicit_approval": false,
        }))
        .await;
    no_approval_res.assert_status(422);

    // 8. Stale/wrong approval hash fails closed with 409.
    let bad_hash_res = app
        .post(format!("/w/pr-c-e2e/migration/batches/{batch_id}/initial-commit"))
        .acting_as(&owner)
        .json(json!({
            "pre_commit_verification_report_id": report_id,
            "approval_hash": "0000000000000000000000000000000000000000000000000000000000000000",
            "explicit_approval": true,
        }))
        .await;
    bad_hash_res.assert_status(409);

    // 9. Approved initial commit executes reference data + journal history + bank staging -> committed!
    let commit_res = app
        .post(format!("/w/pr-c-e2e/migration/batches/{batch_id}/initial-commit"))
        .acting_as(&owner)
        .json(json!({
            "pre_commit_verification_report_id": report_id,
            "approval_hash": approval_hash,
            "explicit_approval": true,
            "approval_note": "Approved for production initial commit",
        }))
        .await;
    commit_res.assert_status(201);
    assert_eq!(commit_res.json()["commit"]["batch_status"], "committed");
    assert_eq!(commit_res.json()["commit"]["idempotent_replay"], false);
    assert_eq!(commit_res.json()["commit"]["reference_data"]["created_count"], 3); // 2 accounts + 1 financial account
    assert_eq!(commit_res.json()["commit"]["journal_history"]["journal_count"], 1);
    assert_eq!(commit_res.json()["commit"]["bank_staging"]["item_count"], 1);

    // 10. Exact idempotent replay returns 200 without creating duplicate rows.
    let replay_res = app
        .post(format!("/w/pr-c-e2e/migration/batches/{batch_id}/initial-commit"))
        .acting_as(&owner)
        .json(json!({
            "pre_commit_verification_report_id": report_id,
            "approval_hash": approval_hash,
            "explicit_approval": true,
        }))
        .await;
    replay_res.assert_status(200);
    assert_eq!(replay_res.json()["commit"]["idempotent_replay"], true);

    let journal_count: i64 = db::query!("SELECT COUNT(*) FROM journal_headers WHERE workspace_id = {ws_id}")
        .scalar()
        .await?
        .unwrap_or(0);
    assert_eq!(journal_count, 1, "idempotent replay must not duplicate journals");

    // 11. Post-commit verification succeeds via HTTP -> verified!
    let post_res = app
        .post(format!(
            "/w/pr-c-e2e/migration/batches/{batch_id}/post-commit-verification"
        ))
        .acting_as(&owner)
        .json(json!({}))
        .await;
    post_res.assert_status(201);
    assert_eq!(post_res.json()["verification"]["overall_result"], "passed");

    let final_status: String =
        db::query!("SELECT status FROM migration_batches WHERE workspace_id = {ws_id} AND id = {batch_id}")
            .scalar()
            .await?
            .unwrap();
    assert_eq!(final_status, "verified");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr_c_resumes_partial_committing_batch_and_blocks_viewer(app: Application) -> laravel::Result<()> {
    let owner = create_user("pr-c-resume-owner@example.com").await;
    let viewer = create_user("pr-c-resume-viewer@example.com").await;

    let ws_res = app
        .post("/workspaces")
        .acting_as(&owner)
        .json(json!({
            "name": "PR C Resume",
            "slug": "pr-c-resume",
            "country": "PH",
            "currency": "PHP",
            "blank_for_migration": true,
        }))
        .await;
    ws_res.assert_status(201);
    let ws_id: Uuid = db::query!("SELECT id FROM workspaces WHERE slug = 'pr-c-resume'")
        .scalar()
        .await?
        .unwrap();

    let viewer_id = viewer.id as i64;
    let member_id = laravel::str::uuid();
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         VALUES ({member_id}, {ws_id}, {viewer_id}, 'viewer')"
    )
    .insert()
    .await?;

    let zip_bytes = build_qbo_zip(&[
        (
            "ChartOfAccounts.csv",
            b"Account Number,Account Name,Account Type,Detail Type,Currency\n1010,Operating Bank,asset,bank,PHP\n4000,Sales Revenue,revenue,Sales of Product Income,PHP\n",
        ),
        (
            "Journal.csv",
            b"Date,Transaction Type,Num,Account,Debit,Credit,Memo,Currency\n2026-11-05,Journal Entry,JE-1,Operating Bank,500.00,,Initial sale,PHP\n2026-11-05,Journal Entry,JE-1,Sales Revenue,,500.00,Initial sale,PHP\n",
        ),
        (
            "Operating Bank.csv",
            b"Date,Description,Amount,Account Name,Currency\n2026-11-06,Customer Deposit,250.00,Operating Bank,PHP\n",
        ),
    ]);

    let zip_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &zip_bytes);
    let import_res = app
        .post("/w/pr-c-resume/migration/imports")
        .acting_as(&owner)
        .json(json!({
            "filename": "qbo-export.zip",
            "content_type": "application/zip",
            "content_base64": zip_b64,
            "idempotency_key": "pr-c-resume-upload-1",
            "migration_mode": "full_history",
            "cutoff_date": "2026-11-30",
        }))
        .await;
    import_res.assert_status(201);
    let batch_id = Uuid::parse_str(import_res.json()["import"]["batch_id"].as_str().unwrap()).unwrap();

    app.post(format!("/w/pr-c-resume/migration/batches/{batch_id}/mapping-proposals"))
        .acting_as(&owner)
        .json(json!({}))
        .await
        .assert_status(201);

    let mappings = app
        .get(format!("/w/pr-c-resume/migration/batches/{batch_id}/mappings"))
        .acting_as(&owner)
        .await
        .json()["mappings"]
        .as_array()
        .unwrap()
        .clone();
    for (idx, mapping) in mappings.iter().enumerate() {
        let mapping_id = mapping["mapping_id"].as_str().unwrap();
        let version = mapping["mapping_version"].as_i64().unwrap();
        let dep_sha = mapping["dependency_input_sha256"].as_str().unwrap();
        app.post(format!("/w/pr-c-resume/migration/mappings/{mapping_id}/signoff"))
            .acting_as(&owner)
            .json(json!({
                "expected_mapping_version": version,
                "expected_dependency_input_sha256": dep_sha,
                "decision_type": "create_new",
                "idempotency_key": format!("pr-c-resume-signoff-{idx}"),
            }))
            .await
            .assert_status(201);
    }

    let pre_res = app
        .post(format!(
            "/w/pr-c-resume/migration/batches/{batch_id}/pre-commit-validation"
        ))
        .acting_as(&owner)
        .json(json!({}))
        .await;
    pre_res.assert_status(201);
    assert_eq!(pre_res.json()["verification"]["overall_result"], "passed");

    let preview_res = app
        .get(format!(
            "/w/pr-c-resume/migration/batches/{batch_id}/initial-commit-preview"
        ))
        .acting_as(&owner)
        .await;
    preview_res.assert_status(200);
    let report_id = preview_res.json()["preview"]["pre_commit_verification_report_id"]
        .as_str()
        .unwrap()
        .to_string();
    let approval_hash = preview_res.json()["preview"]["approval_hash"]
        .as_str()
        .unwrap()
        .to_string();

    // Viewer cannot commit.
    let viewer_res = app
        .post(format!("/w/pr-c-resume/migration/batches/{batch_id}/initial-commit"))
        .acting_as(&viewer)
        .json(json!({
            "pre_commit_verification_report_id": report_id,
            "approval_hash": approval_hash,
            "explicit_approval": true,
        }))
        .await;
    viewer_res.assert_status(403);

    // Simulate an interrupted commit where step 1 (reference data) already committed and batch is in `committing`.
    let owner_id = owner.id as i64;
    let report_uuid = Uuid::parse_str(&report_id).unwrap();
    with_workspace_context(ws_id, Some(owner_id), WorkspaceRole::Owner, async move |_ctx| {
        let next_ver: i32 =
            db::query!("SELECT version + 1 FROM migration_batches WHERE workspace_id = {ws_id} AND id = {batch_id}")
                .scalar()
                .await?
                .unwrap();
        let event_id = laravel::str::uuid();
        let corr_id = laravel::str::uuid();
        let empty_meta = json!({});
        db::query!(
            "INSERT INTO migration_batch_events (
                 id, workspace_id, batch_id, event_type, previous_status, next_status,
                 verification_report_id, reason, metadata, batch_version, actor_type,
                 actor_user_id, correlation_id
             ) VALUES (
                 {event_id}, {ws_id}, {batch_id}, 'status_transition',
                 'ready_for_commit', 'committing', {report_uuid},
                 'simulated partial commit start', {empty_meta}, {next_ver}, 'user',
                 {owner_id}, {corr_id}
             )"
        )
        .insert()
        .await?;
        db::query!(
            "UPDATE migration_batches SET status = 'committing', version = version + 1
             WHERE workspace_id = {ws_id} AND id = {batch_id}"
        )
        .statement()
        .await?;
        ReferenceDataApplicationService::apply(ws_id, batch_id, owner_id).await?;
        Ok(())
    })
    .await?;

    // Preview must now show resumable=true with apply_reference_data already completed.
    let mid_preview = app
        .get(format!(
            "/w/pr-c-resume/migration/batches/{batch_id}/initial-commit-preview"
        ))
        .acting_as(&owner)
        .await;
    mid_preview.assert_status(200);
    assert_eq!(mid_preview.json()["preview"]["resumable"], true);
    assert_eq!(mid_preview.json()["preview"]["can_commit"], true);
    assert_eq!(
        mid_preview.json()["preview"]["completed_operations"],
        json!(["apply_reference_data"])
    );

    // Resuming initial commit via HTTP replays reference data and finishes journal + bank staging.
    let resume_res = app
        .post(format!("/w/pr-c-resume/migration/batches/{batch_id}/initial-commit"))
        .acting_as(&owner)
        .json(json!({
            "pre_commit_verification_report_id": report_id,
            "approval_hash": approval_hash,
            "explicit_approval": true,
            "approval_note": "Resumed after transient failure",
        }))
        .await;
    resume_res.assert_status(201);
    assert_eq!(resume_res.json()["commit"]["resumed"], true);
    assert_eq!(resume_res.json()["commit"]["idempotent_replay"], false);
    assert_eq!(resume_res.json()["commit"]["reference_data"]["idempotent_replay"], true);
    assert_eq!(
        resume_res.json()["commit"]["journal_history"]["idempotent_replay"],
        false
    );
    assert_eq!(resume_res.json()["commit"]["bank_staging"]["idempotent_replay"], false);
    assert_eq!(resume_res.json()["commit"]["batch_status"], "committed");

    let committed_note: Option<String> = db::query!(
        "SELECT metadata->>'approval_note'
         FROM migration_batch_events
         WHERE workspace_id = {ws_id}
           AND batch_id = {batch_id}
           AND previous_status = 'committing'
           AND next_status = 'committed'
         ORDER BY batch_version DESC
         LIMIT 1"
    )
    .scalar()
    .await?
    .flatten();
    assert_eq!(
        committed_note.as_deref(),
        Some("Resumed after transient failure"),
        "approval note submitted on resume must be preserved in audit metadata"
    );

    let account_count: i64 = db::query!("SELECT COUNT(*) FROM accounts WHERE workspace_id = {ws_id}")
        .scalar()
        .await?
        .unwrap_or(0);
    assert_eq!(account_count, 2, "resumed commit must not duplicate reference accounts");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr_c_unmatched_bank_account_rolls_back_atomically_without_stranding(app: Application) -> laravel::Result<()> {
    let owner = create_user("pr-c-atomic-owner@example.com").await;

    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({
            "name": "PR C Atomic",
            "slug": "pr-c-atomic",
            "country": "PH",
            "currency": "PHP",
            "blank_for_migration": true,
        }))
        .await
        .assert_status(201);
    let ws_id: Uuid = db::query!("SELECT id FROM workspaces WHERE slug = 'pr-c-atomic'")
        .scalar()
        .await?
        .unwrap();

    // Bank CSV references "Missing Bank Account" which is NOT in ChartOfAccounts.csv.
    let zip_bytes = build_qbo_zip(&[
        (
            "ChartOfAccounts.csv",
            b"Account Number,Account Name,Account Type,Detail Type,Currency\n1010,Operating Bank,asset,bank,PHP\n4000,Sales Revenue,revenue,Sales of Product Income,PHP\n",
        ),
        (
            "Journal.csv",
            b"Date,Transaction Type,Num,Account,Debit,Credit,Memo,Currency\n2026-11-05,Journal Entry,JE-1,Operating Bank,500.00,,Initial sale,PHP\n2026-11-05,Journal Entry,JE-1,Sales Revenue,,500.00,Initial sale,PHP\n",
        ),
        (
            "BankTransactions.csv",
            b"Date,Description,Amount,Account Name,Currency\n2026-11-06,Orphan Deposit,250.00,Missing Bank Account,PHP\n",
        ),
    ]);
    let zip_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &zip_bytes);

    let import_res = app
        .post("/w/pr-c-atomic/migration/imports")
        .acting_as(&owner)
        .json(json!({
            "filename": "qbo-unmatched-bank.zip",
            "content_type": "application/zip",
            "content_base64": zip_b64,
            "idempotency_key": "pr-c-atomic-import-1",
            "migration_mode": "full_history",
            "cutoff_date": "2026-11-30",
        }))
        .await;
    import_res.assert_status(201);
    let batch_id: Uuid = import_res.json()["import"]["batch_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    app.post(format!("/w/pr-c-atomic/migration/batches/{batch_id}/mapping-proposals"))
        .acting_as(&owner)
        .json(json!({}))
        .await
        .assert_status(201);

    let mappings = app
        .get(format!("/w/pr-c-atomic/migration/batches/{batch_id}/mappings"))
        .acting_as(&owner)
        .await
        .json()["mappings"]
        .as_array()
        .unwrap()
        .clone();
    for (idx, mapping) in mappings.iter().enumerate() {
        let mapping_id = mapping["mapping_id"].as_str().unwrap();
        let version = mapping["mapping_version"].as_i64().unwrap();
        let dep_sha = mapping["dependency_input_sha256"].as_str().unwrap();
        app.post(format!("/w/pr-c-atomic/migration/mappings/{mapping_id}/signoff"))
            .acting_as(&owner)
            .json(json!({
                "expected_mapping_version": version,
                "expected_dependency_input_sha256": dep_sha,
                "decision_type": "create_new",
                "idempotency_key": format!("pr-c-atomic-signoff-{idx}"),
            }))
            .await
            .assert_status(201);
    }

    let pre_res = app
        .post(format!(
            "/w/pr-c-atomic/migration/batches/{batch_id}/pre-commit-validation"
        ))
        .acting_as(&owner)
        .json(json!({}))
        .await;
    pre_res.assert_status(201);
    assert_eq!(pre_res.json()["verification"]["overall_result"], "passed");

    let preview = app
        .get(format!(
            "/w/pr-c-atomic/migration/batches/{batch_id}/initial-commit-preview"
        ))
        .acting_as(&owner)
        .await
        .json()["preview"]
        .clone();
    let report_id = preview["pre_commit_verification_report_id"]
        .as_str()
        .unwrap()
        .to_string();
    let approval_hash = preview["approval_hash"].as_str().unwrap().to_string();

    // Commit fails at bank staging because "Missing Bank Account" cannot resolve;
    // the entire transaction must roll back cleanly (0 accounts, 0 journals, status stays ready_for_commit).
    let commit_res = app
        .post(format!("/w/pr-c-atomic/migration/batches/{batch_id}/initial-commit"))
        .acting_as(&owner)
        .json(json!({
            "pre_commit_verification_report_id": report_id,
            "approval_hash": approval_hash,
            "explicit_approval": true,
        }))
        .await;
    commit_res.assert_status(422);

    let status: String =
        db::query!("SELECT status FROM migration_batches WHERE workspace_id = {ws_id} AND id = {batch_id}")
            .scalar()
            .await?
            .unwrap();
    assert_eq!(
        status, "ready_for_commit",
        "failed bank staging must not strand batch in committing"
    );

    let account_count: i64 = db::query!("SELECT COUNT(*) FROM accounts WHERE workspace_id = {ws_id}")
        .scalar()
        .await?
        .unwrap_or(0);
    let journal_count: i64 = db::query!("SELECT COUNT(*) FROM journal_headers WHERE workspace_id = {ws_id}")
        .scalar()
        .await?
        .unwrap_or(0);
    assert_eq!(account_count, 0, "rolled-back commit must leave zero accounts");
    assert_eq!(journal_count, 0, "rolled-back commit must leave zero journals");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr_d_reconciliation_summary_report_only_match_and_mismatch_without_fabricated_matches(
    app: Application,
) -> laravel::Result<()> {
    let owner = create_user("pr-d-recon-owner@example.com").await;

    // 1. Matching ReconciliationSummary.csv passes post-commit verification with matched controls
    // and writes zero rows to reconciliations / reconciliation_matches.
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({
            "name": "PR D Recon Match",
            "slug": "pr-d-recon-match",
            "country": "PH",
            "currency": "PHP",
            "blank_for_migration": true,
        }))
        .await
        .assert_status(201);
    let match_ws_id: Uuid = db::query!("SELECT id FROM workspaces WHERE slug = 'pr-d-recon-match'")
        .scalar()
        .await?
        .unwrap();

    let match_zip = build_qbo_zip(&[
        (
            "ChartOfAccounts.csv",
            b"Account Number,Account Name,Account Type,Detail Type,Currency\n1010,Operating Bank,asset,bank,PHP\n4000,Sales Revenue,revenue,Sales of Product Income,PHP\n",
        ),
        (
            "Journal.csv",
            b"Date,Transaction Type,Num,Account,Debit,Credit,Memo,Currency\n2026-11-05,Journal Entry,JE-1,Operating Bank,500.00,,Initial sale,PHP\n2026-11-05,Journal Entry,JE-1,Sales Revenue,,500.00,Initial sale,PHP\n",
        ),
        (
            "BankTransactions.csv",
            b"Date,Description,Amount,Account Name,Currency\n2026-11-06,Customer Deposit,500.00,Operating Bank,PHP\n",
        ),
        (
            "ReconciliationSummary.csv",
            b"Account Number,Account Name,Statement Ending Date,Ending Balance,Cleared Count,Currency\n1010,Operating Bank,2026-11-30,500.00,1,PHP\n",
        ),
    ]);
    let match_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &match_zip);
    let import_res = app
        .post("/w/pr-d-recon-match/migration/imports")
        .acting_as(&owner)
        .json(json!({
            "filename": "qbo-recon-match.zip",
            "content_type": "application/zip",
            "content_base64": match_b64,
            "idempotency_key": "pr-d-recon-match-import",
            "migration_mode": "full_history",
            "cutoff_date": "2026-11-30",
        }))
        .await;
    import_res.assert_status(201);
    let match_batch_id: Uuid = import_res.json()["import"]["batch_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    app.post(format!(
        "/w/pr-d-recon-match/migration/batches/{match_batch_id}/mapping-proposals"
    ))
    .acting_as(&owner)
    .json(json!({}))
    .await
    .assert_status(201);

    let mappings = app
        .get(format!(
            "/w/pr-d-recon-match/migration/batches/{match_batch_id}/mappings"
        ))
        .acting_as(&owner)
        .await
        .json()["mappings"]
        .as_array()
        .unwrap()
        .clone();
    for (idx, mapping) in mappings.iter().enumerate() {
        app.post(format!(
            "/w/pr-d-recon-match/migration/mappings/{}/signoff",
            mapping["mapping_id"].as_str().unwrap()
        ))
        .acting_as(&owner)
        .json(json!({
            "expected_mapping_version": mapping["mapping_version"].as_i64().unwrap(),
            "expected_dependency_input_sha256": mapping["dependency_input_sha256"].as_str().unwrap(),
            "decision_type": "create_new",
            "idempotency_key": format!("pr-d-recon-match-signoff-{idx}"),
        }))
        .await
        .assert_status(201);
    }

    let pre = app
        .post(format!(
            "/w/pr-d-recon-match/migration/batches/{match_batch_id}/pre-commit-validation"
        ))
        .acting_as(&owner)
        .json(json!({}))
        .await;
    pre.assert_status(201);
    assert_eq!(pre.json()["verification"]["overall_result"], "passed");

    let preview = app
        .get(format!(
            "/w/pr-d-recon-match/migration/batches/{match_batch_id}/initial-commit-preview"
        ))
        .acting_as(&owner)
        .await
        .json()["preview"]
        .clone();
    app.post(format!(
        "/w/pr-d-recon-match/migration/batches/{match_batch_id}/initial-commit"
    ))
    .acting_as(&owner)
    .json(json!({
        "pre_commit_verification_report_id": preview["pre_commit_verification_report_id"].as_str().unwrap(),
        "approval_hash": preview["approval_hash"].as_str().unwrap(),
        "explicit_approval": true,
    }))
    .await
    .assert_status(201);

    let post = app
        .post(format!(
            "/w/pr-d-recon-match/migration/batches/{match_batch_id}/post-commit-verification"
        ))
        .acting_as(&owner)
        .json(json!({}))
        .await;
    post.assert_status(201);
    assert_eq!(post.json()["verification"]["overall_result"], "passed");
    assert_eq!(post.json()["verification"]["batch_status"], "verified");

    let matched_controls: i64 = db::query!(
        "SELECT COUNT(*)
         FROM migration_control_totals controls
         JOIN migration_verification_reports reports
           ON reports.workspace_id = controls.workspace_id
          AND reports.id = controls.verification_report_id
         WHERE controls.workspace_id = {match_ws_id}
           AND reports.batch_id = {match_batch_id}
           AND reports.verification_type = 'post_commit_verification'
           AND controls.report_kind = 'reconciliation_summary'
           AND controls.result = 'matched'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(
        matched_controls, 2,
        "expected matched report-only ending_balance and count controls"
    );

    let fabricated_reconciliations: i64 =
        db::query!("SELECT COUNT(*) FROM reconciliations WHERE workspace_id = {match_ws_id}")
            .scalar()
            .await?
            .unwrap_or(0);
    assert_eq!(
        fabricated_reconciliations, 0,
        "report-only reconciliation comparison must never fabricate Books reconciliation records"
    );

    // 2. Mismatched ReconciliationSummary.csv fails post-commit verification with critical exceptions.
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({
            "name": "PR D Recon Mismatch",
            "slug": "pr-d-recon-mismatch",
            "country": "PH",
            "currency": "PHP",
            "blank_for_migration": true,
        }))
        .await
        .assert_status(201);
    let mismatch_ws_id: Uuid = db::query!("SELECT id FROM workspaces WHERE slug = 'pr-d-recon-mismatch'")
        .scalar()
        .await?
        .unwrap();

    let mismatch_zip = build_qbo_zip(&[
        (
            "ChartOfAccounts.csv",
            b"Account Number,Account Name,Account Type,Detail Type,Currency\n1010,Operating Bank,asset,bank,PHP\n4000,Sales Revenue,revenue,Sales of Product Income,PHP\n",
        ),
        (
            "Journal.csv",
            b"Date,Transaction Type,Num,Account,Debit,Credit,Memo,Currency\n2026-11-05,Journal Entry,JE-1,Operating Bank,500.00,,Initial sale,PHP\n2026-11-05,Journal Entry,JE-1,Sales Revenue,,500.00,Initial sale,PHP\n",
        ),
        (
            "BankTransactions.csv",
            b"Date,Description,Amount,Account Name,Currency\n2026-11-06,Customer Deposit,500.00,Operating Bank,PHP\n",
        ),
        (
            "ReconciliationSummary.csv",
            b"Account Number,Account Name,Statement Ending Date,Ending Balance,Cleared Count,Currency\n1010,Operating Bank,2026-11-30,999.00,5,PHP\n",
        ),
    ]);
    let mismatch_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &mismatch_zip);
    let import_res2 = app
        .post("/w/pr-d-recon-mismatch/migration/imports")
        .acting_as(&owner)
        .json(json!({
            "filename": "qbo-recon-mismatch.zip",
            "content_type": "application/zip",
            "content_base64": mismatch_b64,
            "idempotency_key": "pr-d-recon-mismatch-import",
            "migration_mode": "full_history",
            "cutoff_date": "2026-11-30",
        }))
        .await;
    import_res2.assert_status(201);
    let mismatch_batch_id: Uuid = import_res2.json()["import"]["batch_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    app.post(format!(
        "/w/pr-d-recon-mismatch/migration/batches/{mismatch_batch_id}/mapping-proposals"
    ))
    .acting_as(&owner)
    .json(json!({}))
    .await
    .assert_status(201);

    let mappings2 = app
        .get(format!(
            "/w/pr-d-recon-mismatch/migration/batches/{mismatch_batch_id}/mappings"
        ))
        .acting_as(&owner)
        .await
        .json()["mappings"]
        .as_array()
        .unwrap()
        .clone();
    for (idx, mapping) in mappings2.iter().enumerate() {
        app.post(format!(
            "/w/pr-d-recon-mismatch/migration/mappings/{}/signoff",
            mapping["mapping_id"].as_str().unwrap()
        ))
        .acting_as(&owner)
        .json(json!({
            "expected_mapping_version": mapping["mapping_version"].as_i64().unwrap(),
            "expected_dependency_input_sha256": mapping["dependency_input_sha256"].as_str().unwrap(),
            "decision_type": "create_new",
            "idempotency_key": format!("pr-d-recon-mismatch-signoff-{idx}"),
        }))
        .await
        .assert_status(201);
    }

    app.post(format!(
        "/w/pr-d-recon-mismatch/migration/batches/{mismatch_batch_id}/pre-commit-validation"
    ))
    .acting_as(&owner)
    .json(json!({}))
    .await
    .assert_status(201);

    let preview2 = app
        .get(format!(
            "/w/pr-d-recon-mismatch/migration/batches/{mismatch_batch_id}/initial-commit-preview"
        ))
        .acting_as(&owner)
        .await
        .json()["preview"]
        .clone();
    app.post(format!(
        "/w/pr-d-recon-mismatch/migration/batches/{mismatch_batch_id}/initial-commit"
    ))
    .acting_as(&owner)
    .json(json!({
        "pre_commit_verification_report_id": preview2["pre_commit_verification_report_id"].as_str().unwrap(),
        "approval_hash": preview2["approval_hash"].as_str().unwrap(),
        "explicit_approval": true,
    }))
    .await
    .assert_status(201);

    let post2 = app
        .post(format!(
            "/w/pr-d-recon-mismatch/migration/batches/{mismatch_batch_id}/post-commit-verification"
        ))
        .acting_as(&owner)
        .json(json!({}))
        .await;
    post2.assert_status(201);
    assert_eq!(post2.json()["verification"]["overall_result"], "documented_difference");
    assert_ne!(post2.json()["verification"]["batch_status"], "verified");

    let mismatched_controls: i64 = db::query!(
        "SELECT COUNT(*)
         FROM migration_control_totals controls
         JOIN migration_verification_reports reports
           ON reports.workspace_id = controls.workspace_id
          AND reports.id = controls.verification_report_id
         WHERE controls.workspace_id = {mismatch_ws_id}
           AND reports.batch_id = {mismatch_batch_id}
           AND reports.verification_type = 'post_commit_verification'
           AND controls.report_kind = 'reconciliation_summary'
           AND controls.result = 'documented_difference'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(
        mismatched_controls, 2,
        "expected mismatched ending_balance and count controls for conflicting reconciliation summary"
    );
    Ok(())
}

struct ReadyMigration {
    workspace_id: Uuid,
    batch_id: Uuid,
    approval: serde_json::Value,
}

/// Imports the files, accepts every proposed mapping and passes the validation before the commit.
async fn ready_for_initial_commit(
    app: &Application,
    owner: &User,
    slug: &str,
    migration_mode: &str,
    files: &[(&str, &[u8])],
) -> laravel::Result<ReadyMigration> {
    app.post("/workspaces")
        .acting_as(owner)
        .json(json!({
            "name": slug,
            "slug": slug,
            "country": "PH",
            "currency": "PHP",
            "blank_for_migration": true,
        }))
        .await
        .assert_status(201);
    let workspace_id: Uuid = db::query!("SELECT id FROM workspaces WHERE slug = {slug}")
        .scalar()
        .await?
        .expect("workspace");
    let import = app
        .post(format!("/w/{slug}/migration/imports"))
        .acting_as(owner)
        .json(json!({
            "filename": "qbo.zip",
            "content_type": "application/zip",
            "content_base64": base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                build_qbo_zip(files),
            ),
            "idempotency_key": format!("{slug}-import"),
            "migration_mode": migration_mode,
            "cutoff_date": "2026-11-30",
        }))
        .await;
    import.assert_status(201);
    let batch_id: Uuid = import.json()["import"]["batch_id"].as_str().unwrap().parse().unwrap();
    let batch = format!("/w/{slug}/migration/batches/{batch_id}");
    app.post(format!("{batch}/mapping-proposals"))
        .acting_as(owner)
        .json(json!({}))
        .await
        .assert_status(201);
    let mappings = app.get(format!("{batch}/mappings")).acting_as(owner).await.json()["mappings"].clone();
    for mapping in mappings.as_array().unwrap() {
        let mapping_id = mapping["mapping_id"].as_str().unwrap();
        let review_evidence = (mapping["subject_type"] == "opening_balance_policy").then(|| {
            json!({
                "opening_balance_date_basis": "adjudicated migration cutoff",
                "opening_balance_equity_treatment": "source export supplies the complete balancing equity side",
                "period_lock_policy": "never bypass existing Books period locks",
            })
        });
        app.post(format!("/w/{slug}/migration/mappings/{mapping_id}/signoff"))
            .acting_as(owner)
            .json(json!({
                "expected_mapping_version": mapping["mapping_version"],
                "expected_dependency_input_sha256": mapping["dependency_input_sha256"],
                "decision_type": "create_new",
                "idempotency_key": format!("signoff-{mapping_id}"),
                "decision_evidence_json": review_evidence,
            }))
            .await
            .assert_status(201);
    }
    let validation = app
        .post(format!("{batch}/pre-commit-validation"))
        .acting_as(owner)
        .json(json!({}))
        .await;
    assert_eq!(validation.json()["verification"]["overall_result"], "passed");
    let preview = app
        .get(format!("{batch}/initial-commit-preview"))
        .acting_as(owner)
        .await
        .json()["preview"]
        .clone();
    Ok(ReadyMigration {
        workspace_id,
        batch_id,
        approval: json!({
            "pre_commit_verification_report_id": preview["pre_commit_verification_report_id"],
            "approval_hash": preview["approval_hash"],
            "explicit_approval": true,
        }),
    })
}

const CHART_FILE: (&str, &[u8]) = (
    "ChartOfAccounts.csv",
    b"Account Number,Account Name,Account Type,Detail Type,Currency\n1010,Operating Bank,asset,bank,PHP\n4000,Sales Revenue,revenue,Sales of Product Income,PHP\n",
);

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_database_failure_during_the_initial_commit_is_a_server_error(app: Application) -> laravel::Result<()> {
    let owner = create_user("commit-failure@example.com").await;
    for (slug, table) in [("journal-failure", "journal_headers"), ("account-failure", "accounts")] {
        let migration = ready_for_initial_commit(
            &app,
            &owner,
            slug,
            "full_history",
            &[
                CHART_FILE,
                (
                    "Journal.csv",
                    b"Date,Transaction Type,Num,Account,Debit,Credit\n2026-11-05,Journal Entry,JE-1,Operating Bank,500,\n2026-11-05,Journal Entry,JE-1,Sales Revenue,,500\n",
                ),
            ],
        )
        .await?;
        db::query!(
            "CREATE OR REPLACE FUNCTION refuse_insert() RETURNS trigger LANGUAGE plpgsql
             AS $$ BEGIN RAISE foreign_key_violation; END $$"
        )
        .statement()
        .await?;
        if table == "accounts" {
            db::query!(
                "CREATE TRIGGER refuse_insert BEFORE INSERT ON accounts FOR EACH ROW EXECUTE FUNCTION refuse_insert()"
            )
            .statement()
            .await?;
        } else {
            db::query!(
                "CREATE TRIGGER refuse_insert BEFORE INSERT ON journal_headers
                 FOR EACH ROW EXECUTE FUNCTION refuse_insert()"
            )
            .statement()
            .await?;
        }

        let batch_id = migration.batch_id;
        let response = app
            .post(format!("/w/{slug}/migration/batches/{batch_id}/initial-commit"))
            .acting_as(&owner)
            .json(migration.approval)
            .await;

        response.assert_status(500);
        let status: Option<String> = db::query!(
            "SELECT status FROM migration_batches WHERE workspace_id = {migration.workspace_id} AND id = {batch_id}"
        )
        .scalar()
        .await?;
        assert_eq!(status.as_deref(), Some("ready_for_commit"));
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn bank_rows_up_to_the_cutoff_stay_in_the_opening_balance(app: Application) -> laravel::Result<()> {
    let owner = create_user("opening-bank@example.com").await;
    let slug = "opening-bank";
    let migration = ready_for_initial_commit(
        &app,
        &owner,
        slug,
        "opening_balance_only",
        &[
            CHART_FILE,
            (
                "Opening Balance.csv",
                b"account,debit,credit\nOperating Bank,100000,\nSales Revenue,,100000\n",
            ),
            (
                "BankTransactions.csv",
                b"Date,Description,Amount,Account Name,Currency\n2026-11-20,Deposit before,5000,Operating Bank,PHP\n2026-11-30,Deposit on the cutoff,700,Operating Bank,PHP\n2026-12-05,Deposit after,300,Operating Bank,PHP\n",
            ),
            (
                "ReconciliationSummary.csv",
                b"Account Number,Account Name,Statement Ending Date,Ending Balance,Cleared Count,Currency\n1010,Operating Bank,2026-11-30,100000,2,PHP\n",
            ),
        ],
    )
    .await?;
    let ReadyMigration {
        workspace_id, batch_id, ..
    } = migration;
    let batch = format!("/w/{slug}/migration/batches/{batch_id}");

    for status in [201, 200] {
        let commit = app
            .post(format!("{batch}/initial-commit"))
            .acting_as(&owner)
            .json(migration.approval.clone())
            .await;
        commit.assert_status(status);
    }

    let staged: Vec<String> = db::query!("SELECT description FROM ingestion_items WHERE workspace_id = {workspace_id}")
        .select_as()
        .await?;
    assert_eq!(staged, ["Deposit after"]);
    let verification = app
        .post(format!("{batch}/post-commit-verification"))
        .acting_as(&owner)
        .json(json!({}))
        .await;
    assert_eq!(
        verification.json()["verification"]["overall_result"],
        "passed",
        "{}",
        verification.text()
    );
    let archived: Option<i64> = db::query!(
        "SELECT (controls.tolerance_policy_json -> 'comparison' -> 'detail' ->> 'source_count')::bigint
         FROM migration_control_totals controls
         JOIN migration_verification_reports reports
           ON reports.workspace_id = controls.workspace_id AND reports.id = controls.verification_report_id
         WHERE controls.workspace_id = {workspace_id}
           AND reports.verification_type = 'post_commit_verification'
           AND controls.tolerance_policy_json -> 'comparison' -> 'detail' ->> 'reason' = 'lossy_journal_only'"
    )
    .scalar()
    .await?;
    assert_eq!(archived, Some(2));
    Ok(())
}
