use std::io::{Cursor, Write};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};

use app::migration::bank_staging::BankTransactionStagingService;
use app::migration::journal_history::MigrationJournalHistoryService;
use app::migration::mapping_review::{MappingSignoffInput, MigrationMappingReviewService};
use app::migration::parallel_run::{
    DeltaRefreshImportInput, MigrationParallelRunService, ParallelComparisonInput, ShadowParallelActivationInput,
};
use app::migration::reference_data::ReferenceDataApplicationService;
use app::migration::snapshot_import::{MigrationSnapshotImportInput, MigrationSnapshotImportService};
use app::migration::verification::MigrationVerificationService;
use app::models::{User, WorkspaceRole};
use app::tenancy::with_workspace_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

async fn create_user(email: &str) -> User {
    let password = Password::from("MigrationParallel!2026");
    create!(User {
        name: "Migration Parallel Tester",
        email,
        password: &password,
    })
    .await
    .expect("create user")
}

async fn workspace(app: &Application, slug: &str) -> (Uuid, User) {
    let user = create_user(&format!("{slug}@example.com")).await;
    let response = app
        .post("/workspaces")
        .acting_as(&user)
        .json(json!({
            "name": slug,
            "slug": slug,
            "functional_currency": "PHP",
            "timezone": "Asia/Manila",
            "coa_preset": "philippines_smb",
        }))
        .await;
    response.assert_status(201);
    let workspace_id = response.json()["workspace"]["id"].as_str().unwrap().parse().unwrap();
    (workspace_id, user)
}

fn zip_files(files: Vec<(&str, Vec<u8>)>) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in files {
            writer.start_file(name, options).expect("start zip file");
            writer.write_all(&bytes).expect("write zip file");
        }
        writer.finish().expect("finish zip");
    }
    cursor.into_inner()
}

fn accounts_csv() -> &'static str {
    concat!(
        "QuickBooks Accounts Export\n",
        "name,account_number,account_type,subtype,currency,institution_name,account_mask\n",
        "Cash on Hand,10100,asset,cash,php,Bank of the Philippine Islands,8821\n",
        "Sales Revenue - Vatable,40100,revenue,sales,php,,\n"
    )
}

fn journal_csv() -> &'static str {
    concat!(
        "date,transaction_type,transaction_id,memo,account,debit,credit,vendor,tax_code,class,location,status,reversal_of\n",
        "2026-11-01,Journal,T-1,Opening,Cash on Hand,100.12345678,,,,,,posted,\n",
        "2026-11-01,Journal,T-1,Opening,Sales Revenue - Vatable,,100.12345678,,,,,posted,\n"
    )
}

fn bank_csv(amount: &str, description: &str) -> String {
    format!(
        "transaction_id,date,description,amount,reference,payee,account,currency\nBTXN-000001,2026-11-01,{description},{amount},QBREF-20261101-A,Customer Co,Cash on Hand,php\n"
    )
}

fn full_fixture_zip() -> Vec<u8> {
    full_fixture_zip_with_bank(bank_csv("100.12345678", "Customer deposit"))
}

fn full_fixture_zip_with_bank(bank_contents: String) -> Vec<u8> {
    zip_files(vec![
        ("Accounts.csv", accounts_csv().as_bytes().to_vec()),
        ("Journal.csv", journal_csv().as_bytes().to_vec()),
        ("Bank.csv", bank_contents.into_bytes()),
    ])
}

fn two_inflow_bank_csv() -> String {
    concat!(
        "transaction_id,date,description,amount,reference,payee,account,currency\n",
        "BTXN-000001,2026-11-01,Customer deposit A,100.00000000,QBREF-20261101-A,Customer Co,Cash on Hand,php\n",
        "BTXN-000002,2026-11-01,Customer deposit B,25.00000000,QBREF-20261101-B,Customer Co,Cash on Hand,php\n"
    )
    .to_string()
}

fn two_row_bank_csv(reverse: bool) -> String {
    let first = "BTXN-000001,2026-11-01,Customer deposit,100.12345678,QBREF-20261101-A,Customer Co,Cash on Hand,php\n";
    let second = "BTXN-000002,2026-11-01,Vendor payment,-25.00000000,QBREF-20261101-B,Vendor Co,Cash on Hand,php\n";
    format!(
        "transaction_id,date,description,amount,reference,payee,account,currency\n{}",
        if reverse {
            format!("{second}{first}")
        } else {
            format!("{first}{second}")
        }
    )
}

fn parallel_fixture_zip(amount: &str, description: &str) -> Vec<u8> {
    parallel_fixture_zip_with_bank(bank_csv(amount, description))
}

fn parallel_fixture_zip_with_bank(bank_contents: String) -> Vec<u8> {
    zip_files(vec![
        ("Bank.csv", bank_contents.into_bytes()),
        ("Journal.csv", journal_csv().as_bytes().to_vec()),
        ("Accounts.csv", accounts_csv().as_bytes().to_vec()),
    ])
}

fn parallel_fixture_with_journal(accounts_contents: &str, journal_contents: &str, bank_contents: String) -> Vec<u8> {
    zip_files(vec![
        ("Bank.csv", bank_contents.into_bytes()),
        ("Journal.csv", journal_contents.as_bytes().to_vec()),
        ("Accounts.csv", accounts_contents.as_bytes().to_vec()),
    ])
}

async fn import_bytes(
    workspace_id: Uuid,
    user: &User,
    key: &str,
    bytes: Vec<u8>,
    filename: &str,
) -> laravel::Result<Uuid> {
    let input = MigrationSnapshotImportInput {
        workspace_id,
        actor_user_id: user.id as i64,
        filename: filename.to_string(),
        content_type: Some("application/zip".to_string()),
        bytes,
        idempotency_key: key.to_string(),
        migration_mode: "full_history".to_string(),
        cutoff_date: Date::new(2026, 11, 30).expect("date"),
        source_product_region: None,
    };
    let actor_user_id = user.id as i64;
    let result = with_workspace_context(
        workspace_id,
        Some(actor_user_id),
        WorkspaceRole::Owner,
        async move |_ctx| MigrationSnapshotImportService::import(input).await,
    )
    .await?;
    Ok(result.batch_id)
}

async fn generate(workspace_id: Uuid, batch_id: Uuid, user: &User) -> laravel::Result<()> {
    with_workspace_context(
        workspace_id,
        Some(user.id as i64),
        WorkspaceRole::Owner,
        async move |_ctx| {
            MigrationMappingReviewService::generate_proposals(workspace_id, batch_id, user.id as i64).await
        },
    )
    .await?;
    Ok(())
}

async fn mapping_details(workspace_id: Uuid, mapping_id: Uuid) -> laravel::Result<(i32, String, Option<Uuid>)> {
    let version: i32 = db::query!(
        "SELECT mapping_version FROM migration_mappings WHERE workspace_id = {workspace_id} AND id = {mapping_id}"
    )
    .scalar()
    .await?
    .expect("mapping version");
    let hash: String = db::query!(
        "SELECT dependency_input_sha256 FROM migration_mappings WHERE workspace_id = {workspace_id} AND id = {mapping_id}"
    )
    .scalar()
    .await?
    .expect("mapping hash");
    let target: Option<Uuid> = db::query!(
        "SELECT proposed_target_id FROM migration_mappings WHERE workspace_id = {workspace_id} AND id = {mapping_id}"
    )
    .scalar()
    .await?
    .flatten();
    Ok((version, hash, target))
}

async fn signoff(
    workspace_id: Uuid,
    user: &User,
    mapping_id: Uuid,
    decision_type: &str,
    decision_target_type: Option<String>,
    decision_target_id: Option<Uuid>,
) -> laravel::Result<()> {
    let (version, hash, _) = mapping_details(workspace_id, mapping_id).await?;
    let input = MappingSignoffInput {
        workspace_id,
        actor_user_id: user.id as i64,
        mapping_id,
        expected_mapping_version: version,
        expected_dependency_input_sha256: hash,
        decision_type: decision_type.to_string(),
        decision_target_type,
        decision_target_id,
        resolution_reason: Some("parallel-run test approval".to_string()),
        accountant_note: None,
        decision_evidence_json: None,
        idempotency_key: format!("parallel-signoff-{mapping_id}-{version}"),
    };
    with_workspace_context(
        workspace_id,
        Some(user.id as i64),
        WorkspaceRole::Owner,
        async move |_ctx| MigrationMappingReviewService::signoff(input).await,
    )
    .await?;
    Ok(())
}

async fn mapping_ids_for_dependency(
    workspace_id: Uuid,
    subject_type: &str,
    dependency_key: &str,
    dependency_value: &str,
) -> laravel::Result<Vec<Uuid>> {
    db::query!(
        "SELECT id FROM migration_mappings
         WHERE workspace_id = {workspace_id}
           AND subject_type = {subject_type}
           AND dependency_input_json ->> {dependency_key} = {dependency_value}
         ORDER BY root_batch_id, mapping_version, created_at, id"
    )
    .select_as()
    .await
}

async fn mapping_ids_for_subject_key(
    workspace_id: Uuid,
    subject_type: &str,
    subject_key: &str,
) -> laravel::Result<Vec<Uuid>> {
    db::query!(
        "SELECT id FROM migration_mappings
         WHERE workspace_id = {workspace_id}
           AND subject_type = {subject_type}
           AND subject_key = {subject_key}
         ORDER BY root_batch_id, mapping_version, created_at, id"
    )
    .select_as()
    .await
}

async fn approve_fixture_mappings(workspace_id: Uuid, user: &User) -> laravel::Result<()> {
    for account_number in ["10100", "40100"] {
        for mapping in mapping_ids_for_dependency(workspace_id, "account", "account_number", account_number).await? {
            let (_, _, proposed_target) = mapping_details(workspace_id, mapping).await?;
            signoff(
                workspace_id,
                user,
                mapping,
                "reuse_existing",
                Some("account".to_string()),
                proposed_target,
            )
            .await?;
        }
        for mapping in
            mapping_ids_for_dependency(workspace_id, "financial_account", "ledger_account_key", account_number).await?
        {
            signoff(workspace_id, user, mapping, "create_new", None, None).await?;
        }
    }
    for currency_mapping in mapping_ids_for_subject_key(workspace_id, "currency", "currency:PHP").await? {
        signoff(workspace_id, user, currency_mapping, "create_new", None, None).await?;
    }
    Ok(())
}

async fn transition_batch(workspace_id: Uuid, batch_id: Uuid, next_status: &str) -> laravel::Result<()> {
    let next_status = next_status.to_string();
    db::transaction(async move |tx| {
        let previous_status: String = db::query!(
            tx,
            "SELECT status FROM migration_batches WHERE workspace_id = {workspace_id} AND id = {batch_id}"
        )
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("migration batch missing"))?;
        let verification_report_id: Option<Uuid> = if next_status == "ready_for_commit" {
            db::query!(
                tx,
                "SELECT id FROM migration_verification_reports
                 WHERE workspace_id = {workspace_id} AND batch_id = {batch_id}
                   AND verification_type = 'pre_commit_validation' AND overall_result = 'passed'
                 ORDER BY created_at DESC, id DESC LIMIT 1"
            )
            .scalar()
            .await?
        } else {
            None
        };
        let event_id = str::uuid();
        let correlation_id = str::uuid();
        db::query!(
            tx,
            "INSERT INTO migration_batch_events (
                 id, workspace_id, batch_id, event_type, previous_status, next_status,
                 batch_version, verification_report_id, actor_type, correlation_id
             ) VALUES (
                 {event_id}, {workspace_id}, {batch_id}, 'status_transition', {previous_status}, {next_status},
                 (SELECT version + 1 FROM migration_batches WHERE workspace_id = {workspace_id} AND id = {batch_id}),
                 {verification_report_id}, 'system', {correlation_id}
             )"
        )
        .insert()
        .await?;
        db::query!(
            tx,
            "UPDATE migration_batches
             SET status = {next_status}, version = version + 1, updated_at = now()
             WHERE workspace_id = {workspace_id} AND id = {batch_id}"
        )
        .statement()
        .await?;
        Ok(())
    })
    .await
}

async fn prepare_verified_parallel_root(app: &Application, slug: &str) -> laravel::Result<(Uuid, User, Uuid)> {
    prepare_verified_parallel_root_with_fixture(app, slug, full_fixture_zip()).await
}

async fn prepare_verified_parallel_root_with_fixture(
    app: &Application,
    slug: &str,
    fixture: Vec<u8>,
) -> laravel::Result<(Uuid, User, Uuid)> {
    let (workspace_id, user) = workspace(app, slug).await;
    let batch_id = import_bytes(workspace_id, &user, &format!("{slug}-initial"), fixture, "initial.zip").await?;
    generate(workspace_id, batch_id, &user).await?;
    approve_fixture_mappings(workspace_id, &user).await?;
    let actor = user.id as i64;
    let precommit = with_workspace_context(workspace_id, Some(actor), WorkspaceRole::Owner, async move |_ctx| {
        MigrationVerificationService::validate_pre_commit(workspace_id, batch_id, actor).await
    })
    .await?;
    assert_eq!(precommit.overall_result, "passed");
    transition_batch(workspace_id, batch_id, "committing").await?;
    with_workspace_context(workspace_id, Some(actor), WorkspaceRole::Owner, async move |_ctx| {
        ReferenceDataApplicationService::apply(workspace_id, batch_id, actor).await
    })
    .await?;
    with_workspace_context(workspace_id, Some(actor), WorkspaceRole::Owner, async move |_ctx| {
        MigrationJournalHistoryService::commit(workspace_id, batch_id, actor).await
    })
    .await?;
    with_workspace_context(workspace_id, Some(actor), WorkspaceRole::Owner, async move |_ctx| {
        BankTransactionStagingService::stage(workspace_id, batch_id, actor).await
    })
    .await?;
    transition_batch(workspace_id, batch_id, "committed").await?;
    let verification = with_workspace_context(workspace_id, Some(actor), WorkspaceRole::Owner, async move |_ctx| {
        MigrationVerificationService::verify_post_commit(workspace_id, batch_id, actor).await
    })
    .await?;
    assert_eq!(verification.overall_result, "passed");
    assert_eq!(verification.batch_status, "verified");
    Ok((workspace_id, user, batch_id))
}

async fn activate(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    user: &User,
) -> laravel::Result<app::migration::parallel_run::ShadowParallelActivationResult> {
    let input = ShadowParallelActivationInput {
        workspace_id,
        root_batch_id,
        actor_user_id: user.id as i64,
    };
    with_workspace_context(
        workspace_id,
        Some(user.id as i64),
        WorkspaceRole::Owner,
        async move |_ctx| MigrationParallelRunService::activate_shadow_parallel(input).await,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn import_delta(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    user: &User,
    key: &str,
    bytes: Vec<u8>,
    start: Date,
    end: Date,
    scope: Option<&str>,
) -> laravel::Result<app::migration::parallel_run::DeltaRefreshImportResult> {
    let input = DeltaRefreshImportInput {
        workspace_id,
        root_batch_id,
        actor_user_id: user.id as i64,
        filename: "parallel.zip".to_string(),
        content_type: Some("application/zip".to_string()),
        bytes,
        idempotency_key: key.to_string(),
        operation_scope_key: scope.map(str::to_string),
        operation_window_start: start,
        operation_window_end: end,
    };
    with_workspace_context(
        workspace_id,
        Some(user.id as i64),
        WorkspaceRole::Owner,
        async move |_ctx| MigrationParallelRunService::import_delta_refresh(input).await,
    )
    .await
}

async fn compare(
    workspace_id: Uuid,
    delta_batch_id: Uuid,
    user: &User,
) -> laravel::Result<app::migration::parallel_run::ParallelComparisonResult> {
    let input = ParallelComparisonInput {
        workspace_id,
        delta_batch_id,
        actor_user_id: user.id as i64,
        currency_code: None,
        financial_account_id: None,
    };
    with_workspace_context(
        workspace_id,
        Some(user.id as i64),
        WorkspaceRole::Owner,
        async move |_ctx| MigrationParallelRunService::compare_parallel_period(input).await,
    )
    .await
}

async fn compare_scoped(
    workspace_id: Uuid,
    delta_batch_id: Uuid,
    user: &User,
    currency_code: Option<String>,
    financial_account_id: Option<Uuid>,
) -> laravel::Result<app::migration::parallel_run::ParallelComparisonResult> {
    let input = ParallelComparisonInput {
        workspace_id,
        delta_batch_id,
        actor_user_id: user.id as i64,
        currency_code,
        financial_account_id,
    };
    with_workspace_context(
        workspace_id,
        Some(user.id as i64),
        WorkspaceRole::Owner,
        async move |_ctx| MigrationParallelRunService::compare_parallel_period(input).await,
    )
    .await
}

fn nov(day: i8) -> Date {
    Date::new(2026, 11, day).expect("November date")
}

#[laravel::test]
async fn parallel_activation_delta_import_and_matching_comparison_are_epoch_stamped_and_idempotent(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "parallel-match").await?;
    let activation = activate(workspace_id, root_batch_id, &user).await?;
    assert_eq!(activation.comparison_epoch, 1);
    assert_eq!(activation.parallel_run_write_policy, "hard_read_only");
    assert_eq!(activation.batch_status, "parallel_running");
    let replay_activation = activate(workspace_id, root_batch_id, &user).await?;
    assert!(replay_activation.idempotent_replay);
    assert_eq!(
        replay_activation.authority_transition_event_id,
        activation.authority_transition_event_id
    );

    let import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-match-week-1",
        parallel_fixture_zip("100.12345678", "Customer deposit"),
        nov(1),
        nov(7),
        Some("weekly-close"),
    )
    .await?;
    assert_eq!(import.status, "mapping_review");
    assert_eq!(import.identity_basis, "hash_only_file_row");
    assert!(!import.idempotent_replay);
    let replay_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-match-week-1",
        parallel_fixture_zip("100.12345678", "Customer deposit"),
        nov(1),
        nov(7),
        Some("weekly-close"),
    )
    .await?;
    assert!(replay_import.idempotent_replay);
    assert_eq!(replay_import.batch_id, import.batch_id);
    let conflicting_reuse = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-match-week-1",
        parallel_fixture_zip("125.00000000", "Conflicting edit"),
        nov(1),
        nov(7),
        Some("weekly-close"),
    )
    .await;
    assert!(conflicting_reuse.is_err());
    assert_eq!(
        conflicting_reuse.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );

    let production_write_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_target_links links
         JOIN migration_object_identities identities
           ON identities.workspace_id = links.workspace_id AND identities.id = links.object_identity_id
         WHERE links.workspace_id = {workspace_id}
           AND identities.introduced_batch_id = {import.batch_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(production_write_count, 0);
    let hash_only_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_object_identities
         WHERE workspace_id = {workspace_id} AND introduced_batch_id = {import.batch_id} AND identity_basis = 'hash_only_file_row'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert!(hash_only_count > 0);

    let comparison = compare(workspace_id, import.batch_id, &user).await?;
    assert_eq!(comparison.drift_classification, "none");
    assert_eq!(comparison.journal_count_delta, Some(0));
    assert_eq!(comparison.bank_transaction_count_delta, Some(0));
    assert_eq!(comparison.comparison_epoch, activation.comparison_epoch);
    assert_eq!(comparison.parallel_run_write_policy, "hard_read_only");
    assert_eq!(comparison.authoritative_system, "quickbooks_online");
    assert_eq!(comparison.books_system_role, "shadow");
    assert_eq!(comparison.balance_delta, None);
    assert!(
        comparison.canonical_deltas_json["quickbooks_authoritative_copy"]
            .as_str()
            .unwrap()
            .contains("QuickBooks remains authoritative")
    );
    assert_eq!(
        comparison.canonical_deltas_json["identity_semantics"]["exact_per_object_lineage_claim"],
        Value::Bool(false)
    );
    assert_eq!(
        comparison.canonical_deltas_json["row_hash_evidence"]["missing_count"],
        json!(0)
    );
    assert_eq!(
        comparison.canonical_deltas_json["row_hash_evidence"]["new_count"],
        json!(0)
    );

    let comparison_row: (Uuid, String, String) = db::query!(
        "SELECT authority_transition_event_id, parallel_run_write_policy, drift_classification
         FROM migration_parallel_run_comparisons WHERE workspace_id = {workspace_id} AND id = {comparison.comparison_id}"
    )
    .select_one_as()
    .await?
    .expect("comparison row");
    assert_eq!(comparison_row.0, activation.authority_transition_event_id);
    assert_eq!(comparison_row.1, "hard_read_only");
    assert_eq!(comparison_row.2, "none");
    let dependency_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint
         FROM migration_operation_dependencies dependencies
         JOIN migration_operations comparison_operations
           ON comparison_operations.workspace_id = dependencies.workspace_id
          AND comparison_operations.batch_id = dependencies.batch_id
          AND comparison_operations.id = dependencies.operation_id
         JOIN migration_operations refresh_operations
           ON refresh_operations.workspace_id = dependencies.workspace_id
          AND refresh_operations.batch_id = dependencies.batch_id
          AND refresh_operations.id = dependencies.depends_on_operation_id
         WHERE dependencies.workspace_id = {workspace_id}
           AND dependencies.batch_id = {import.batch_id}
           AND comparison_operations.id = {comparison.operation_id}
           AND comparison_operations.operation_type = 'compare_parallel_period'
           AND refresh_operations.operation_type = 'refresh_delta'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(dependency_count, 1);

    let replay = compare(workspace_id, import.batch_id, &user).await?;
    assert!(replay.idempotent_replay);
    assert_eq!(replay.comparison_id, comparison.comparison_id);
    let financial_account_id: Uuid = db::query!(
        "SELECT id FROM financial_accounts WHERE workspace_id = {workspace_id} ORDER BY created_at ASC, id ASC LIMIT 1"
    )
    .scalar()
    .await?
    .expect("migration financial account");
    let scoped = compare_scoped(
        workspace_id,
        import.batch_id,
        &user,
        Some("PHP".to_string()),
        Some(financial_account_id),
    )
    .await?;
    assert!(!scoped.idempotent_replay);
    assert_ne!(scoped.comparison_id, comparison.comparison_id);
    assert_eq!(scoped.financial_account_id, Some(financial_account_id));
    let comparison_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_parallel_run_comparisons WHERE workspace_id = {workspace_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(comparison_count, 2);
    Ok(())
}

#[laravel::test]
async fn delta_watermark_and_hash_only_missing_changed_semantics_are_fail_closed(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "parallel-drift").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let first = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-drift-week-1",
        parallel_fixture_zip("100.12345678", "Customer deposit"),
        nov(1),
        nov(7),
        Some("weekly-close"),
    )
    .await?;

    let overlap = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-drift-overlap",
        parallel_fixture_zip("100.12345678", "Customer deposit"),
        nov(7),
        nov(14),
        Some("weekly-close"),
    )
    .await;
    assert!(overlap.is_err());
    assert!(overlap.unwrap_err().to_string().contains("watermark"));

    let distinct_scope = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-drift-month",
        parallel_fixture_zip("125.00000000", "Customer deposit edited"),
        nov(1),
        nov(30),
        Some("monthly-close"),
    )
    .await?;
    let comparison = compare(workspace_id, distinct_scope.batch_id, &user).await?;
    assert_eq!(comparison.drift_classification, "source_change");
    assert!(comparison.bank_transaction_count_delta.is_some());
    let row_evidence = &comparison.canonical_deltas_json["row_hash_evidence"];
    assert_eq!(row_evidence["missing_count"], json!(1));
    assert_eq!(row_evidence["new_count"], json!(1));
    assert_eq!(row_evidence["missing_rows_auto_removed"], json!(false));
    assert!(
        row_evidence["changed_objects_semantics"]
            .as_str()
            .unwrap()
            .contains("missing-plus-new")
    );
    let exception_reasons: Vec<String> = db::query!(
        "SELECT reason_code FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {distinct_scope.batch_id}
         ORDER BY reason_code ASC"
    )
    .select_as()
    .await?;
    assert!(exception_reasons.contains(&"parallel_hash_rows_missing".to_string()));
    assert!(exception_reasons.contains(&"parallel_hash_rows_new".to_string()));
    let linked_exceptions: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_parallel_comparison_exceptions
         WHERE workspace_id = {workspace_id} AND comparison_id = {comparison.comparison_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert!(linked_exceptions >= 2);
    let superseded_delta_objects: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_objects
         WHERE workspace_id = {workspace_id} AND batch_id IN ({first.batch_id}, {distinct_scope.batch_id})
           AND supersedes_migration_object_id IS NOT NULL"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(superseded_delta_objects, 0);
    Ok(())
}

#[laravel::test]
async fn hash_ordering_instability_is_exception_evidence_not_exact_object_lineage(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root_with_fixture(
        &app,
        "parallel-ordering",
        full_fixture_zip_with_bank(two_row_bank_csv(false)),
    )
    .await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-ordering-week-1",
        parallel_fixture_zip_with_bank(two_row_bank_csv(true)),
        nov(1),
        nov(7),
        Some("weekly-close"),
    )
    .await?;
    let comparison = compare(workspace_id, import.batch_id, &user).await?;
    assert_eq!(comparison.drift_classification, "none");
    let row_evidence = &comparison.canonical_deltas_json["row_hash_evidence"];
    assert_eq!(row_evidence["missing_count"], json!(0));
    assert_eq!(row_evidence["new_count"], json!(0));
    assert_eq!(row_evidence["ordering_instability"], json!(true));
    assert_eq!(
        comparison.canonical_deltas_json["controls"]["bank"]["difference_detected"],
        json!(false)
    );
    let batch_id = import.batch_id;
    let reason_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {batch_id} AND reason_code = 'parallel_hash_ordering_instability'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(reason_count, 1);
    Ok(())
}

#[laravel::test]
async fn operational_write_bypass_is_critical_drift_incident(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "parallel-write-drift").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-write-drift-week-1",
        parallel_fixture_zip("100.12345678", "Customer deposit"),
        nov(1),
        nov(7),
        Some("weekly-close"),
    )
    .await?;
    let journal_id = str::uuid();
    let entry_number = format!("MANUAL-{}", str::uuid().simple());
    db::query!(
        "INSERT INTO journal_headers (
             id, workspace_id, entry_number, entry_date, transaction_type, status, description, currency_code
         ) VALUES (
             {journal_id}, {workspace_id}, {entry_number}, '2026-11-02', 'journal', 'draft', 'direct bypass incident fixture', 'PHP'
         )"
    )
    .insert()
    .await?;
    let comparison = compare(workspace_id, import.batch_id, &user).await?;
    assert_eq!(comparison.drift_classification, "operational_write_drift");
    assert_eq!(
        comparison.canonical_deltas_json["drift"]["operational_write_detected"],
        json!(true)
    );
    let batch_id = import.batch_id;
    let critical_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {batch_id}
           AND reason_code = 'parallel_operational_write_drift' AND severity = 'critical'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(critical_count, 1);
    Ok(())
}

#[laravel::test]
async fn parallel_run_http_endpoints_activate_import_compare_list_and_show(app: Application) -> laravel::Result<()> {
    let (_workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "parallel-http").await?;
    let slug = "parallel-http";
    let activation = app
        .post(format!(
            "/w/{slug}/migration/batches/{root_batch_id}/parallel-run-activation"
        ))
        .acting_as(&user)
        .json(json!({}))
        .await;
    activation.assert_status(201);
    assert_eq!(activation.json()["parallel_activation"]["comparison_epoch"], json!(1));

    let delta_bytes = parallel_fixture_zip("100.12345678", "Customer deposit");
    let import = app
        .post(format!(
            "/w/{slug}/migration/batches/{root_batch_id}/delta-refresh-imports"
        ))
        .acting_as(&user)
        .json(json!({
            "filename": "parallel.zip",
            "content_type": "application/zip",
            "content_base64": BASE64.encode(delta_bytes),
            "idempotency_key": "parallel-http-week-1",
            "operation_scope_key": "weekly-close",
            "operation_window_start": "2026-11-01",
            "operation_window_end": "2026-11-07"
        }))
        .await;
    import.assert_status(201);
    let delta_batch_id: Uuid = import.json()["delta_import"]["batch_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let comparison = app
        .post(format!(
            "/w/{slug}/migration/delta-refresh-batches/{delta_batch_id}/parallel-comparisons"
        ))
        .acting_as(&user)
        .json(json!({}))
        .await;
    comparison.assert_status(201);
    assert_eq!(
        comparison.json()["parallel_comparison"]["drift_classification"],
        json!("none")
    );
    let comparison_id = comparison.json()["parallel_comparison"]["comparison_id"]
        .as_str()
        .unwrap()
        .to_string();

    let replay = app
        .post(format!(
            "/w/{slug}/migration/delta-refresh-batches/{delta_batch_id}/parallel-comparisons"
        ))
        .acting_as(&user)
        .json(json!({}))
        .await;
    replay.assert_status(200);
    assert_eq!(
        replay.json()["parallel_comparison"]["comparison_id"],
        json!(comparison_id)
    );

    let root_index = app
        .get(format!(
            "/w/{slug}/migration/batches/{root_batch_id}/parallel-comparisons"
        ))
        .acting_as(&user)
        .await;
    root_index.assert_status(200);
    assert_eq!(root_index.json()["parallel_comparisons"].as_array().unwrap().len(), 1);
    let delta_index = app
        .get(format!(
            "/w/{slug}/migration/delta-refresh-batches/{delta_batch_id}/parallel-comparisons"
        ))
        .acting_as(&user)
        .await;
    delta_index.assert_status(200);
    assert_eq!(delta_index.json()["parallel_comparisons"].as_array().unwrap().len(), 1);
    let show = app
        .get(format!("/w/{slug}/migration/parallel-comparisons/{comparison_id}"))
        .acting_as(&user)
        .await;
    show.assert_status(200);
    assert_eq!(
        show.json()["parallel_comparison"]["canonical_deltas_json"]["identity_semantics"]["exact_per_object_lineage_claim"],
        json!(false)
    );
    Ok(())
}

#[laravel::test]
async fn unmapped_delta_oracle_evidence_is_unresolved_not_absorbed(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "parallel-unresolved").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let accounts = concat!(
        "QuickBooks Accounts Export\n",
        "name,account_number,account_type,subtype,currency,institution_name,account_mask\n",
        "Cash on Hand,10100,asset,cash,php,Bank of the Philippine Islands,8821\n",
        "Sales Revenue - Vatable,40100,revenue,sales,php,,\n",
        "Other Income,40900,revenue,other,php,,\n"
    );
    let journal = concat!(
        "date,transaction_type,transaction_id,memo,account,debit,credit,vendor,tax_code,class,location,status,reversal_of\n",
        "2026-11-01,Journal,T-1,Opening,Cash on Hand,100.12345678,,,,,,posted,\n",
        "2026-11-01,Journal,T-1,Opening,Sales Revenue - Vatable,,100.12345678,,,,,posted,\n",
        "2026-11-02,Journal,T-2,Unmapped,Other Income,10.00000000,,,,,,posted,\n",
        "2026-11-02,Journal,T-2,Unmapped,Other Income,,10.00000000,,,,,posted,\n"
    );
    let import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-unresolved-week-1",
        parallel_fixture_with_journal(accounts, journal, bank_csv("100.12345678", "Customer deposit")),
        nov(1),
        nov(7),
        Some("weekly-close"),
    )
    .await?;
    let comparison = compare(workspace_id, import.batch_id, &user).await?;
    assert_eq!(comparison.drift_classification, "unresolved");
    assert!(
        !comparison.canonical_deltas_json["drift"]["oracle_or_evidence_problems"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let batch_id = import.batch_id;
    let unresolved_exceptions: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {batch_id}
           AND reason_code = 'parallel_comparison_unresolved' AND severity = 'critical'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(unresolved_exceptions, 1);
    Ok(())
}

#[laravel::test]
async fn migration_effect_tampering_without_corrective_evidence_is_operational_incident(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "parallel-target-tamper").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-target-tamper-week-1",
        parallel_fixture_zip("100.12345678", "Customer deposit"),
        nov(1),
        nov(7),
        Some("weekly-close"),
    )
    .await?;
    db::query!(
        "UPDATE ingestion_items
         SET amount = '99.00000000', updated_at = now()
         WHERE workspace_id = {workspace_id}"
    )
    .statement()
    .await?;
    let comparison = compare(workspace_id, import.batch_id, &user).await?;
    assert_eq!(comparison.drift_classification, "operational_write_drift");
    assert_eq!(
        comparison.canonical_deltas_json["drift"]["migration_target_effect_mismatch_without_corrective_evidence"],
        json!(true)
    );
    assert_eq!(
        comparison.canonical_deltas_json["row_hash_evidence"]["missing_count"],
        json!(0)
    );
    assert_eq!(
        comparison.canonical_deltas_json["row_hash_evidence"]["new_count"],
        json!(0)
    );
    let batch_id = import.batch_id;
    let critical_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {batch_id}
           AND reason_code = 'parallel_operational_write_drift' AND severity = 'critical'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(critical_count, 1);
    Ok(())
}

#[laravel::test]
async fn repeated_weekly_and_monthly_cycles_keep_epoch_and_scope_specific_prior_links(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "parallel-cycles").await?;
    let activation = activate(workspace_id, root_batch_id, &user).await?;
    let mut weekly_ids = Vec::new();
    for (index, (start, end)) in [(1_i8, 7_i8), (8, 14), (15, 21), (22, 28)].into_iter().enumerate() {
        let import = import_delta(
            workspace_id,
            root_batch_id,
            &user,
            &format!("parallel-cycles-week-{}", index + 1),
            parallel_fixture_zip("100.12345678", "Customer deposit"),
            nov(start),
            nov(end),
            Some("weekly-close"),
        )
        .await?;
        let comparison = compare(workspace_id, import.batch_id, &user).await?;
        assert_eq!(comparison.comparison_epoch, activation.comparison_epoch);
        assert_eq!(comparison.parallel_run_write_policy, "hard_read_only");
        weekly_ids.push(comparison.comparison_id);
    }
    assert_eq!(weekly_ids.iter().collect::<std::collections::BTreeSet<_>>().len(), 4);
    let week2_id = weekly_ids[1];
    let week2_prior: Option<String> = db::query!(
        "SELECT canonical_deltas_json->'drift_since_prior_period'->>'prior_comparison_id'
         FROM migration_parallel_run_comparisons WHERE workspace_id = {workspace_id} AND id = {week2_id}"
    )
    .scalar()
    .await?;
    assert_eq!(week2_prior, Some(weekly_ids[0].to_string()));
    let monthly_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-cycles-monthly",
        parallel_fixture_zip("100.12345678", "Customer deposit"),
        nov(1),
        nov(30),
        Some("monthly-close"),
    )
    .await?;
    let monthly = compare(workspace_id, monthly_import.batch_id, &user).await?;
    assert!(monthly.canonical_deltas_json["drift_since_prior_period"]["prior_comparison_id"].is_null());
    let root_status: String =
        db::query!("SELECT status FROM migration_batches WHERE workspace_id = {workspace_id} AND id = {root_batch_id}")
            .scalar()
            .await?
            .unwrap();
    assert_eq!(root_status, "parallel_running");
    Ok(())
}

#[laravel::test]
async fn changed_reference_row_is_missing_plus_new_hash_evidence_not_lineage(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "parallel-reference-change").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let changed_accounts = accounts_csv().replace("Sales Revenue - Vatable", "Sales Revenue - Updated");
    let import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-reference-change-week-1",
        parallel_fixture_with_journal(
            &changed_accounts,
            journal_csv(),
            bank_csv("100.12345678", "Customer deposit"),
        ),
        nov(1),
        nov(7),
        Some("weekly-close"),
    )
    .await?;
    let comparison = compare(workspace_id, import.batch_id, &user).await?;
    assert_eq!(comparison.drift_classification, "source_change");
    let row_evidence = &comparison.canonical_deltas_json["row_hash_evidence"];
    assert_eq!(row_evidence["missing_count"], json!(1));
    assert_eq!(row_evidence["new_count"], json!(1));
    assert_eq!(
        comparison.canonical_deltas_json["identity_semantics"]["exact_per_object_lineage_claim"],
        json!(false)
    );
    let missing = row_evidence["missing_in_current_quickbooks_extract"]
        .as_array()
        .unwrap();
    assert_eq!(missing[0]["source_object_type"], json!("account"));
    assert_eq!(
        missing[0]["semantic"],
        json!("absence is not a tombstone; possible deletion, edit, export omission, or filter change")
    );
    assert_eq!(missing[0]["baseline_rows"]["count"], json!(1));
    let new = row_evidence["new_in_current_quickbooks_extract"].as_array().unwrap();
    assert_eq!(new[0]["source_object_type"], json!("account"));
    assert_eq!(new[0]["delta_rows"]["count"], json!(1));
    Ok(())
}

#[laravel::test]
async fn empty_bank_member_is_missing_evidence_not_an_omitted_file(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "parallel-empty-bank").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-empty-bank-week-1",
        parallel_fixture_zip_with_bank(
            "transaction_id,date,description,amount,reference,payee,account,currency\n".to_string(),
        ),
        nov(1),
        nov(7),
        Some("weekly-close"),
    )
    .await?;
    let comparison = compare(workspace_id, import.batch_id, &user).await?;
    assert_eq!(comparison.drift_classification, "source_change");
    let row_evidence = &comparison.canonical_deltas_json["row_hash_evidence"];
    assert_eq!(row_evidence["missing_count"], json!(1));
    assert_eq!(row_evidence["new_count"], json!(0));
    let missing = row_evidence["missing_in_current_quickbooks_extract"]
        .as_array()
        .unwrap();
    assert_eq!(missing[0]["source_object_type"], json!("bank_transaction"));
    assert_eq!(missing[0]["baseline_rows"]["count"], json!(1));
    assert_eq!(row_evidence["missing_rows_auto_removed"], json!(false));
    Ok(())
}

#[laravel::test]
async fn partially_malformed_delta_input_is_unresolved_not_silently_excluded(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "parallel-malformed").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let malformed_bank = concat!(
        "transaction_id,date,description,amount,reference,payee,account,currency\n",
        "BTXN-000001,not-a-date,Customer deposit,100.12345678,QBREF-20261101-A,Customer Co,Cash on Hand,php\n"
    );
    let import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-malformed-week-1",
        parallel_fixture_zip_with_bank(malformed_bank.to_string()),
        nov(1),
        nov(7),
        Some("weekly-close"),
    )
    .await?;
    let comparison = compare(workspace_id, import.batch_id, &user).await?;
    assert_eq!(comparison.drift_classification, "unresolved");
    assert!(
        comparison.canonical_deltas_json["drift"]["oracle_or_evidence_problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|problem| problem
                .as_str()
                .unwrap()
                .contains("unusable, malformed, unresolved, or quarantined"))
    );
    Ok(())
}

#[laravel::test]
async fn aggregate_preserving_bank_target_tampering_is_exact_lineage_incident(app: Application) -> laravel::Result<()> {
    let fixture = full_fixture_zip_with_bank(two_inflow_bank_csv());
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root_with_fixture(&app, "parallel-aggregate-tamper", fixture).await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-aggregate-tamper-week-1",
        parallel_fixture_zip_with_bank(two_inflow_bank_csv()),
        nov(1),
        nov(7),
        Some("weekly-close"),
    )
    .await?;
    db::query!(
        "UPDATE ingestion_items
         SET amount = CASE reference
             WHEN 'QBREF-20261101-A' THEN '25.00000000'::numeric(20,8)
             WHEN 'QBREF-20261101-B' THEN '100.00000000'::numeric(20,8)
             ELSE amount END,
             updated_at = now()
         WHERE workspace_id = {workspace_id}
           AND reference IN ('QBREF-20261101-A', 'QBREF-20261101-B')"
    )
    .statement()
    .await?;
    let comparison = compare(workspace_id, import.batch_id, &user).await?;
    assert_eq!(
        comparison.canonical_deltas_json["controls"]["bank"]["difference_detected"],
        json!(false)
    );
    assert_eq!(comparison.drift_classification, "operational_write_drift");
    assert_eq!(
        comparison.canonical_deltas_json["drift"]["migration_target_effect_mismatch_without_corrective_evidence"],
        json!(true)
    );
    assert!(
        comparison.canonical_deltas_json["drift"]["target_effect_problem_count"]
            .as_u64()
            .unwrap_or(0)
            > 0
    );
    Ok(())
}

#[laravel::test]
async fn concurrent_identical_delta_imports_create_exactly_one_child_batch(app: Application) -> laravel::Result<()> {
    let slug = "parallel-import-race";
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, slug).await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let encoded = BASE64.encode(parallel_fixture_zip("100.12345678", "Customer deposit"));
    let payload = json!({
        "filename": "week1.zip",
        "content_type": "application/zip",
        "content_base64": encoded,
        "idempotency_key": "parallel-race-week-1",
        "operation_scope_key": "weekly-close",
        "operation_window_start": "2026-11-01",
        "operation_window_end": "2026-11-07"
    });
    let path = format!("/w/{slug}/migration/batches/{root_batch_id}/delta-refresh-imports");
    let first_payload = payload.clone();
    let second_payload = payload;
    let first_path = path.clone();
    let second_path = path;
    let first = async { app.post(&first_path).acting_as(&user).json(first_payload).await };
    let second = async { app.post(&second_path).acting_as(&user).json(second_payload).await };
    let (first, second) = tokio::join!(first, second);
    let mut statuses = [first.status(), second.status()];
    statuses.sort();
    assert_eq!(statuses, [200, 201], "concurrent delta import statuses: {statuses:?}");
    assert_eq!(
        first.json()["delta_import"]["batch_id"],
        second.json()["delta_import"]["batch_id"]
    );
    let child_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_batches
         WHERE workspace_id = {workspace_id} AND root_batch_id = {root_batch_id}
           AND batch_kind = 'delta_refresh' AND idempotency_key = 'parallel-race-week-1'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(child_count, 1);
    Ok(())
}
