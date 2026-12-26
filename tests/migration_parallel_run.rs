use std::io::{Cursor, Write};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};

use app::accounting::{
    AccountCommentService, AccountService, AmendJournalInput, BankImportRequest, BatchJournalUpdates,
    BatchUpdateRequest, CategoryMappingService, CoaPreset, CreateAccountInput, CreateFinancialAccountInput,
    CreateJournalInput, CreateReconciliationInput, ExchangeRateService, FinancialAccountService, ImportAccountRowInput,
    JournalImportRequest, JournalLineInput, JournalService, LedgerBatchService, LedgerTransferService,
    PeriodCloseService, ReconciliationService, StatementLineInput, TransactionKind, UpdateAccountInput,
    UpdateDraftInput, UpdateFinancialAccountInput, UpdatePostedMetadataInput, apply_coa_preset_with_options,
    seed_ph_bir_tax_codes,
};
use app::ingestion::bank_import_commit::{StagedBankImportCommitInput, StagedBankImportCommitService};
use app::ingestion::reconciliation_commit::{StagedReconciliationCommitInput, StagedReconciliationCommitService};
use app::ingestion::{
    ArtifactKind, CommitLinkage, CommitState, EnvelopeIngestionState, IngestionActor, IngestionService,
    IngestionTargetKind, ItemDirection, ItemIngestionState, NewArtifact, NewEnvelope, NewItem, RetentionState,
    ReviewState, SourceChannel, StorageBackend,
};
use app::migration::bank_staging::BankTransactionStagingService;
use app::migration::cutover::{
    CommitCutoverInput, CutoverAttestationInput, ExceptionResolutionInput, FinalArchiveImportInput,
    MigrationCutoverService, StartCutoverInput,
};
use app::migration::dependency_input_sha256;
use app::migration::journal_history::MigrationJournalHistoryService;
use app::migration::mapping_review::{MappingSignoffInput, MigrationMappingReviewService};
use app::migration::parallel_run::{
    DeltaRefreshImportInput, MigrationParallelRunService, ParallelComparisonInput, ShadowParallelActivationInput,
};
use app::migration::reference_data::ReferenceDataApplicationService;
use app::migration::snapshot_import::{MigrationSnapshotImportInput, MigrationSnapshotImportService};
use app::migration::verification::MigrationVerificationService;
use app::models::{User, WorkspaceRole};
use app::proposals::{ApprovalRequestInput, ProposalService};
use app::rule_feedback::{ManualCorrectionInput, RuleFeedbackService};
use app::tenancy::with_workspace_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

type ImmutableExceptionIdentity = (Uuid, Option<Uuid>, Option<Uuid>, String, String, String);

async fn create_user(email: &str) -> User {
    let password = Password::from("MigrationParallel!2026");
    create!(User {
        name: "Migration Parallel Tester",
        email,
        email_verified_at: laravel::now(),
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
            "blank_for_migration": true,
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

fn assert_no_raw_parallel_comparison_sequences(value: &Value) {
    match value {
        Value::Object(object) => {
            for (key, nested) in object {
                assert!(
                    key != "comparison_sequence" && !key.ends_with("_comparison_sequence"),
                    "client projection exposed internal comparison ordering key {key}"
                );
                assert_no_raw_parallel_comparison_sequences(nested);
            }
        }
        Value::Array(values) => {
            for nested in values {
                assert_no_raw_parallel_comparison_sequences(nested);
            }
        }
        _ => {}
    }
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

fn empty_bank_csv() -> String {
    "transaction_id,date,description,amount,reference,payee,account,currency\n".to_string()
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

fn parallel_fixture_without_bank() -> Vec<u8> {
    zip_files(vec![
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

fn unmapped_journal_fixture(bank_contents: String) -> Vec<u8> {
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
    parallel_fixture_with_journal(accounts, journal, bank_contents)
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
            if let Some(target_id) = proposed_target {
                signoff(
                    workspace_id,
                    user,
                    mapping,
                    "reuse_existing",
                    Some("account".to_string()),
                    Some(target_id),
                )
                .await?;
            } else {
                signoff(workspace_id, user, mapping, "create_new", None, None).await?;
            }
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

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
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
    assert_eq!(
        comparison.canonical_deltas_json["coverage_completeness"]["object_families"]["complete"],
        json!(true)
    );
    assert_eq!(
        comparison.canonical_deltas_json["coverage_completeness"]["object_families"]["member_metadata_present"],
        json!(true)
    );
    assert_eq!(
        comparison.canonical_deltas_json["coverage_completeness"]["object_families"]["member_metadata_complete"],
        json!(true)
    );
    assert_eq!(
        comparison.canonical_deltas_json["coverage_completeness"]["watermark"]["complete"],
        json!(true)
    );
    assert_eq!(
        comparison.canonical_deltas_json["coverage_completeness"]["watermark"]["policy"],
        json!("contiguous_inclusive_date_windows_per_operation_scope")
    );
    let source_members = comparison.canonical_deltas_json["coverage_completeness"]["object_families"]["source_members"]
        .as_array()
        .expect("source member coverage");
    assert!(
        source_members
            .iter()
            .any(|member| member["member_name"] == json!("Bank.csv")
                && member["inferred_object_type"] == json!("bank_transaction"))
    );
    assert!(
        source_members
            .iter()
            .any(|member| member["member_name"] == json!("Journal.csv")
                && member["inferred_object_type"] == json!("journal_entry"))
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

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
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

    let gap = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-drift-gap",
        parallel_fixture_zip("999.00000000", "Customer deposit edited in gap"),
        nov(15),
        nov(21),
        Some("weekly-close"),
    )
    .await;
    assert!(gap.is_err());
    assert!(gap.unwrap_err().to_string().contains("coverage gap"));

    let contiguous = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-drift-week-2",
        parallel_fixture_zip("100.12345678", "Customer deposit"),
        nov(8),
        nov(14),
        Some("weekly-close"),
    )
    .await?;
    assert!(!contiguous.idempotent_replay);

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
    let show = app
        .get(format!(
            "/w/parallel-drift/migration/parallel-comparisons/{}",
            comparison.comparison_id
        ))
        .acting_as(&user)
        .await;
    show.assert_status(200);
    let shown_exceptions = show.json()["parallel_comparison"]["exceptions"]
        .as_array()
        .expect("parallel comparison exceptions")
        .clone();
    let shown_reasons = shown_exceptions
        .iter()
        .filter_map(|exception| exception["reason_code"].as_str())
        .collect::<Vec<_>>();
    assert!(shown_reasons.contains(&"parallel_hash_rows_missing"));
    assert!(shown_reasons.contains(&"parallel_hash_rows_new"));
    assert!(
        shown_exceptions.iter().all(|exception| exception["owner_explanation"]
            .as_str()
            .is_some_and(|value| !value.is_empty())
            && exception["created_at"].as_str().is_some_and(|value| !value.is_empty())
            && exception["age_seconds"].as_i64().is_some_and(|value| value >= 0)
            && exception["status"].as_str() == Some("open")),
        "comparison exception drill-down must expose exact owner explanations, status, and aging timestamps: {shown_exceptions:?}"
    );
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

fn assert_hard_read_only_block<T>(result: laravel::Result<T>, label: &str) {
    let error = match result {
        Ok(_) => panic!("{label} must be hard-blocked"),
        Err(error) => error,
    };
    assert_eq!(
        error.status(),
        laravel::http::StatusCode::CONFLICT,
        "{label} returned non-conflict error: {error}"
    );
    assert!(
        error.to_string().contains("hard-blocked"),
        "{label} returned unexpected error: {error}"
    );
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn hard_read_only_shadow_blocks_operational_write_families(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "parallel-hard-readonly").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let financial_account_id: Uuid = db::query!(
        "SELECT id FROM financial_accounts WHERE workspace_id = {workspace_id} ORDER BY created_at ASC, id ASC LIMIT 1"
    )
    .scalar()
    .await?
    .expect("migration fixture financial account");
    let actor = user.id as i64;
    let random_id = str::uuid();
    let other_id = str::uuid();

    with_workspace_context(workspace_id, Some(actor), WorkspaceRole::Owner, async move |_ctx| {
        assert_hard_read_only_block(
            ReconciliationService::create(
                workspace_id,
                CreateReconciliationInput {
                    financial_account_id,
                    statement_start_date: nov(1),
                    statement_end_date: nov(30),
                    beginning_balance: Some(Decimal::from(0)),
                    statement_ending_balance: Decimal::from(0),
                },
            )
            .await,
            "reconciliation create",
        );
        assert_hard_read_only_block(
            JournalService::delete_draft(workspace_id, actor, random_id).await,
            "journal delete",
        );
        assert_hard_read_only_block(
            JournalService::post_draft(workspace_id, actor, random_id).await,
            "journal post",
        );
        assert_hard_read_only_block(
            JournalService::void_journal(workspace_id, actor, random_id).await,
            "journal void",
        );
        assert_hard_read_only_block(
            JournalService::create_journal(
                workspace_id,
                "PHP",
                actor,
                CreateJournalInput {
                    entry_date: nov(2),
                    transaction_type: TransactionKind::Journal,
                    description: "Blocked journal".into(),
                    reference: None,
                    currency_code: "PHP".into(),
                    exchange_rate: None,
                    party_id: None,
                    idempotency_key: Some(format!("hard-readonly-journal-{}", str::uuid())),
                    lines: Vec::new(),
                },
                false,
            )
            .await,
            "journal create",
        );
        assert_hard_read_only_block(
            JournalService::amend_journal(
                workspace_id,
                "PHP",
                actor,
                random_id,
                AmendJournalInput {
                    amendment_date: nov(3),
                    reason: "blocked".into(),
                    replacement: None,
                },
            )
            .await,
            "journal amend/reverse",
        );
        assert_hard_read_only_block(
            JournalService::update_draft(
                workspace_id,
                "PHP",
                actor,
                random_id,
                UpdateDraftInput {
                    entry_date: nov(2),
                    description: "Blocked update".into(),
                    reference: None,
                    currency_code: "PHP".into(),
                    exchange_rate: None,
                    party_id: None,
                    lines: Vec::new(),
                },
            )
            .await,
            "journal draft update",
        );
        assert_hard_read_only_block(
            JournalService::update_posted_metadata(
                workspace_id,
                actor,
                random_id,
                UpdatePostedMetadataInput {
                    reference: None,
                    line_updates: Vec::new(),
                },
            )
            .await,
            "posted journal metadata update",
        );
        assert_hard_read_only_block(
            LedgerBatchService::batch_update(BatchUpdateRequest {
                workspace_id,
                functional_currency: "PHP".into(),
                actor_user_id: actor,
                role: WorkspaceRole::Owner,
                ids: vec![random_id],
                updates: BatchJournalUpdates {
                    account_id: Some(other_id),
                    ..Default::default()
                },
                line_account_id: None,
                reason: Some("blocked".into()),
            })
            .await,
            "batch journal update",
        );
        assert_hard_read_only_block(
            LedgerBatchService::batch_delete(workspace_id, actor, WorkspaceRole::Owner, vec![random_id]).await,
            "batch journal delete",
        );
        assert_hard_read_only_block(
            LedgerBatchService::match_confirm(
                workspace_id,
                actor,
                WorkspaceRole::Owner,
                random_id,
                other_id,
                "blocked",
                "hard-readonly-duplicate-match",
            )
            .await,
            "duplicate journal match",
        );
        assert_hard_read_only_block(
            AccountService::create(
                workspace_id,
                CreateAccountInput {
                    parent_id: None,
                    account_number: "19999".into(),
                    name: "Blocked account".into(),
                    account_type: "asset".into(),
                    subtype: None,
                    currency_code: None,
                    description: None,
                    bir_income_category: None,
                    vat_classification: None,
                    is_vat_exempt: false,
                    default_atc_code: None,
                },
            )
            .await,
            "account create",
        );
        assert_hard_read_only_block(
            AccountService::import_atomic(workspace_id, Vec::<ImportAccountRowInput>::new()).await,
            "account import",
        );
        assert_hard_read_only_block(
            AccountService::update(
                workspace_id,
                random_id,
                UpdateAccountInput {
                    parent_id: None,
                    name: "Blocked update".into(),
                    subtype: None,
                    description: None,
                    bir_income_category: None,
                    vat_classification: None,
                    is_vat_exempt: false,
                    default_atc_code: None,
                },
            )
            .await,
            "account update",
        );
        assert_hard_read_only_block(
            AccountService::deactivate(workspace_id, random_id).await,
            "account deactivate",
        );
        assert_hard_read_only_block(
            CategoryMappingService::update_mapping(workspace_id, random_id, other_id, None).await,
            "category mapping update",
        );
        assert_hard_read_only_block(
            AccountCommentService::create(workspace_id, random_id, actor, "blocked".into()).await,
            "account comment creation",
        );
        assert_hard_read_only_block(
            AccountCommentService::delete(workspace_id, random_id, other_id, actor, WorkspaceRole::Owner).await,
            "account comment deletion",
        );
        assert_hard_read_only_block(
            FinancialAccountService::create(
                workspace_id,
                CreateFinancialAccountInput {
                    account_id: random_id,
                    name: "Blocked financial account".into(),
                    institution_name: None,
                    account_mask: None,
                    account_kind: "bank".into(),
                    currency_code: None,
                },
            )
            .await,
            "financial account create",
        );
        assert_hard_read_only_block(
            FinancialAccountService::update(
                workspace_id,
                financial_account_id,
                UpdateFinancialAccountInput {
                    account_id: None,
                    name: "Blocked financial account update".into(),
                    institution_name: None,
                    account_mask: None,
                    currency_code: None,
                    is_active: None,
                },
            )
            .await,
            "financial account update",
        );
        assert_hard_read_only_block(
            ReconciliationService::add_statement_lines(
                workspace_id,
                random_id,
                vec![StatementLineInput {
                    transaction_date: nov(1),
                    description: "blocked".into(),
                    reference: None,
                    amount: Decimal::from(1),
                    external_id: None,
                    bbox: None,
                    page: None,
                }],
            )
            .await,
            "reconciliation statement-line write",
        );
        assert_hard_read_only_block(
            ReconciliationService::match_statement_line(workspace_id, actor, random_id, other_id, vec![str::uuid()])
                .await,
            "reconciliation match",
        );
        assert_hard_read_only_block(
            ReconciliationService::finalize(workspace_id, actor, random_id).await,
            "reconciliation finalize",
        );
        assert_hard_read_only_block(
            ReconciliationService::reopen(workspace_id, actor, random_id, "blocked").await,
            "reconciliation reopen",
        );
        assert_hard_read_only_block(
            StagedBankImportCommitService::commit(
                StagedBankImportCommitInput {
                    workspace_id,
                    envelope_id: random_id,
                    item_ids: vec![other_id],
                    default_category_id: random_id,
                    post: false,
                    different_payment_item_ids: Vec::new(),
                },
                WorkspaceRole::Owner,
                IngestionActor::user(actor, str::uuid()),
            )
            .await,
            "staged bank-import commit",
        );
        assert_hard_read_only_block(
            StagedReconciliationCommitService::commit(
                StagedReconciliationCommitInput {
                    workspace_id,
                    envelope_id: random_id,
                    reconciliation_id: other_id,
                    item_ids: vec![str::uuid()],
                },
                IngestionActor::user(actor, str::uuid()),
            )
            .await,
            "staged reconciliation commit",
        );
        assert_hard_read_only_block(
            LedgerTransferService::commit_bank_import(
                workspace_id,
                "PHP",
                actor,
                WorkspaceRole::Owner,
                &BankImportRequest {
                    bank_account_id: random_id,
                    default_category_id: other_id,
                    date_format: "YYYY-MM-DD".into(),
                    positive_is_inflow: true,
                    post: false,
                    rows: Vec::new(),
                },
            )
            .await,
            "legacy bank-import commit",
        );
        assert_hard_read_only_block(
            LedgerTransferService::commit_journal_import(
                workspace_id,
                "PHP",
                actor,
                WorkspaceRole::Owner,
                &JournalImportRequest {
                    date_format: "YYYY-MM-DD".into(),
                    post: false,
                    rows: Vec::new(),
                },
            )
            .await,
            "legacy journal-import commit",
        );
        assert_hard_read_only_block(
            IngestionService::create_envelope(
                NewEnvelope::manual(
                    workspace_id,
                    SourceChannel::ManualCsv,
                    IngestionTargetKind::LedgerTransactionCandidate,
                    "hard-readonly-source".into(),
                    format!("hard-readonly-envelope-{}", str::uuid()),
                    "not-a-valid-sha".into(),
                    Some(actor),
                ),
                IngestionActor::user(actor, str::uuid()),
            )
            .await,
            "ingestion envelope creation",
        );
        assert_hard_read_only_block(
            IngestionService::create_item(
                NewItem {
                    workspace_id,
                    envelope_id: random_id,
                    row_index: 0,
                    external_line_id: None,
                    transaction_date: nov(1),
                    description: "blocked".into(),
                    description_normalized: "blocked".into(),
                    reference: None,
                    reference_normalized: None,
                    strong_reference: None,
                    amount: Decimal::from(1),
                    currency_code: "PHP".into(),
                    direction: ItemDirection::Inflow,
                    payee_name: None,
                    payee_normalized: None,
                    confidence: None,
                    extraction_id: None,
                    page: None,
                    bbox: None,
                    duplicate_metadata: json!({}),
                    raw_payload: None,
                },
                IngestionActor::user(actor, str::uuid()),
            )
            .await,
            "ingestion item creation",
        );
        assert_hard_read_only_block(
            IngestionService::create_artifact(
                NewArtifact {
                    workspace_id,
                    envelope_id: random_id,
                    artifact_kind: ArtifactKind::OriginalUpload,
                    storage_backend: StorageBackend::PostgresBytea,
                    storage_key: None,
                    data: Some(b"blocked".to_vec()),
                    sha256: "not-a-valid-sha".into(),
                    content_type: "text/csv".into(),
                    byte_size: 7,
                    page_index: None,
                    renderer_name: None,
                    renderer_version: None,
                    normalized_transform: None,
                    retention_state: RetentionState::Retained,
                    expires_at: None,
                },
                IngestionActor::user(actor, str::uuid()),
            )
            .await,
            "ingestion artifact creation",
        );
        assert_hard_read_only_block(
            IngestionService::purge_artifact(workspace_id, random_id, IngestionActor::user(actor, str::uuid()), None)
                .await,
            "ingestion artifact purge",
        );
        assert_hard_read_only_block(
            IngestionService::transition_envelope_ingestion_state_with_metadata(
                workspace_id,
                random_id,
                EnvelopeIngestionState::Quarantined,
                IngestionActor::user(actor, str::uuid()),
                None,
                json!({}),
            )
            .await,
            "ingestion envelope state transition",
        );
        assert_hard_read_only_block(
            IngestionService::supersede_envelope(
                workspace_id,
                random_id,
                other_id,
                IngestionActor::user(actor, str::uuid()),
                None,
            )
            .await,
            "ingestion envelope supersession",
        );
        assert_hard_read_only_block(
            IngestionService::transition_item_ingestion_state(
                workspace_id,
                random_id,
                ItemIngestionState::Removed,
                IngestionActor::user(actor, str::uuid()),
                None,
            )
            .await,
            "ingestion item state transition",
        );
        assert_hard_read_only_block(
            IngestionService::transition_review_state(
                workspace_id,
                random_id,
                ReviewState::Rejected,
                IngestionActor::user(actor, str::uuid()),
                None,
            )
            .await,
            "ingestion review-state transition",
        );
        assert_hard_read_only_block(
            IngestionService::transition_commit_state(
                workspace_id,
                random_id,
                CommitState::CommitNotApplicable,
                IngestionActor::user(actor, str::uuid()),
                None,
            )
            .await,
            "ingestion commit-state transition",
        );
        assert_hard_read_only_block(
            IngestionService::record_commit_transition(
                workspace_id,
                random_id,
                CommitState::CommitFailed,
                CommitLinkage::Failure {
                    failure_reason: "blocked".into(),
                    idempotency_key: None,
                    source: None,
                },
                IngestionActor::user(actor, str::uuid()),
                None,
            )
            .await,
            "ingestion commit outcome transition",
        );
        assert_hard_read_only_block(
            IngestionService::sync_voided_journal_commits(
                workspace_id,
                random_id,
                "J-1",
                IngestionActor::user(actor, str::uuid()),
            )
            .await,
            "voided journal commit synchronization",
        );
        assert_hard_read_only_block(
            IngestionService::reset_deleted_journal_commits(
                workspace_id,
                random_id,
                IngestionActor::user(actor, str::uuid()),
            )
            .await,
            "deleted journal commit reset",
        );
        assert_hard_read_only_block(
            IngestionService::reopen_rejected_item(
                workspace_id,
                random_id,
                IngestionActor::user(actor, str::uuid()),
                None,
            )
            .await,
            "rejected ingestion item reopening",
        );
        assert_hard_read_only_block(
            RuleFeedbackService::manual_correction(
                ManualCorrectionInput {
                    workspace_id,
                    ingestion_item_id: random_id,
                    action_family: "assign_category".into(),
                    target_account_id: Some(other_id),
                    target_party_id: None,
                    tags: None,
                    reason: Some("blocked".into()),
                    idempotency_key: format!("hard-readonly-correction-{}", str::uuid()),
                },
                IngestionActor::user(actor, str::uuid()),
                WorkspaceRole::Owner,
            )
            .await,
            "manual staging correction",
        );
        assert_hard_read_only_block(
            IngestionService::set_financial_account(
                workspace_id,
                random_id,
                financial_account_id,
                IngestionActor::user(actor, str::uuid()),
            )
            .await,
            "ingestion financial-account reassignment",
        );
        assert_hard_read_only_block(
            ProposalService::approve(
                workspace_id,
                ApprovalRequestInput {
                    workspace_id,
                    proposal_id: random_id,
                    payload_version_id: other_id,
                    payload_sha256: "0".repeat(64),
                    base_state_sha256: "0".repeat(64),
                    nonce: str::uuid(),
                    selected_proposal_item_ids: vec![str::uuid()],
                    idempotency_key: format!("hard-readonly-proposal-{}", str::uuid()),
                },
                IngestionActor::user(actor, str::uuid()),
            )
            .await,
            "proposal approval/application",
        );
        assert_hard_read_only_block(
            ProposalService::apply_next_chunk(workspace_id, random_id, other_id, str::uuid(), 1).await,
            "queued proposal application",
        );
        assert_hard_read_only_block(
            PeriodCloseService::close_period(workspace_id, nov(30), actor).await,
            "period close",
        );
        assert_hard_read_only_block(
            PeriodCloseService::reopen_period(workspace_id, None, "blocked", actor).await,
            "period reopen",
        );
        assert_hard_read_only_block(
            ExchangeRateService::upsert_rate(workspace_id, "PHP", "USD", Decimal::from(1), nov(1), "test").await,
            "exchange-rate upsert",
        );
        assert_hard_read_only_block(
            apply_coa_preset_with_options(workspace_id, CoaPreset::PhilippinesSmb, None, "keep_existing").await,
            "chart preset application",
        );
        assert_hard_read_only_block(seed_ph_bir_tax_codes(workspace_id).await, "tax-code seeding");
        Ok(())
    })
    .await?;

    let party = app
        .post("/w/parallel-hard-readonly/parties")
        .acting_as(&user)
        .json(json!({ "name": "Blocked party", "party_type": "customer" }))
        .await;
    party.assert_status(409);
    let dimension = app
        .post("/w/parallel-hard-readonly/dimensions")
        .acting_as(&user)
        .json(json!({ "dimension_type": "class", "code": "BLK", "name": "Blocked" }))
        .await;
    dimension.assert_status(409);
    let exchange_rate = app
        .post("/w/parallel-hard-readonly/exchange-rates")
        .acting_as(&user)
        .json(json!({
            "from_currency": "PHP",
            "to_currency": "USD",
            "rate": "1.00000000",
            "effective_date": "2026-11-01",
        }))
        .await;
    exchange_rate.assert_status(409);
    let workspace_settings = app
        .patch("/w/parallel-hard-readonly/settings")
        .acting_as(&user)
        .json(json!({ "functional_currency": "USD" }))
        .await;
    workspace_settings.assert_status(409);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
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
    let (exception_id, version): (Uuid, i64) = db::query!(
        "SELECT id, version FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {batch_id} AND reason_code = 'parallel_hash_ordering_instability'"
    )
    .select_one_as()
    .await?
    .expect("ordering instability exception");
    let accept = resolve_exception(
        workspace_id,
        exception_id,
        &user,
        "accepted",
        version,
        "ordering-instability-acceptance",
    )
    .await;
    assert!(accept.is_err());
    assert_eq!(
        accept.unwrap_err().status(),
        laravel::http::StatusCode::UNPROCESSABLE_ENTITY
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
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
    let exception: Option<(Uuid, i64)> = db::query!(
        "SELECT id, version FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {batch_id}
           AND reason_code = 'parallel_operational_write_drift' LIMIT 1"
    )
    .select_one_as()
    .await?;
    let Some((exception_id, version)) = exception else {
        return Err(laravel::Error::msg("operational write exception missing"));
    };
    let acceptance = resolve_exception(
        workspace_id,
        exception_id,
        &user,
        "accepted",
        version,
        "operational-write-acceptance",
    )
    .await;
    assert!(acceptance.is_err());
    assert_eq!(
        acceptance.unwrap_err().status(),
        laravel::http::StatusCode::UNPROCESSABLE_ENTITY
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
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
    assert!(
        root_index.json()["parallel_comparisons"][0]["coverage_completeness"]["object_families"]["complete"]
            .is_boolean(),
        "comparison list must expose machine-readable coverage evidence"
    );
    assert_eq!(
        root_index.json()["parallel_comparisons"][0]["exception_count"],
        json!(0)
    );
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

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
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
        "2026-11-01,Journal,T-1,Opening,Cash on Hand,101.12345678,,,,,,posted,\n",
        "2026-11-01,Journal,T-1,Opening,Sales Revenue - Vatable,,101.12345678,,,,,posted,\n",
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
    let row_new_exceptions: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {batch_id}
           AND reason_code = 'parallel_hash_rows_new'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(row_new_exceptions, 1);

    let show = app
        .get(format!(
            "/w/parallel-unresolved/migration/parallel-comparisons/{}",
            comparison.comparison_id
        ))
        .acting_as(&user)
        .await;
    show.assert_status(200);
    let rows_new_exception = show.json()["parallel_comparison"]["exceptions"]
        .as_array()
        .expect("comparison detail exceptions")
        .iter()
        .find(|exception| exception["reason_code"] == json!("parallel_hash_rows_new"))
        .expect("service-generated rows-new exception projection")
        .clone();
    assert_eq!(rows_new_exception["acceptance_eligibility"]["eligible"], json!(false));
    assert!(
        rows_new_exception["acceptance_eligibility"]["blocking_reasons"]
            .as_array()
            .expect("acceptance blocking reasons")
            .iter()
            .any(|reason| reason == &json!("linked_parallel_evidence_not_exactly_acceptable"))
    );
    assert!(
        rows_new_exception["linked_exact_evidence"]["parallel_comparisons"]
            .as_array()
            .expect("linked comparison evidence")
            .iter()
            .any(|linked| {
                linked["comparison_id"] == json!(comparison.comparison_id)
                    && linked["drift_classification"] == json!("unresolved")
                    && linked["acceptance_evidence_eligible"] == json!(false)
            })
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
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

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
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

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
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

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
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
    assert_eq!(
        comparison.canonical_deltas_json["coverage_completeness"]["object_families"]["complete"],
        json!(true)
    );
    let source_members = comparison.canonical_deltas_json["coverage_completeness"]["object_families"]["source_members"]
        .as_array()
        .expect("source member coverage");
    let bank_member = source_members
        .iter()
        .find(|member| member["member_name"] == json!("Bank.csv"))
        .expect("bank member coverage");
    assert_eq!(bank_member["recognized"], json!(true));
    assert_eq!(bank_member["schema_validation"]["status"], json!("valid"));
    assert_eq!(
        bank_member["schema_validation"]["canonical_headers_sha256"]
            .as_str()
            .expect("canonical headers hash")
            .len(),
        64
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn correct_schema_empty_core_members_count_as_empty_coverage(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "parallel-correct-schema-empty-core").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-correct-schema-empty-core-week-1",
        parallel_fixture_with_journal(
            accounts_csv(),
            "date,transaction_type,transaction_id,memo,account,debit,credit,vendor,tax_code,class,location,status,reversal_of\n",
            "transaction_id,date,description,amount,reference,payee,account,currency\n".to_string(),
        ),
        Date::new(2026, 12, 1).expect("December date"),
        Date::new(2026, 12, 7).expect("December date"),
        Some("weekly-close"),
    )
    .await?;
    let comparison = compare(workspace_id, import.batch_id, &user).await?;
    assert_eq!(comparison.drift_classification, "none");
    let coverage = &comparison.canonical_deltas_json["coverage_completeness"]["object_families"];
    assert_eq!(coverage["complete"], json!(true));
    assert_eq!(coverage["member_metadata_complete"], json!(true));
    assert_eq!(coverage["invalid_core_schema_member_count"], json!(0));
    let bank_member = coverage["source_members"]
        .as_array()
        .expect("source member coverage")
        .iter()
        .find(|member| member["member_name"] == json!("Bank.csv"))
        .expect("bank member coverage");
    assert_eq!(bank_member["recognized"], json!(true));
    assert_eq!(bank_member["schema_validation"]["status"], json!("valid"));
    assert_eq!(bank_member["schema_validation"]["missing_required_families"], json!([]));
    let journal_member = coverage["source_members"]
        .as_array()
        .expect("source member coverage")
        .iter()
        .find(|member| member["member_name"] == json!("Journal.csv"))
        .expect("journal member coverage");
    assert_eq!(journal_member["recognized"], json!(true));
    assert_eq!(journal_member["schema_validation"]["status"], json!("valid"));
    assert_eq!(
        journal_member["schema_validation"]["missing_required_families"],
        json!([])
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn wrong_schema_empty_bank_member_is_malformed_coverage_not_no_drift(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "parallel-wrong-schema-bank").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-wrong-schema-bank-week-1",
        parallel_fixture_zip_with_bank("name,account\n".to_string()),
        Date::new(2026, 12, 1).expect("December date"),
        Date::new(2026, 12, 7).expect("December date"),
        Some("weekly-close"),
    )
    .await?;
    let comparison = compare(workspace_id, import.batch_id, &user).await?;
    assert_eq!(comparison.drift_classification, "unresolved");
    let coverage = &comparison.canonical_deltas_json["coverage_completeness"]["object_families"];
    assert_eq!(coverage["complete"], json!(false));
    assert_eq!(coverage["member_metadata_complete"], json!(false));
    assert_eq!(coverage["invalid_core_schema_member_count"], json!(1));
    let bank_member = coverage["source_members"]
        .as_array()
        .expect("source member coverage")
        .iter()
        .find(|member| member["member_name"] == json!("Bank.csv"))
        .expect("bank member coverage");
    assert_eq!(bank_member["inferred_object_type"], json!("bank_transaction"));
    assert_eq!(bank_member["recognized"], json!(false));
    assert_eq!(bank_member["schema_validation"]["status"], json!("invalid"));
    assert_eq!(
        bank_member["schema_validation"]["missing_required_families"],
        json!(["date", "amount", "description"])
    );
    assert!(
        comparison.canonical_deltas_json["drift"]["oracle_or_evidence_problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|problem| problem
                .as_str()
                .unwrap()
                .contains("wrong or unproven core transaction schema"))
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn omitted_core_transaction_member_is_machine_readable_incomplete_coverage(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "parallel-omitted-bank").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-omitted-bank-week-1",
        parallel_fixture_without_bank(),
        nov(1),
        nov(7),
        Some("weekly-close"),
    )
    .await?;
    let comparison = compare(workspace_id, import.batch_id, &user).await?;
    assert_eq!(comparison.drift_classification, "unresolved");
    let coverage = &comparison.canonical_deltas_json["coverage_completeness"]["object_families"];
    assert_eq!(coverage["complete"], json!(false));
    assert_eq!(
        coverage["missing_transaction_object_types"],
        json!(["bank_transaction"])
    );
    assert!(
        !coverage["source_members"]
            .as_array()
            .expect("source member coverage")
            .iter()
            .any(|member| member["member_name"] == json!("Bank.csv"))
    );
    assert!(
        comparison.canonical_deltas_json["drift"]["oracle_or_evidence_problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|problem| problem.as_str().unwrap().contains("bank_transaction"))
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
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

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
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

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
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

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn reviewer_journal_typed_empty_bank_member_cannot_count_as_bank_coverage(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "parallel-journal-typed-bank-coverage").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-journal-typed-bank-coverage-week-1",
        parallel_fixture_zip_with_bank(
            "date,transaction_type,transaction_id,memo,account,debit,credit,vendor,tax_code,class,location,status,reversal_of\n".to_string(),
        ),
        Date::new(2026, 12, 1).expect("December date"),
        Date::new(2026, 12, 7).expect("December date"),
        Some("weekly-close"),
    )
    .await?;
    let comparison = compare(workspace_id, import.batch_id, &user).await?;
    let coverage = &comparison.canonical_deltas_json["coverage_completeness"]["object_families"];
    assert_eq!(
        comparison.drift_classification, "unresolved",
        "an empty Bank.csv whose headers are strongly journal-typed must not count as bank coverage; coverage={coverage}"
    );
    assert_eq!(coverage["complete"], json!(false));
    assert_eq!(coverage["member_metadata_complete"], json!(false));
    assert_eq!(coverage["invalid_core_schema_member_count"], json!(1));
    let bank_member = coverage["source_members"]
        .as_array()
        .expect("source member coverage")
        .iter()
        .find(|member| member["member_name"] == json!("Bank.csv"))
        .expect("bank member coverage");
    assert_eq!(bank_member["recognized"], json!(false));
    assert_eq!(bank_member["schema_validation"]["status"], json!("invalid"));
    assert_eq!(
        bank_member["schema_validation"]["validation_detail"],
        json!("core schema conflicts with independent canonical-header type evidence")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn ambiguous_core_typed_empty_bank_member_fails_closed(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "parallel-ambiguous-bank-schema").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-ambiguous-bank-schema-week-1",
        parallel_fixture_zip_with_bank("date,transaction_type,account,debit,credit,amount,description\n".to_string()),
        Date::new(2026, 12, 1).expect("December date"),
        Date::new(2026, 12, 7).expect("December date"),
        Some("weekly-close"),
    )
    .await?;
    let comparison = compare(workspace_id, import.batch_id, &user).await?;
    let coverage = &comparison.canonical_deltas_json["coverage_completeness"]["object_families"];
    assert_eq!(comparison.drift_classification, "unresolved");
    assert_eq!(coverage["complete"], json!(false));
    assert_eq!(coverage["invalid_core_schema_member_count"], json!(1));
    let bank_member = coverage["source_members"]
        .as_array()
        .expect("source member coverage")
        .iter()
        .find(|member| member["member_name"] == json!("Bank.csv"))
        .expect("bank member coverage");
    assert_eq!(bank_member["recognized"], json!(false));
    assert_eq!(
        bank_member["schema_validation"]["validation_detail"],
        json!("core schema has ambiguous independent canonical-header type evidence")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn novel_weak_core_typed_empty_bank_member_fails_closed(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "parallel-novel-bank-schema").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "parallel-novel-bank-schema-week-1",
        parallel_fixture_zip_with_bank("date,debit,description\n".to_string()),
        Date::new(2026, 12, 1).expect("December date"),
        Date::new(2026, 12, 7).expect("December date"),
        Some("weekly-close"),
    )
    .await?;
    let comparison = compare(workspace_id, import.batch_id, &user).await?;
    let coverage = &comparison.canonical_deltas_json["coverage_completeness"]["object_families"];
    assert_eq!(comparison.drift_classification, "unresolved");
    assert_eq!(coverage["complete"], json!(false));
    assert_eq!(coverage["invalid_core_schema_member_count"], json!(1));
    let bank_member = coverage["source_members"]
        .as_array()
        .expect("source member coverage")
        .iter()
        .find(|member| member["member_name"] == json!("Bank.csv"))
        .expect("bank member coverage");
    assert_eq!(bank_member["recognized"], json!(false));
    assert_eq!(
        bank_member["schema_validation"]["validation_detail"],
        json!("core schema lacks independent strong canonical-header type evidence")
    );
    Ok(())
}

async fn start_cutover(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    user: &User,
    key: &str,
) -> laravel::Result<app::migration::cutover::StartCutoverResult> {
    let input = StartCutoverInput {
        workspace_id,
        root_batch_id,
        actor_user_id: user.id as i64,
        idempotency_key: key.to_string(),
    };
    with_workspace_context(
        workspace_id,
        Some(user.id as i64),
        WorkspaceRole::Owner,
        async move |_ctx| MigrationCutoverService::start_cutover(input).await,
    )
    .await
}

async fn import_final_archive(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    user: &User,
    key: &str,
    bytes: Vec<u8>,
) -> laravel::Result<app::migration::cutover::FinalArchiveImportResult> {
    let input = FinalArchiveImportInput {
        workspace_id,
        root_batch_id,
        actor_user_id: user.id as i64,
        filename: "terminal-archive.zip".to_string(),
        content_type: Some("application/zip".to_string()),
        bytes,
        idempotency_key: key.to_string(),
        supersedes_final_archive_batch_id: None,
    };
    with_workspace_context(
        workspace_id,
        Some(user.id as i64),
        WorkspaceRole::Owner,
        async move |_ctx| MigrationCutoverService::import_final_archive(input).await,
    )
    .await
}

async fn supersede_final_archive(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    superseded_batch_id: Uuid,
    user: &User,
    role: WorkspaceRole,
    key: &str,
    bytes: Vec<u8>,
) -> laravel::Result<app::migration::cutover::FinalArchiveImportResult> {
    let input = FinalArchiveImportInput {
        workspace_id,
        root_batch_id,
        actor_user_id: user.id as i64,
        filename: "replacement-terminal-archive.zip".to_string(),
        content_type: Some("application/zip".to_string()),
        bytes,
        idempotency_key: key.to_string(),
        supersedes_final_archive_batch_id: Some(superseded_batch_id),
    };
    with_workspace_context(workspace_id, Some(user.id as i64), role, async move |_ctx| {
        MigrationCutoverService::import_final_archive(input).await
    })
    .await
}

#[allow(clippy::too_many_arguments)]
async fn attest_cutover(
    workspace_id: Uuid,
    batch_id: Uuid,
    user: &User,
    key: &str,
    attestation_type: &str,
    statement: &str,
    evidence: Value,
    artifact_id: Option<Uuid>,
    report_id: Option<Uuid>,
) -> laravel::Result<app::migration::cutover::CutoverAttestationResult> {
    let input = CutoverAttestationInput {
        workspace_id,
        batch_id,
        actor_user_id: user.id as i64,
        attestation_type: attestation_type.to_string(),
        statement: statement.to_string(),
        evidence_json: evidence,
        idempotency_key: key.to_string(),
        bound_artifact_id: artifact_id,
        bound_verification_report_id: report_id,
    };
    with_workspace_context(
        workspace_id,
        Some(user.id as i64),
        WorkspaceRole::Owner,
        async move |_ctx| MigrationCutoverService::attest(input).await,
    )
    .await
}

fn verify_final<'a>(
    workspace_id: Uuid,
    batch_id: Uuid,
    user: &'a User,
    key: &'a str,
) -> std::pin::Pin<
    Box<
        dyn std::future::Future<Output = laravel::Result<app::migration::verification::VerificationRunResult>>
            + Send
            + 'a,
    >,
> {
    Box::pin(async move {
        with_workspace_context(
            workspace_id,
            Some(user.id as i64),
            WorkspaceRole::Owner,
            async move |_ctx| {
                MigrationCutoverService::verify_final_cutover(workspace_id, batch_id, user.id as i64, key.to_string())
                    .await
            },
        )
        .await
    })
}

async fn commit_cutover(
    workspace_id: Uuid,
    batch_id: Uuid,
    user: &User,
    nonce: &str,
    report_id: Uuid,
) -> laravel::Result<app::migration::cutover::CommitCutoverResult> {
    let input = CommitCutoverInput {
        workspace_id,
        cutover_batch_id: batch_id,
        actor_user_id: user.id as i64,
        nonce: nonce.to_string(),
        final_verification_report_id: report_id,
    };
    with_workspace_context(
        workspace_id,
        Some(user.id as i64),
        WorkspaceRole::Owner,
        async move |_ctx| MigrationCutoverService::commit_cutover(input).await,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn complete_terminal_recovery_cutover(
    workspace_id: Uuid,
    cutover_batch_id: Uuid,
    archive_batch_id: Uuid,
    artifact_id: Uuid,
    payload_sha256: String,
    canonical_snapshot_sha256: String,
    member_count: i64,
    archive_verification_report_id: Uuid,
    user: &User,
    key_prefix: &str,
) -> laravel::Result<()> {
    let key = format!("{key_prefix}-inventory-attest");
    attest_cutover(
        workspace_id,
        archive_batch_id,
        user,
        &key,
        "terminal_inventory_owner",
        "I attest this exact replacement terminal archive contains everything QuickBooks offered for export; no external totality is claimed by the system.",
        json!({
            "archive_payload_sha256": payload_sha256,
            "canonical_snapshot_sha256": canonical_snapshot_sha256,
            "member_count": member_count,
        }),
        Some(artifact_id),
        None,
    )
    .await?;
    let key = format!("{key_prefix}-runbook-attest");
    attest_cutover(
        workspace_id,
        archive_batch_id,
        user,
        &key,
        "archive_restore_runbook",
        "I accept the archive-and-restore fallback runbook; there is no QuickBooks write-back.",
        json!({
            "archive_payload_sha256": payload_sha256,
            "restore_owner": "owner@example.com",
            "rollback_decision_authority": "owner@example.com",
            "restore_steps": ["retain immutable archive", "restore QuickBooks Online company from backup", "compare archive hashes"],
            "verification_checklist": ["verify archive payload hash", "verify member hashes", "verify opening balances"]
        }),
        Some(artifact_id),
        None,
    )
    .await?;
    let key = format!("{key_prefix}-cutoff-attest");
    attest_cutover(
        workspace_id,
        cutover_batch_id,
        user,
        &key,
        "cutoff_no_quickbooks_writes",
        "I attest no further QuickBooks writes occurred after the cutoff bound to the replacement final archive verification evidence.",
        json!({
            "archive_payload_sha256": payload_sha256,
            "cutoff_at": "2026-11-30T23:59:59+08:00",
        }),
        Some(artifact_id),
        Some(archive_verification_report_id),
    )
    .await?;
    let key = format!("{key_prefix}-tax-attest");
    attest_cutover(
        workspace_id,
        cutover_batch_id,
        user,
        &key,
        "tax_bir_currency_signoff",
        "I explicitly sign off the migrated tax, BIR, and currency treatment for cutover.",
        json!({
            "archive_payload_sha256": payload_sha256,
            "tax_bir_currency": "reviewed_exact_evidence",
        }),
        Some(artifact_id),
        Some(archive_verification_report_id),
    )
    .await?;
    let key = format!("{key_prefix}-recon-attest");
    attest_cutover(
        workspace_id,
        cutover_batch_id,
        user,
        &key,
        "bank_reconciliation_report_only_signoff",
        "I acknowledge bank reconciliation evidence is report-only/not-applicable and no historical matches were fabricated.",
        json!({
            "archive_payload_sha256": payload_sha256,
            "bank_reconciliation": "report_only_not_applicable",
        }),
        Some(artifact_id),
        Some(archive_verification_report_id),
    )
    .await?;

    let key = format!("{key_prefix}-readiness-final");
    let readiness = verify_final(workspace_id, cutover_batch_id, user, &key).await?;
    assert_eq!(readiness.overall_result, "passed");
    assert_eq!(readiness.batch_status, "cutover_ready");
    let critical_control: Option<Value> = db::query!(
        "SELECT tolerance_policy_json FROM migration_control_totals
         WHERE workspace_id = {workspace_id}
           AND verification_report_id = {readiness.verification_report_id}
           AND subject_key = 'critical_exceptions_closed' LIMIT 1"
    )
    .select_one_as()
    .await?;
    assert_eq!(
        critical_control
            .as_ref()
            .and_then(|control| control.get("detail"))
            .and_then(|detail| detail.get("open_or_acknowledged_critical_exception_count"))
            .and_then(Value::as_i64),
        Some(0)
    );
    let nonce = format!("{key_prefix}-commit-nonce");
    let commit = commit_cutover(
        workspace_id,
        cutover_batch_id,
        user,
        &nonce,
        readiness.verification_report_id,
    )
    .await?;
    assert_eq!(commit.batch_status, "cutover_committed");
    assert_eq!(commit.authoritative_system, "books");
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn insert_historical_cutover_attestation(
    workspace_id: Uuid,
    batch_id: Uuid,
    user: &User,
    key: &str,
    attestation_type: &str,
    evidence_json: Value,
    bound_artifact_id: Option<Uuid>,
    bound_verification_report_id: Option<Uuid>,
) -> laravel::Result<Uuid> {
    let id = str::uuid();
    let correlation_id = str::uuid();
    let signer_user_id = user.id as i64;
    let statement = format!("historical {attestation_type} evidence");
    let exact_evidence_sha256 = format!("{:064x}", key.len());
    let request_sha256 = dependency_input_sha256(&json!({
        "attestation_type": attestation_type,
        "batch_id": batch_id,
        "bound_artifact_id": bound_artifact_id,
        "bound_verification_report_id": bound_verification_report_id,
        "evidence_json": evidence_json,
        "statement": statement,
    }));
    db::query!(
        "INSERT INTO migration_cutover_attestations (
             id, workspace_id, batch_id, attestation_type, bound_artifact_id, bound_verification_report_id,
             exact_evidence_sha256, statement, evidence_json, idempotency_key, request_sha256,
             signer_user_id, signer_capability, correlation_id
         ) VALUES (
             {id}, {workspace_id}, {batch_id}, {attestation_type}, {bound_artifact_id}, {bound_verification_report_id},
             {exact_evidence_sha256}, {statement}, {evidence_json}, {key}, {request_sha256},
             {signer_user_id}, 'owner', {correlation_id}
         )"
    )
    .insert()
    .await?;
    Ok(id)
}

async fn seed_elapsed_shadow_activation_for_nov_2026(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    user: &User,
) -> laravel::Result<()> {
    let state_id: Uuid = db::query!("SELECT id FROM workspace_migration_states WHERE workspace_id = {workspace_id}")
        .scalar()
        .await?
        .expect("workspace_migration_states row must exist");
    let epoch: i64 =
        db::query!("SELECT comparison_epoch FROM workspace_migration_states WHERE workspace_id = {workspace_id}")
            .scalar()
            .await?
            .unwrap_or(1);
    let event_id = laravel::str::uuid();
    let correlation_id = laravel::str::uuid();
    let actor = user.id as i64;
    db::query!(
        "INSERT INTO workspace_migration_state_events (
             id, workspace_id, workspace_migration_state_id, event_type,
             previous_authoritative_system, next_authoritative_system,
             previous_interaction_mode, next_interaction_mode,
             previous_write_policy, next_write_policy, comparison_epoch,
             previous_cutover_candidate_batch_id, next_cutover_candidate_batch_id,
             reason, metadata, actor_type, actor_user_id, correlation_id, created_at
         ) VALUES (
             {event_id}, {workspace_id}, {state_id}, 'authority_transition',
             'quickbooks_online', 'quickbooks_online',
             'migration_trial', 'quickbooks_authoritative_shadow',
             NULL, 'hard_read_only', {epoch},
             NULL, {root_batch_id},
             'test fixture: simulate shadow parallel run activated before Nov 2026 windows',
             '{{}}'::jsonb, 'user', {actor}, {correlation_id}, '2026-10-31T00:00:00Z'::timestamptz
         )"
    )
    .insert()
    .await?;
    Ok(())
}

async fn import_q4_proof(workspace_id: Uuid, root_batch_id: Uuid, user: &User) -> laravel::Result<()> {
    seed_elapsed_shadow_activation_for_nov_2026(workspace_id, root_batch_id, user).await?;
    for (index, start, end) in [(1, 1, 7), (2, 8, 14), (3, 15, 21), (4, 22, 28)] {
        let import = import_delta(
            workspace_id,
            root_batch_id,
            user,
            &format!("q4-weekly-{index}"),
            parallel_fixture_zip("100.12345678", "Customer deposit"),
            nov(start),
            nov(end),
            Some("q4-proof-weekly"),
        )
        .await?;
        let comparison = compare(workspace_id, import.batch_id, user).await?;
        assert_eq!(comparison.drift_classification, "none");
        assert_eq!(
            comparison.canonical_deltas_json["coverage_completeness"]["object_families"]["complete"],
            Value::Bool(true)
        );
        assert_eq!(
            comparison.canonical_deltas_json["coverage_completeness"]["watermark"]["complete"],
            Value::Bool(true)
        );
    }
    let monthly = import_delta(
        workspace_id,
        root_batch_id,
        user,
        "q4-monthly-close",
        parallel_fixture_zip("100.12345678", "Customer deposit"),
        nov(1),
        nov(30),
        Some("q4-proof-monthly"),
    )
    .await?;
    let comparison = compare(workspace_id, monthly.batch_id, user).await?;
    assert_eq!(comparison.drift_classification, "none");
    Ok(())
}

async fn account_id(workspace_id: Uuid, user: &User, account_number: &str) -> laravel::Result<Uuid> {
    let account_number = account_number.to_string();
    with_workspace_context(
        workspace_id,
        Some(user.id as i64),
        WorkspaceRole::Owner,
        async move |_ctx| {
            db::query!("SELECT id FROM accounts WHERE workspace_id = {workspace_id} AND account_number = {account_number} LIMIT 1")
                .scalar()
                .await?
                .ok_or_else(|| laravel::Error::msg("account missing"))
        },
    )
    .await
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_terminal_archive_cutover_flips_authority_and_unblocks_writes(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "pr31-cutover").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;

    let premature_archive = import_final_archive(
        workspace_id,
        root_batch_id,
        &user,
        "pr31-premature-archive",
        full_fixture_zip(),
    )
    .await;
    assert!(premature_archive.is_err());
    assert_eq!(
        premature_archive.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );

    let cutover = start_cutover(workspace_id, root_batch_id, &user, "pr31-start-cutover").await?;
    assert_eq!(cutover.migration_interaction_mode, "cutover_frozen");
    assert_eq!(cutover.parallel_run_write_policy, "hard_read_only");
    let replay_start = start_cutover(workspace_id, root_batch_id, &user, "pr31-start-cutover").await?;
    assert!(replay_start.idempotent_replay);
    assert_eq!(replay_start.cutover_batch_id, cutover.cutover_batch_id);
    assert_eq!(
        replay_start.authority_transition_event_id,
        cutover.authority_transition_event_id
    );

    let archive = import_final_archive(
        workspace_id,
        root_batch_id,
        &user,
        "pr31-terminal-archive",
        full_fixture_zip(),
    )
    .await?;
    assert_eq!(archive.status, "verifying");
    assert_eq!(archive.member_count, 3);
    assert_eq!(archive.quarantined_count, 0);
    let archive_replay = import_final_archive(
        workspace_id,
        root_batch_id,
        &user,
        "pr31-terminal-archive",
        full_fixture_zip(),
    )
    .await?;
    assert!(archive_replay.idempotent_replay);
    assert_eq!(archive_replay.batch_id, archive.batch_id);
    let archive_conflicting = import_final_archive(
        workspace_id,
        root_batch_id,
        &user,
        "pr31-terminal-archive",
        parallel_fixture_zip("125.00000000", "Conflicting archive edit"),
    )
    .await;
    assert!(archive_conflicting.is_err());
    assert_eq!(
        archive_conflicting.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );
    let second_archive = import_final_archive(
        workspace_id,
        root_batch_id,
        &user,
        "pr31-terminal-archive-second",
        full_fixture_zip(),
    )
    .await;
    assert!(second_archive.is_err());
    assert_eq!(
        second_archive.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );

    let ordinary_archive_objects: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_objects WHERE workspace_id = {workspace_id} AND batch_id = {archive.batch_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(ordinary_archive_objects, 0);
    let archive_members: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_final_archive_members
         WHERE workspace_id = {workspace_id} AND final_archive_batch_id = {archive.batch_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(archive_members, 3);

    let archive_verification = verify_final(workspace_id, archive.batch_id, &user, "pr31-verify-archive").await?;
    if archive_verification.overall_result != "passed" {
        let controls: Vec<Value> = db::query!(
            "SELECT tolerance_policy_json FROM migration_control_totals
             WHERE workspace_id = {workspace_id} AND verification_report_id = {archive_verification.verification_report_id}
             ORDER BY created_at, id"
        )
        .select_as()
        .await?;
        eprintln!("archive verification controls: {controls:#?}");
    }
    assert_eq!(archive_verification.overall_result, "passed");
    assert_eq!(archive_verification.batch_status, "verified");
    let archive_verification_replay =
        verify_final(workspace_id, archive.batch_id, &user, "pr31-verify-archive").await?;
    assert!(archive_verification_replay.idempotent_replay);
    assert_eq!(
        archive_verification_replay.verification_report_id,
        archive_verification.verification_report_id
    );

    let premature_readiness = verify_final(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "pr31-readiness-before-attest",
    )
    .await?;
    assert_eq!(premature_readiness.overall_result, "unresolved");
    assert_eq!(premature_readiness.batch_status, "verifying");
    assert!(premature_readiness.critical_count > 0);

    let generated_chain_artifact: Option<(Uuid, String)> = db::query!(
        "SELECT id, payload_sha256 FROM migration_source_artifacts
         WHERE workspace_id = {workspace_id} AND batch_id = {archive.batch_id}
           AND metadata ->> 'snapshot_role' = 'final_cutover_object_chain_heads'
         ORDER BY created_at, id LIMIT 1"
    )
    .select_one_as()
    .await?;
    let Some((generated_chain_artifact_id, generated_chain_hash)) = generated_chain_artifact else {
        return Err(laravel::Error::msg("generated object-chain evidence artifact missing"));
    };
    let generated_archive_attestation = attest_cutover(
        workspace_id,
        archive.batch_id,
        &user,
        "pr31-generated-chain-attest",
        "terminal_inventory_owner",
        "Generated chain evidence must not be accepted as the terminal archive.",
        json!({"archive_payload_sha256": generated_chain_hash}),
        Some(generated_chain_artifact_id),
        None,
    )
    .await;
    assert!(generated_archive_attestation.is_err());
    assert_eq!(
        generated_archive_attestation.unwrap_err().status(),
        laravel::http::StatusCode::UNPROCESSABLE_ENTITY
    );

    let archive_hash_evidence = json!({
        "archive_payload_sha256": archive.payload_sha256,
        "canonical_snapshot_sha256": archive.canonical_snapshot_sha256,
        "member_count": archive.member_count,
    });
    let inventory = attest_cutover(
        workspace_id,
        archive.batch_id,
        &user,
        "pr31-inventory-attest",
        "terminal_inventory_owner",
        "I attest this exact terminal archive contains everything QuickBooks offered for export; no external totality is claimed by the system.",
        archive_hash_evidence.clone(),
        Some(archive.artifact_id),
        None,
    )
    .await?;
    assert_eq!(inventory.signer_capability, "owner");
    let inventory_replay = attest_cutover(
        workspace_id,
        archive.batch_id,
        &user,
        "pr31-inventory-attest",
        "terminal_inventory_owner",
        "I attest this exact terminal archive contains everything QuickBooks offered for export; no external totality is claimed by the system.",
        archive_hash_evidence,
        Some(archive.artifact_id),
        None,
    )
    .await?;
    assert!(inventory_replay.idempotent_replay);
    let wrong_hash_attestation = attest_cutover(
        workspace_id,
        archive.batch_id,
        &user,
        "pr31-wrong-hash-attest",
        "terminal_inventory_owner",
        "Wrong hash must fail closed.",
        json!({"archive_payload_sha256": "0000000000000000000000000000000000000000000000000000000000000000"}),
        Some(archive.artifact_id),
        None,
    )
    .await;
    assert!(wrong_hash_attestation.is_err());
    assert_eq!(
        wrong_hash_attestation.unwrap_err().status(),
        laravel::http::StatusCode::UNPROCESSABLE_ENTITY
    );
    let accountant = create_user("pr31-cutover-accountant@example.com").await;
    let accountant_member_id = str::uuid();
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         VALUES ({accountant_member_id}, {workspace_id}, {accountant.id}, 'accountant')"
    )
    .insert()
    .await?;
    let owner_only_attestation = attest_cutover(
        workspace_id,
        archive.batch_id,
        &accountant,
        "pr31-terminal-inventory-accountant-negative",
        "terminal_inventory_owner",
        "Wrong signer capability must fail closed.",
        json!({"archive_payload_sha256": archive.payload_sha256}),
        Some(archive.artifact_id),
        None,
    )
    .await;
    assert!(owner_only_attestation.is_err());
    assert_eq!(
        owner_only_attestation.unwrap_err().status(),
        laravel::http::StatusCode::FORBIDDEN
    );

    attest_cutover(
        workspace_id,
        archive.batch_id,
        &user,
        "pr31-runbook-attest",
        "archive_restore_runbook",
        "I accept the archive-and-restore fallback runbook; there is no QuickBooks write-back.",
        json!({
            "archive_payload_sha256": archive.payload_sha256,
            "restore_owner": "owner@example.com",
            "rollback_decision_authority": "owner@example.com",
            "restore_steps": ["retain immutable archive", "restore QuickBooks Online company from backup", "compare archive hashes"],
            "verification_checklist": ["verify archive payload hash", "verify member hashes", "verify opening balances"]
        }),
        Some(archive.artifact_id),
        None,
    )
    .await?;
    attest_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "pr31-cutoff-attest",
        "cutoff_no_quickbooks_writes",
        "I attest no further QuickBooks writes occurred after the cutoff bound to the final archive verification evidence.",
        json!({
            "archive_payload_sha256": archive.payload_sha256,
            "cutoff_at": "2026-11-30T23:59:59+08:00",
        }),
        Some(archive.artifact_id),
        Some(archive_verification.verification_report_id),
    )
    .await?;
    attest_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "pr31-tax-attest",
        "tax_bir_currency_signoff",
        "I explicitly sign off the migrated tax, BIR, and currency treatment for cutover.",
        json!({
            "archive_payload_sha256": archive.payload_sha256,
            "tax_bir_currency": "reviewed_exact_evidence",
        }),
        Some(archive.artifact_id),
        Some(archive_verification.verification_report_id),
    )
    .await?;
    attest_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "pr31-recon-attest",
        "bank_reconciliation_report_only_signoff",
        "I acknowledge bank reconciliation evidence is report-only/not-applicable and no historical matches were fabricated.",
        json!({
            "archive_payload_sha256": archive.payload_sha256,
            "bank_reconciliation": "report_only_not_applicable",
        }),
        Some(archive.artifact_id),
        Some(archive_verification.verification_report_id),
    )
    .await?;

    let readiness = verify_final(workspace_id, cutover.cutover_batch_id, &user, "pr31-readiness-final").await?;
    if readiness.overall_result != "passed" {
        let controls: Vec<Value> = db::query!(
            "SELECT tolerance_policy_json FROM migration_control_totals
             WHERE workspace_id = {workspace_id} AND verification_report_id = {readiness.verification_report_id}
             ORDER BY created_at, id"
        )
        .select_as()
        .await?;
        eprintln!("readiness controls: {controls:#?}");
    }
    assert_eq!(readiness.overall_result, "passed");
    assert_eq!(readiness.batch_status, "cutover_ready");
    let readiness_replay = verify_final(workspace_id, cutover.cutover_batch_id, &user, "pr31-readiness-final").await?;
    assert!(readiness_replay.idempotent_replay);
    assert_eq!(
        readiness_replay.verification_report_id,
        readiness.verification_report_id
    );

    let premature_commit = commit_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "pr31-premature-commit-nonce",
        archive_verification.verification_report_id,
    )
    .await;
    assert!(premature_commit.is_err());
    assert_eq!(
        premature_commit.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );

    let cash_id = account_id(workspace_id, &user, "10100").await?;
    let revenue_id = account_id(workspace_id, &user, "40100").await?;
    let actor = user.id as i64;
    let preflip_write = with_workspace_context(workspace_id, Some(actor), WorkspaceRole::Owner, async move |_ctx| {
        JournalService::create_journal(
            workspace_id,
            "PHP",
            actor,
            CreateJournalInput {
                entry_date: nov(29),
                transaction_type: TransactionKind::Journal,
                description: "Hard-blocked pre-cutover write".into(),
                reference: None,
                currency_code: "PHP".into(),
                exchange_rate: None,
                party_id: None,
                idempotency_key: Some(format!("pre-cutover-write-{}", str::uuid())),
                lines: vec![
                    JournalLineInput {
                        account_id: cash_id,
                        description: None,
                        debit: Decimal::from(1_i64),
                        credit: Decimal::from(0_i64),
                        party_id: None,
                        tax_code_id: None,
                        dimension_id: None,
                    },
                    JournalLineInput {
                        account_id: revenue_id,
                        description: None,
                        debit: Decimal::from(0_i64),
                        credit: Decimal::from(1_i64),
                        party_id: None,
                        tax_code_id: None,
                        dimension_id: None,
                    },
                ],
            },
            false,
        )
        .await
    })
    .await;
    assert_hard_read_only_block(preflip_write, "cutover-frozen journal create");

    let commit = commit_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "pr31-cutover-commit-nonce",
        readiness.verification_report_id,
    )
    .await?;
    assert_eq!(commit.batch_status, "cutover_committed");
    assert_eq!(commit.authoritative_system, "books");
    assert_eq!(commit.migration_interaction_mode, "books_authoritative");
    assert_eq!(commit.parallel_run_write_policy, None);
    let commit_replay = commit_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "pr31-cutover-commit-nonce",
        readiness.verification_report_id,
    )
    .await?;
    assert!(commit_replay.idempotent_replay);
    assert_eq!(commit_replay.operation_id, commit.operation_id);
    assert_eq!(
        commit_replay.authority_transition_event_id,
        commit.authority_transition_event_id
    );
    let conflicting_commit = commit_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "different-nonce",
        readiness.verification_report_id,
    )
    .await;
    assert!(conflicting_commit.is_err());
    assert_eq!(
        conflicting_commit.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );

    Box::pin(assert_exact_post_commit_replays(
        workspace_id,
        root_batch_id,
        user.clone(),
        cutover.cutover_batch_id,
    ))
    .await?;

    with_workspace_context(workspace_id, Some(actor), WorkspaceRole::Owner, async move |_ctx| {
        JournalService::create_journal(
            workspace_id,
            "PHP",
            actor,
            CreateJournalInput {
                entry_date: nov(29),
                transaction_type: TransactionKind::Journal,
                description: "Books-authoritative post-cutover write".into(),
                reference: None,
                currency_code: "PHP".into(),
                exchange_rate: None,
                party_id: None,
                idempotency_key: Some(format!("post-cutover-write-{}", str::uuid())),
                lines: vec![
                    JournalLineInput {
                        account_id: cash_id,
                        description: None,
                        debit: Decimal::from(1_i64),
                        credit: Decimal::from(0_i64),
                        party_id: None,
                        tax_code_id: None,
                        dimension_id: None,
                    },
                    JournalLineInput {
                        account_id: revenue_id,
                        description: None,
                        debit: Decimal::from(0_i64),
                        credit: Decimal::from(1_i64),
                        party_id: None,
                        tax_code_id: None,
                        dimension_id: None,
                    },
                ],
            },
            false,
        )
        .await
    })
    .await?;
    let archive_read = app
        .get(format!("/w/pr31-cutover/migration/batches/{}", archive.batch_id))
        .acting_as(&user)
        .await;
    archive_read.assert_status(200);
    let archive_body = archive_read.json();
    assert_eq!(archive_body["batch"]["batch_kind"].as_str(), Some("final_archive"));
    assert_eq!(
        archive_body["cutover_evidence"]["final_archive_members"]
            .as_array()
            .expect("archive members read model")
            .len(),
        3
    );
    assert!(
        archive_body["cutover_evidence"]["final_archive_members"]
            .as_array()
            .expect("archive members read model")
            .iter()
            .all(|member| member["content_sha256"].as_str().is_some())
    );
    assert_eq!(
        archive_body["cutover_evidence"]["attestations"]
            .as_array()
            .expect("archive attestations read model")
            .len(),
        2
    );

    let cutover_read = app
        .get(format!(
            "/w/pr31-cutover/migration/batches/{}",
            cutover.cutover_batch_id
        ))
        .acting_as(&user)
        .await;
    cutover_read.assert_status(200);
    let cutover_body = cutover_read.json();
    assert_eq!(
        cutover_body["cutover_evidence"]["attestations"]
            .as_array()
            .expect("cutover attestations read model")
            .len(),
        3
    );
    assert!(
        cutover_body["cutover_evidence"]["attestations"]
            .as_array()
            .expect("cutover attestations read model")
            .iter()
            .all(|attestation| attestation["exact_evidence_sha256"].as_str().is_some())
    );
    Ok(())
}

async fn insert_scale_probe_objects(workspace_id: Uuid, root_batch_id: Uuid, row_count: i32) -> laravel::Result<()> {
    db::query!(
        "INSERT INTO migration_object_identities (
             id, workspace_id, root_batch_id, introduced_batch_id, source_object_type,
             source_object_identity_key, identity_basis
         )
         SELECT gen_random_uuid(), {workspace_id}, {root_batch_id}, {root_batch_id}, 'bank_transaction',
                'scale-probe-' || series, 'stable_source_id'
         FROM generate_series(1, {row_count}) AS series"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO migration_objects (
             id, workspace_id, batch_id, object_identity_id, object_version_number, presence_state,
             source_object_type, canonical_payload_json, payload_sha256, parse_status, normalization_status,
             object_dedupe_sha256, actor_type, correlation_id
         )
         SELECT gen_random_uuid(), {workspace_id}, {root_batch_id}, identities.id, 1, 'present',
                'bank_transaction', jsonb_build_object('scale_probe_row', series),
                repeat('a', 64), 'parsed', 'normalized', repeat('b', 64), 'system', gen_random_uuid()
         FROM generate_series(1, {row_count}) AS series
         JOIN migration_object_identities identities
           ON identities.workspace_id = {workspace_id}
          AND identities.root_batch_id = {root_batch_id}
          AND identities.source_object_type = 'bank_transaction'
          AND identities.source_object_identity_key = 'scale-probe-' || series"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO migration_object_states (
             id, workspace_id, object_identity_id, current_migration_object_id, disposition,
             actor_type, correlation_id
         )
         SELECT gen_random_uuid(), {workspace_id}, identities.id, objects.id, 'pending', 'system', gen_random_uuid()
         FROM generate_series(1, {row_count}) AS series
         JOIN migration_object_identities identities
           ON identities.workspace_id = {workspace_id}
          AND identities.root_batch_id = {root_batch_id}
          AND identities.source_object_type = 'bank_transaction'
          AND identities.source_object_identity_key = 'scale-probe-' || series
         JOIN migration_objects objects
           ON objects.workspace_id = {workspace_id}
          AND objects.object_identity_id = identities.id"
    )
    .insert()
    .await?;
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_final_verification_object_chain_evidence_survives_large_delta_accumulation(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "pr31-scale-chain").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;
    start_cutover(workspace_id, root_batch_id, &user, "pr31-scale-start").await?;
    let archive = import_final_archive(
        workspace_id,
        root_batch_id,
        &user,
        "pr31-scale-archive",
        full_fixture_zip(),
    )
    .await?;
    insert_scale_probe_objects(workspace_id, root_batch_id, 4200).await?;
    let verification = verify_final(workspace_id, archive.batch_id, &user, "pr31-scale-verify").await?;
    assert!(!verification.verification_report_id.is_nil());
    let object_chain: Value = db::query!(
        "SELECT snapshots.object_chain_heads_json
         FROM migration_verification_input_snapshots snapshots
         JOIN migration_verification_report_inputs inputs
           ON inputs.workspace_id = snapshots.workspace_id AND inputs.input_snapshot_id = snapshots.id
         WHERE snapshots.workspace_id = {workspace_id}
           AND inputs.verification_report_id = {verification.verification_report_id}
         ORDER BY inputs.position ASC LIMIT 1"
    )
    .scalar()
    .await?
    .expect("object chain evidence");
    assert_eq!(
        object_chain[0]["representation"].as_str(),
        Some("chunked_immutable_artifacts")
    );
    assert!(object_chain[0]["row_count"].as_i64().unwrap_or_default() >= 4200);
    let parts = object_chain[0]["parts"]
        .as_array()
        .expect("object chain artifact parts");
    assert!(!parts.is_empty());
    let artifact_id: Uuid = parts[0]["artifact_id"]
        .as_str()
        .expect("artifact id")
        .parse()
        .expect("artifact uuid");
    let artifact_hash = parts[0]["payload_sha256"].as_str().expect("artifact hash");
    let matching_artifacts: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_source_artifacts
         WHERE workspace_id = {workspace_id} AND id = {artifact_id}
           AND payload_sha256 = {artifact_hash} AND data IS NOT NULL"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(matching_artifacts, 1);
    Ok(())
}

async fn assert_exact_post_commit_replays(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    user: User,
    cutover_batch_id: Uuid,
) -> laravel::Result<()> {
    let post_commit_start_replay = start_cutover(workspace_id, root_batch_id, &user, "pr31-start-cutover").await?;
    assert!(post_commit_start_replay.idempotent_replay);
    assert_eq!(post_commit_start_replay.batch_status, "validating");
    assert_eq!(post_commit_start_replay.authoritative_system, "quickbooks_online");
    assert_eq!(post_commit_start_replay.migration_interaction_mode, "cutover_frozen");
    assert_eq!(post_commit_start_replay.parallel_run_write_policy, "hard_read_only");
    let post_verification_archive_replay = import_final_archive(
        workspace_id,
        root_batch_id,
        &user,
        "pr31-terminal-archive",
        full_fixture_zip(),
    )
    .await?;
    assert!(post_verification_archive_replay.idempotent_replay);
    assert_eq!(post_verification_archive_replay.status, "verifying");
    assert_eq!(post_verification_archive_replay.artifact_kind, "zip_archive");
    assert_eq!(post_verification_archive_replay.member_count, 3);
    let post_commit_readiness_replay =
        verify_final(workspace_id, cutover_batch_id, &user, "pr31-readiness-final").await?;
    assert!(post_commit_readiness_replay.idempotent_replay);
    assert_eq!(post_commit_readiness_replay.batch_status, "cutover_ready");

    let attestation_tamper = db::query!(
        "UPDATE migration_cutover_attestations
         SET statement = 'tampered attestation'
         WHERE workspace_id = {workspace_id} AND batch_id = {cutover_batch_id}"
    )
    .statement()
    .await;
    assert!(attestation_tamper.is_err());
    let archive_member_delete = db::query!(
        "DELETE FROM migration_final_archive_members
         WHERE workspace_id = {workspace_id} AND final_archive_batch_id IN (
             SELECT final_archive_batch_id FROM workspace_migration_states WHERE workspace_id = {workspace_id}
         )"
    )
    .statement()
    .await;
    assert!(archive_member_delete.is_err());

    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_terminal_archive_hash_mismatch_fails_closed_and_acknowledgment_does_not_satisfy(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "pr31-archive-mismatch").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;
    let cutover = start_cutover(workspace_id, root_batch_id, &user, "pr31-mismatch-start").await?;
    let mismatched_archive = parallel_fixture_zip("125.00000000", "QuickBooks edit absent from migration");
    let archive = import_final_archive(
        workspace_id,
        root_batch_id,
        &user,
        "pr31-mismatch-archive",
        mismatched_archive,
    )
    .await?;
    let verification = verify_final(workspace_id, archive.batch_id, &user, "pr31-mismatch-verify").await?;
    assert_eq!(verification.overall_result, "failed");
    assert_ne!(verification.batch_status, "verified");
    let exception: Option<(Uuid, i64, String)> = db::query!(
        "SELECT id, version, status FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {archive.batch_id}
           AND reason_code = 'final_archive_hash_set_mismatch' LIMIT 1"
    )
    .select_one_as()
    .await?;
    let Some((exception_id, version, status)) = exception else {
        return Err(laravel::Error::msg("hash mismatch exception missing"));
    };
    assert_eq!(status, "open");
    let resolution_input = ExceptionResolutionInput {
        workspace_id,
        migration_exception_id: exception_id,
        actor_user_id: user.id as i64,
        action: "acknowledged".to_string(),
        exact_exception_version: version,
        reason: "visibility only".to_string(),
        evidence_json: json!({"visibility_only": true}),
        idempotency_key: "pr31-mismatch-ack".to_string(),
    };
    let resolution = with_workspace_context(
        workspace_id,
        Some(user.id as i64),
        WorkspaceRole::Owner,
        async move |_ctx| MigrationCutoverService::resolve_exception(resolution_input).await,
    )
    .await?;
    assert_eq!(resolution.next_status, "acknowledged");
    let retry = verify_final(workspace_id, archive.batch_id, &user, "pr31-mismatch-verify-retry").await?;
    assert_eq!(retry.overall_result, "failed");
    assert_eq!(retry.exception_count, 0);
    assert_ne!(retry.batch_status, "verified");
    let open_exceptions: Vec<(Uuid, i64)> = db::query!(
        "SELECT id, version FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {archive.batch_id}
           AND reason_code = 'final_archive_hash_set_mismatch'
           AND status IN ('open', 'acknowledged')
         ORDER BY created_at, id"
    )
    .select_as()
    .await?;
    assert_eq!(open_exceptions.len(), 1);
    for (index, (open_exception_id, current_version)) in open_exceptions.iter().enumerate() {
        let accepted = resolve_exception(
            workspace_id,
            *open_exception_id,
            &user,
            "accepted",
            *current_version,
            &format!("pr31-mismatch-accept-{index}"),
        )
        .await?;
        assert_eq!(accepted.next_status, "accepted");
    }
    let current_version: i64 = db::query!(
        "SELECT version FROM migration_exceptions WHERE workspace_id = {workspace_id} AND id = {exception_id}"
    )
    .scalar()
    .await?
    .expect("exception version");
    let stale_version_retry = resolve_exception(
        workspace_id,
        exception_id,
        &user,
        "accepted",
        current_version - 1,
        "pr31-mismatch-accept-stale-version",
    )
    .await;
    assert!(stale_version_retry.is_err());
    assert_eq!(
        stale_version_retry.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );
    let accepted_retry = verify_final(workspace_id, archive.batch_id, &user, "pr31-mismatch-verify-accepted").await?;
    assert_eq!(accepted_retry.overall_result, "passed");
    assert_eq!(accepted_retry.batch_status, "verified");
    assert!(cutover.cutover_batch_id != archive.batch_id);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr32_failed_terminal_archive_supersession_rebinds_exact_replacement(app: Application) -> laravel::Result<()> {
    let slug = "pr32-archive-recovery";
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, slug).await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;
    let cutover = start_cutover(workspace_id, root_batch_id, &user, "pr32-recovery-start").await?;

    let wrong_archive = import_final_archive(
        workspace_id,
        root_batch_id,
        &user,
        "pr32-wrong-terminal-archive",
        parallel_fixture_without_bank(),
    )
    .await?;
    let failed = verify_final(workspace_id, wrong_archive.batch_id, &user, "pr32-wrong-verify").await?;
    assert_eq!(failed.overall_result, "failed");
    assert!(failed.exception_count > 0);
    let first_exception_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_archive.batch_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    let repeated = verify_final(workspace_id, wrong_archive.batch_id, &user, "pr32-wrong-verify-repeat").await?;
    assert_eq!(repeated.overall_result, "failed");
    assert_eq!(repeated.exception_count, 0);
    let repeated_exception_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_archive.batch_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(repeated_exception_count, first_exception_count);

    let pre_recovery_readiness = verify_final(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "pr32-pre-recovery-readiness",
    )
    .await?;
    assert_eq!(pre_recovery_readiness.overall_result, "unresolved");
    let pre_recovery_critical_control: Option<Value> = db::query!(
        "SELECT tolerance_policy_json FROM migration_control_totals
         WHERE workspace_id = {workspace_id}
           AND verification_report_id = {pre_recovery_readiness.verification_report_id}
           AND subject_key = 'critical_exceptions_closed' LIMIT 1"
    )
    .select_one_as()
    .await?;
    assert_eq!(
        pre_recovery_critical_control
            .as_ref()
            .and_then(|control| control.get("detail"))
            .and_then(|detail| detail.get("open_or_acknowledged_critical_exception_count"))
            .and_then(Value::as_i64),
        Some(first_exception_count)
    );
    let pre_recovery_commit = commit_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "pr32-pre-recovery-commit-nonce",
        pre_recovery_readiness.verification_report_id,
    )
    .await;
    assert!(pre_recovery_commit.is_err());
    assert_eq!(
        pre_recovery_commit.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );

    let wrong_artifact_rows: Vec<(Uuid, String)> = db::query!(
        "SELECT id, payload_sha256 FROM migration_source_artifacts
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_archive.batch_id}
         ORDER BY created_at, id"
    )
    .select_as()
    .await?;
    let wrong_report_rows: Vec<(Uuid, String, String)> = db::query!(
        "SELECT id, report_sha256, overall_result FROM migration_verification_reports
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_archive.batch_id}
         ORDER BY created_at, id"
    )
    .select_as()
    .await?;
    let wrong_exception_rows: Vec<ImmutableExceptionIdentity> = db::query!(
        "SELECT id, verification_report_id, control_total_id, severity, reason_code, owner_explanation FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_archive.batch_id}
         ORDER BY created_at, id"
    )
    .select_as()
    .await?;
    let wrong_member_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_final_archive_members
         WHERE workspace_id = {workspace_id} AND final_archive_batch_id = {wrong_archive.batch_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);

    let admin = create_user("pr32-archive-admin@example.com").await;
    let admin_member_id = str::uuid();
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         VALUES ({admin_member_id}, {workspace_id}, {admin.id}, 'admin')"
    )
    .insert()
    .await?;
    let replacement_bytes = full_fixture_zip();
    let admin_response = app
        .post(format!(
            "/w/{slug}/migration/batches/{root_batch_id}/final-archive-supersession"
        ))
        .acting_as(&admin)
        .json(json!({
            "filename": "replacement-terminal-archive.zip",
            "content_type": "application/zip",
            "content_base64": BASE64.encode(&replacement_bytes),
            "superseded_final_archive_batch_id": wrong_archive.batch_id,
            "idempotency_key": "pr32-admin-supersession-denied",
        }))
        .await;
    admin_response.assert_status(403);
    let admin_direct = supersede_final_archive(
        workspace_id,
        root_batch_id,
        wrong_archive.batch_id,
        &admin,
        WorkspaceRole::Admin,
        "pr32-admin-direct-supersession-denied",
        replacement_bytes.clone(),
    )
    .await;
    assert!(admin_direct.is_err());
    assert_eq!(admin_direct.unwrap_err().status(), laravel::http::StatusCode::FORBIDDEN);

    let accountant = create_user("pr32-archive-accountant@example.com").await;
    let accountant_member_id = str::uuid();
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         VALUES ({accountant_member_id}, {workspace_id}, {accountant.id}, 'accountant')"
    )
    .insert()
    .await?;
    let replacement = supersede_final_archive(
        workspace_id,
        root_batch_id,
        wrong_archive.batch_id,
        &accountant,
        WorkspaceRole::Accountant,
        "pr32-accountant-supersession",
        replacement_bytes.clone(),
    )
    .await?;
    assert_ne!(replacement.batch_id, wrong_archive.batch_id);
    assert_eq!(replacement.status, "verifying");
    assert_eq!(
        replacement.superseded_final_archive_batch_id,
        Some(wrong_archive.batch_id)
    );
    let supersession_id = replacement.supersession_id.expect("supersession id");
    let supersession_event_id = replacement.supersession_event_id.expect("supersession event id");

    let current_archive: Option<Uuid> =
        db::query!("SELECT final_archive_batch_id FROM workspace_migration_states WHERE workspace_id = {workspace_id}")
            .scalar()
            .await?;
    assert_eq!(current_archive, Some(replacement.batch_id));

    #[derive(db::FromRow)]
    struct SupersessionAuditRow {
        root_batch_id: Uuid,
        superseded_final_archive_batch_id: Uuid,
        replacement_final_archive_batch_id: Uuid,
        superseded_artifact_id: Uuid,
        replacement_artifact_id: Uuid,
        superseded_payload_sha256: String,
        replacement_payload_sha256: String,
        failure_verification_report_id: Uuid,
        workspace_state_event_id: Uuid,
        actor_capability: String,
    }
    let audit: SupersessionAuditRow = db::query!(
        "SELECT root_batch_id, superseded_final_archive_batch_id, replacement_final_archive_batch_id,
                superseded_artifact_id, replacement_artifact_id,
                superseded_payload_sha256, replacement_payload_sha256,
                failure_verification_report_id, workspace_state_event_id, actor_capability
         FROM migration_final_archive_supersessions
         WHERE workspace_id = {workspace_id} AND id = {supersession_id}"
    )
    .select_one_as()
    .await?
    .expect("supersession audit row");
    assert_eq!(audit.root_batch_id, root_batch_id);
    assert_eq!(audit.superseded_final_archive_batch_id, wrong_archive.batch_id);
    assert_eq!(audit.replacement_final_archive_batch_id, replacement.batch_id);
    assert_eq!(audit.superseded_artifact_id, wrong_archive.artifact_id);
    assert_eq!(audit.replacement_artifact_id, replacement.artifact_id);
    assert_eq!(audit.superseded_payload_sha256, wrong_archive.payload_sha256);
    assert_eq!(audit.replacement_payload_sha256, replacement.payload_sha256);
    assert_eq!(audit.failure_verification_report_id, failed.verification_report_id);
    assert_eq!(audit.workspace_state_event_id, supersession_event_id);
    assert_eq!(audit.actor_capability, "accountant");

    #[derive(db::FromRow)]
    struct WorkspaceEventRow {
        event_type: String,
        previous_final_archive_batch_id: Option<Uuid>,
        next_final_archive_batch_id: Option<Uuid>,
        metadata: Value,
    }
    let event: WorkspaceEventRow = db::query!(
        "SELECT event_type, previous_final_archive_batch_id, next_final_archive_batch_id, metadata
         FROM workspace_migration_state_events
         WHERE workspace_id = {workspace_id} AND id = {supersession_event_id}"
    )
    .select_one_as()
    .await?
    .expect("supersession workspace event");
    assert_eq!(event.event_type, "terminal_archive_superseded");
    assert_eq!(event.previous_final_archive_batch_id, Some(wrong_archive.batch_id));
    assert_eq!(event.next_final_archive_batch_id, Some(replacement.batch_id));
    assert_eq!(event.metadata["supersession_id"], json!(supersession_id));
    assert_eq!(event.metadata["actor_capability"], json!("accountant"));
    assert_eq!(
        event.metadata["superseded_payload_sha256"],
        json!(wrong_archive.payload_sha256)
    );
    assert_eq!(
        event.metadata["replacement_payload_sha256"],
        json!(replacement.payload_sha256)
    );

    #[derive(db::FromRow)]
    struct ClosedExceptionRow {
        id: Uuid,
        status: String,
        version: i64,
        resolution_evidence_json: Value,
    }
    let closed_exceptions: Vec<ClosedExceptionRow> = db::query!(
        "SELECT id, status, version, resolution_evidence_json
         FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_archive.batch_id}
         ORDER BY created_at, id"
    )
    .select_as()
    .await?;
    assert_eq!(closed_exceptions.len(), wrong_exception_rows.len());
    assert!(!closed_exceptions.is_empty());
    for exception in &closed_exceptions {
        assert_eq!(exception.status, "resolved");
        assert_eq!(exception.version, 2);
        let validated = &exception.resolution_evidence_json["validated_resolution_evidence"];
        assert_eq!(validated["kind"], json!("terminal_archive_supersession"));
        assert_eq!(
            validated["lifecycle_closure"],
            json!("system_terminal_archive_supersession")
        );
        assert_eq!(validated["terminal_archive_supersession_id"], json!(supersession_id));
        assert_eq!(validated["workspace_state_event_id"], json!(supersession_event_id));
        assert_eq!(validated["migration_exception_id"], json!(exception.id));
        assert_eq!(
            validated["failure_verification_report_id"],
            json!(failed.verification_report_id)
        );
        assert_eq!(
            validated["replacement_final_archive_batch_id"],
            json!(replacement.batch_id)
        );
        assert_eq!(validated["actor_capability"], json!("accountant"));
    }
    let resolution_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_exception_resolutions
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_archive.batch_id}
           AND action = 'resolved' AND actor_type = 'system'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(resolution_count, closed_exceptions.len() as i64);
    let valid_closure_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_archive.batch_id}
           AND migration_exception_closure_is_valid(workspace_id, id)"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(valid_closure_count, closed_exceptions.len() as i64);
    #[derive(db::FromRow)]
    struct SystemClosureEvidenceRow {
        migration_exception_id: Uuid,
        validated_evidence: Value,
        actor_user_id: i64,
        signer_capability: String,
        correlation_id: Uuid,
    }
    let system_closure: SystemClosureEvidenceRow = db::query!(
        "SELECT migration_exception_id, evidence_json -> 'validated_resolution_evidence' AS validated_evidence,
                actor_user_id, signer_capability, correlation_id
         FROM migration_exception_resolutions
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_archive.batch_id}
           AND action = 'resolved' AND actor_type = 'system'
         ORDER BY created_at ASC, id ASC LIMIT 1"
    )
    .select_one_as()
    .await?
    .expect("system terminal closure evidence");
    let exact_actor_valid: bool = db::query!(
        "SELECT migration_terminal_archive_supersession_resolution_evidence_is_valid(
             {workspace_id}, {system_closure.migration_exception_id}, {system_closure.validated_evidence},
             {system_closure.actor_user_id}, {system_closure.signer_capability}, {system_closure.correlation_id}
         )"
    )
    .scalar()
    .await?
    .unwrap_or(false);
    assert!(exact_actor_valid);
    let wrong_actor_user_id = system_closure.actor_user_id + 1;
    let wrong_actor_valid: bool = db::query!(
        "SELECT migration_terminal_archive_supersession_resolution_evidence_is_valid(
             {workspace_id}, {system_closure.migration_exception_id}, {system_closure.validated_evidence},
             {wrong_actor_user_id}, {system_closure.signer_capability}, {system_closure.correlation_id}
         )"
    )
    .scalar()
    .await?
    .unwrap_or(true);
    assert!(!wrong_actor_valid);
    let wrong_correlation_id = str::uuid();
    let wrong_correlation_valid: bool = db::query!(
        "SELECT migration_terminal_archive_supersession_resolution_evidence_is_valid(
             {workspace_id}, {system_closure.migration_exception_id}, {system_closure.validated_evidence},
             {system_closure.actor_user_id}, {system_closure.signer_capability}, {wrong_correlation_id}
         )"
    )
    .scalar()
    .await?
    .unwrap_or(true);
    assert!(!wrong_correlation_valid);
    let chain_blocker_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint
         FROM migration_exceptions exceptions
         JOIN migration_batches batches
           ON batches.workspace_id = exceptions.workspace_id AND batches.id = exceptions.batch_id
         WHERE exceptions.workspace_id = {workspace_id}
           AND batches.root_batch_id = {root_batch_id}
           AND exceptions.severity = 'critical'
           AND NOT migration_exception_closure_is_valid(exceptions.workspace_id, exceptions.id)"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(chain_blocker_count, 0);

    let forged_event_id = str::uuid();
    let forged_supersession_id = str::uuid();
    let forged_correlation_id = str::uuid();
    let mut forged_metadata = event.metadata.clone();
    forged_metadata["supersession_id"] = json!(forged_supersession_id);
    db::query!(
        "INSERT INTO workspace_migration_state_events (
             id, workspace_id, workspace_migration_state_id, event_type,
             previous_authoritative_system, next_authoritative_system,
             previous_interaction_mode, next_interaction_mode,
             previous_write_policy, next_write_policy, comparison_epoch,
             previous_cutover_candidate_batch_id, next_cutover_candidate_batch_id,
             previous_final_archive_batch_id, next_final_archive_batch_id,
             previous_cutover_batch_id, next_cutover_batch_id,
             previous_verification_report_id, next_verification_report_id,
             reason, metadata, actor_type, actor_user_id, correlation_id
         )
         SELECT {forged_event_id}, workspace_id, workspace_migration_state_id, event_type,
                previous_authoritative_system, next_authoritative_system,
                previous_interaction_mode, next_interaction_mode,
                previous_write_policy, next_write_policy, comparison_epoch,
                previous_cutover_candidate_batch_id, next_cutover_candidate_batch_id,
                NULL, next_final_archive_batch_id,
                previous_cutover_batch_id, next_cutover_batch_id,
                previous_verification_report_id, next_verification_report_id,
                reason, {forged_metadata}, actor_type, actor_user_id, correlation_id
         FROM workspace_migration_state_events
         WHERE workspace_id = {workspace_id} AND id = {supersession_event_id}"
    )
    .insert()
    .await?;
    let forged_supersession = db::query!(
        "INSERT INTO migration_final_archive_supersessions (
             id, workspace_id, root_batch_id,
             superseded_final_archive_batch_id, replacement_final_archive_batch_id,
             superseded_artifact_id, replacement_artifact_id,
             superseded_payload_sha256, replacement_payload_sha256,
             superseded_canonical_snapshot_sha256, replacement_canonical_snapshot_sha256,
             failure_verification_report_id, failure_verification_report_sha256,
             workspace_state_event_id, idempotency_key, request_sha256,
             actor_type, actor_user_id, actor_capability, correlation_id
         )
         SELECT {forged_supersession_id}, workspace_id, root_batch_id,
                superseded_final_archive_batch_id, replacement_final_archive_batch_id,
                superseded_artifact_id, replacement_artifact_id,
                superseded_payload_sha256, replacement_payload_sha256,
                superseded_canonical_snapshot_sha256, replacement_canonical_snapshot_sha256,
                failure_verification_report_id, failure_verification_report_sha256,
                {forged_event_id}, idempotency_key || '-forged-event', request_sha256,
                actor_type, actor_user_id, actor_capability, {forged_correlation_id}
         FROM migration_final_archive_supersessions
         WHERE workspace_id = {workspace_id} AND id = {supersession_id}"
    )
    .insert()
    .await;
    assert!(forged_supersession.is_err());
    let forged_supersession_error = forged_supersession.unwrap_err().to_string();
    assert!(
        forged_supersession_error.contains("exact workspace-state supersession event evidence")
            || forged_supersession_error.contains("active critical prior failure evidence"),
        "forged supersession evidence must fail closed, got: {forged_supersession_error}"
    );

    let wrong_detail_response = app
        .get(format!("/w/{slug}/migration/batches/{}", wrong_archive.batch_id))
        .acting_as(&user)
        .await;
    wrong_detail_response.assert_status(200);
    let wrong_detail = wrong_detail_response.json();
    let wrong_supersessions = wrong_detail["cutover_evidence"]["final_archive_supersessions"]
        .as_array()
        .expect("wrong archive supersession projection");
    assert_eq!(wrong_supersessions.len(), 1);
    assert_eq!(wrong_supersessions[0]["id"], json!(supersession_id));
    assert_eq!(wrong_supersessions[0]["actor_capability"], json!("accountant"));
    assert_eq!(
        wrong_supersessions[0]["replacement_final_archive_batch_id"],
        json!(replacement.batch_id)
    );
    assert_eq!(
        wrong_detail["workspace_authority"]["final_archive_batch_id"],
        json!(replacement.batch_id)
    );
    let wrong_resolution_projection = wrong_detail["cutover_evidence"]["exception_resolutions"]
        .as_array()
        .expect("wrong archive resolution projection");
    assert_eq!(wrong_resolution_projection.len(), closed_exceptions.len());
    assert!(wrong_resolution_projection.iter().all(|row| {
        row["actor_type"] == json!("system")
            && row["evidence_json"]["validated_resolution_evidence"]["terminal_archive_supersession_id"]
                == json!(supersession_id)
    }));
    let wrong_report_response = app
        .get(format!(
            "/w/{slug}/migration/verification-reports/{}",
            failed.verification_report_id
        ))
        .acting_as(&user)
        .await;
    wrong_report_response.assert_status(200);
    let wrong_report_detail = wrong_report_response.json();
    let wrong_report_exceptions = wrong_report_detail["exceptions"]
        .as_array()
        .expect("wrong report exception drilldown");
    assert_eq!(wrong_report_exceptions.len(), closed_exceptions.len());
    assert!(wrong_report_exceptions.iter().all(|row| {
        row["status"] == json!("resolved")
            && row["version"] == json!(2)
            && row["closure_valid"] == json!(true)
            && row["resolution_evidence"]["validated_resolution_evidence"]["terminal_archive_supersession_id"]
                == json!(supersession_id)
    }));
    let replacement_detail_response = app
        .get(format!("/w/{slug}/migration/batches/{}", replacement.batch_id))
        .acting_as(&user)
        .await;
    replacement_detail_response.assert_status(200);
    let replacement_detail = replacement_detail_response.json();
    assert_eq!(
        replacement_detail["cutover_evidence"]["final_archive_supersessions"][0]["superseded_final_archive_batch_id"],
        json!(wrong_archive.batch_id)
    );
    assert_eq!(
        replacement_detail["workspace_authority"]["final_archive_batch_id"],
        json!(replacement.batch_id)
    );

    let replay_response = app
        .post(format!(
            "/w/{slug}/migration/batches/{root_batch_id}/final-archive-supersession"
        ))
        .acting_as(&user)
        .json(json!({
            "filename": "replacement-terminal-archive.zip",
            "content_type": "application/zip",
            "content_base64": BASE64.encode(&replacement_bytes),
            "superseded_final_archive_batch_id": wrong_archive.batch_id,
            "idempotency_key": "pr32-accountant-supersession",
        }))
        .await;
    replay_response.assert_status(200);
    let replay = replay_response.json();
    let replay = &replay["final_archive_supersession"];
    assert_eq!(replay["idempotent_replay"], json!(true));
    assert_eq!(replay["batch_id"], json!(replacement.batch_id));
    assert_eq!(replay["supersession_id"], json!(supersession_id));
    assert_eq!(
        replay["superseded_final_archive_batch_id"],
        json!(wrong_archive.batch_id)
    );

    let conflicting_replay = supersede_final_archive(
        workspace_id,
        root_batch_id,
        wrong_archive.batch_id,
        &user,
        WorkspaceRole::Owner,
        "pr32-accountant-supersession",
        parallel_fixture_zip("125.00000000", "conflicting replacement"),
    )
    .await;
    assert!(conflicting_replay.is_err());
    assert_eq!(
        conflicting_replay.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );
    let stale_supersession = supersede_final_archive(
        workspace_id,
        root_batch_id,
        wrong_archive.batch_id,
        &user,
        WorkspaceRole::Owner,
        "pr32-stale-supersession",
        replacement_bytes.clone(),
    )
    .await;
    assert!(stale_supersession.is_err());
    assert_eq!(
        stale_supersession.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );

    let preserved_artifact_rows: Vec<(Uuid, String)> = db::query!(
        "SELECT id, payload_sha256 FROM migration_source_artifacts
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_archive.batch_id}
         ORDER BY created_at, id"
    )
    .select_as()
    .await?;
    let preserved_report_rows: Vec<(Uuid, String, String)> = db::query!(
        "SELECT id, report_sha256, overall_result FROM migration_verification_reports
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_archive.batch_id}
         ORDER BY created_at, id"
    )
    .select_as()
    .await?;
    let preserved_exception_rows: Vec<ImmutableExceptionIdentity> = db::query!(
        "SELECT id, verification_report_id, control_total_id, severity, reason_code, owner_explanation FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_archive.batch_id}
         ORDER BY created_at, id"
    )
    .select_as()
    .await?;
    let preserved_member_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_final_archive_members
         WHERE workspace_id = {workspace_id} AND final_archive_batch_id = {wrong_archive.batch_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(preserved_artifact_rows, wrong_artifact_rows);
    assert_eq!(preserved_report_rows, wrong_report_rows);
    assert_eq!(preserved_exception_rows, wrong_exception_rows);
    assert_eq!(preserved_member_count, wrong_member_count);

    let replacement_verification =
        verify_final(workspace_id, replacement.batch_id, &user, "pr32-replacement-verify").await?;
    assert_eq!(replacement_verification.overall_result, "passed");
    assert_eq!(replacement_verification.batch_status, "verified");
    assert_eq!(replacement_verification.exception_count, 0);

    let superseded_exact_replay =
        verify_final(workspace_id, wrong_archive.batch_id, &user, "pr32-wrong-verify").await?;
    assert!(superseded_exact_replay.idempotent_replay);
    assert_eq!(
        superseded_exact_replay.verification_report_id,
        failed.verification_report_id
    );
    let superseded_reverify = verify_final(
        workspace_id,
        wrong_archive.batch_id,
        &user,
        "pr32-superseded-wrong-reverify",
    )
    .await;
    assert!(superseded_reverify.is_err());
    assert_eq!(
        superseded_reverify.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );
    let wrong_report_count_after_reverify: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_verification_reports
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_archive.batch_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(wrong_report_count_after_reverify, preserved_report_rows.len() as i64);

    let verified_replacement_attempt = supersede_final_archive(
        workspace_id,
        root_batch_id,
        replacement.batch_id,
        &user,
        WorkspaceRole::Owner,
        "pr32-verified-supersession-denied",
        replacement_bytes,
    )
    .await;
    assert!(verified_replacement_attempt.is_err());
    assert_eq!(
        verified_replacement_attempt.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );

    Box::pin(complete_terminal_recovery_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        replacement.batch_id,
        replacement.artifact_id,
        replacement.payload_sha256.clone(),
        replacement.canonical_snapshot_sha256.clone(),
        replacement.member_count,
        replacement_verification.verification_report_id,
        &user,
        "pr32-recovery",
    ))
    .await?;
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr32_supersession_stale_cutover_signoffs_do_not_satisfy_replacement_readiness(
    app: Application,
) -> laravel::Result<()> {
    let slug = "pr32-stale-signoffs";
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, slug).await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;
    let cutover = start_cutover(workspace_id, root_batch_id, &user, "pr32-stale-signoffs-start").await?;
    let wrong_archive = import_final_archive(
        workspace_id,
        root_batch_id,
        &user,
        "pr32-stale-signoffs-wrong-archive",
        parallel_fixture_without_bank(),
    )
    .await?;
    let failed = verify_final(
        workspace_id,
        wrong_archive.batch_id,
        &user,
        "pr32-stale-signoffs-wrong-verify",
    )
    .await?;
    assert_eq!(failed.overall_result, "failed");

    db::query!(
        "ALTER TABLE migration_cutover_attestations
         DISABLE TRIGGER migration_cutover_attestations_validate_scope"
    )
    .statement()
    .await?;
    let mut historical_ids = Vec::new();
    let legacy_tax_evidence = json!({"legacy_unbound_signoff": true});
    let legacy_tax_unbound_id = insert_historical_cutover_attestation(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "stale-legacy-tax-unbound",
        "tax_bir_currency_signoff",
        legacy_tax_evidence.clone(),
        None,
        None,
    )
    .await?;
    historical_ids.push(legacy_tax_unbound_id);
    historical_ids.push(
        insert_historical_cutover_attestation(
            workspace_id,
            cutover.cutover_batch_id,
            &user,
            "stale-misbound-tax-artifact",
            "tax_bir_currency_signoff",
            json!({"archive_payload_sha256": wrong_archive.payload_sha256}),
            Some(wrong_archive.artifact_id),
            None,
        )
        .await?,
    );
    historical_ids.push(
        insert_historical_cutover_attestation(
            workspace_id,
            cutover.cutover_batch_id,
            &user,
            "stale-legacy-recon-unbound",
            "bank_reconciliation_report_only_signoff",
            json!({"legacy_unbound_signoff": true}),
            None,
            None,
        )
        .await?,
    );
    historical_ids.push(
        insert_historical_cutover_attestation(
            workspace_id,
            cutover.cutover_batch_id,
            &user,
            "stale-misbound-cutoff",
            "cutoff_no_quickbooks_writes",
            json!({
                "archive_payload_sha256": wrong_archive.payload_sha256,
                "cutoff_at": "2026-11-30T23:59:59+08:00",
            }),
            Some(wrong_archive.artifact_id),
            Some(failed.verification_report_id),
        )
        .await?,
    );
    db::query!(
        "ALTER TABLE migration_cutover_attestations
         ENABLE TRIGGER migration_cutover_attestations_validate_scope"
    )
    .statement()
    .await?;
    historical_ids.sort();
    let preserved_attestation_rows: Vec<(Uuid, Value, Option<Uuid>, Option<Uuid>)> = db::query!(
        "SELECT id, evidence_json, bound_artifact_id, bound_verification_report_id
         FROM migration_cutover_attestations
         WHERE workspace_id = {workspace_id} AND batch_id = {cutover.cutover_batch_id}
         ORDER BY id"
    )
    .select_as()
    .await?;
    assert_eq!(preserved_attestation_rows.len(), historical_ids.len());

    let replacement = supersede_final_archive(
        workspace_id,
        root_batch_id,
        wrong_archive.batch_id,
        &user,
        WorkspaceRole::Owner,
        "pr32-stale-signoffs-supersession",
        full_fixture_zip(),
    )
    .await?;
    let replacement_verification = verify_final(
        workspace_id,
        replacement.batch_id,
        &user,
        "pr32-stale-signoffs-replacement-verify",
    )
    .await?;
    assert_eq!(replacement_verification.overall_result, "passed");

    let direct_stale_binding = insert_historical_cutover_attestation(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "stale-direct-trigger-rejected",
        "tax_bir_currency_signoff",
        json!({"archive_payload_sha256": wrong_archive.payload_sha256}),
        Some(wrong_archive.artifact_id),
        Some(replacement_verification.verification_report_id),
    )
    .await;
    assert!(direct_stale_binding.is_err());
    let direct_stale_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_cutover_attestations
         WHERE workspace_id = {workspace_id} AND idempotency_key = 'stale-direct-trigger-rejected'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(direct_stale_count, 0);

    let stale_exact_replay = attest_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "stale-legacy-tax-unbound",
        "tax_bir_currency_signoff",
        "historical tax_bir_currency_signoff evidence",
        legacy_tax_evidence,
        None,
        None,
    )
    .await?;
    assert!(stale_exact_replay.idempotent_replay);
    assert_eq!(stale_exact_replay.attestation_id, legacy_tax_unbound_id);

    let stale_readiness = verify_final(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "pr32-stale-signoffs-readiness",
    )
    .await?;
    assert_eq!(stale_readiness.overall_result, "unresolved");
    for (subject_key, expected_historical_count) in [
        ("cutoff_no_quickbooks_writes_attestation", 1_i64),
        ("tax_bir_currency_signoff", 2_i64),
        ("bank_reconciliation_report_only_signoff", 1_i64),
    ] {
        let control: Option<Value> = db::query!(
            "SELECT tolerance_policy_json FROM migration_control_totals
             WHERE workspace_id = {workspace_id}
               AND verification_report_id = {stale_readiness.verification_report_id}
               AND subject_key = {subject_key} LIMIT 1"
        )
        .select_one_as()
        .await?;
        let detail = control
            .as_ref()
            .and_then(|control| control.get("detail"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        assert_eq!(detail["exact_scope_attestation_count"], json!(0));
        assert_eq!(detail["attestation_count"], json!(0));
        assert_eq!(detail["historical_attestation_count"], json!(expected_historical_count));
        assert_eq!(
            detail["stale_or_misbound_attestation_count"],
            json!(expected_historical_count)
        );
        assert_eq!(
            detail["required_exact_scope"]["final_archive_batch_id"],
            json!(replacement.batch_id)
        );
        assert_eq!(
            detail["required_exact_scope"]["bound_artifact_id"],
            json!(replacement.artifact_id)
        );
        assert_eq!(
            detail["required_exact_scope"]["archive_payload_sha256"],
            json!(replacement.payload_sha256)
        );
        assert_eq!(
            detail["required_exact_scope"]["bound_verification_report_id"],
            json!(replacement_verification.verification_report_id)
        );
    }
    let stale_commit_response = app
        .post(format!(
            "/w/{slug}/migration/batches/{}/cutover-commit",
            cutover.cutover_batch_id
        ))
        .acting_as(&user)
        .json(json!({
            "nonce": "pr32-stale-signoffs-commit-nonce",
            "final_verification_report_id": stale_readiness.verification_report_id,
        }))
        .await;
    stale_commit_response.assert_status(409);

    let missing_binding = attest_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "pr32-stale-signoffs-missing-binding",
        "tax_bir_currency_signoff",
        "missing exact binding",
        json!({"archive_payload_sha256": replacement.payload_sha256}),
        None,
        None,
    )
    .await;
    assert!(missing_binding.is_err());
    assert_eq!(
        missing_binding.unwrap_err().status(),
        laravel::http::StatusCode::UNPROCESSABLE_ENTITY
    );
    let stale_archive_binding = attest_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "pr32-stale-signoffs-stale-artifact-binding",
        "tax_bir_currency_signoff",
        "stale archive binding",
        json!({"archive_payload_sha256": wrong_archive.payload_sha256}),
        Some(wrong_archive.artifact_id),
        Some(replacement_verification.verification_report_id),
    )
    .await;
    assert!(stale_archive_binding.is_err());
    assert_eq!(
        stale_archive_binding.unwrap_err().status(),
        laravel::http::StatusCode::UNPROCESSABLE_ENTITY
    );
    let missing_payload_hash = attest_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "pr32-stale-signoffs-missing-payload-hash",
        "cutoff_no_quickbooks_writes",
        "missing exact payload hash",
        json!({"cutoff_at": "2026-11-30T23:59:59+08:00"}),
        Some(replacement.artifact_id),
        Some(replacement_verification.verification_report_id),
    )
    .await;
    assert!(missing_payload_hash.is_err());
    assert_eq!(
        missing_payload_hash.unwrap_err().status(),
        laravel::http::StatusCode::UNPROCESSABLE_ENTITY
    );
    let missing_cutoff_date = attest_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "pr32-stale-signoffs-missing-cutoff-date",
        "cutoff_no_quickbooks_writes",
        "missing cutoff date",
        json!({"archive_payload_sha256": replacement.payload_sha256}),
        Some(replacement.artifact_id),
        Some(replacement_verification.verification_report_id),
    )
    .await;
    assert!(missing_cutoff_date.is_err());
    assert_eq!(
        missing_cutoff_date.unwrap_err().status(),
        laravel::http::StatusCode::UNPROCESSABLE_ENTITY
    );

    let exact_tax_evidence = json!({
        "archive_payload_sha256": replacement.payload_sha256,
        "tax_bir_currency": "reviewed_exact_evidence",
    });
    let exact_tax = attest_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "pr32-stale-signoffs-exact-tax",
        "tax_bir_currency_signoff",
        "I explicitly sign off the exact replacement archive tax, BIR, and currency treatment.",
        exact_tax_evidence.clone(),
        Some(replacement.artifact_id),
        Some(replacement_verification.verification_report_id),
    )
    .await?;
    assert!(!exact_tax.idempotent_replay);
    let exact_tax_replay = attest_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "pr32-stale-signoffs-exact-tax",
        "tax_bir_currency_signoff",
        "I explicitly sign off the exact replacement archive tax, BIR, and currency treatment.",
        exact_tax_evidence,
        Some(replacement.artifact_id),
        Some(replacement_verification.verification_report_id),
    )
    .await?;
    assert!(exact_tax_replay.idempotent_replay);
    assert_eq!(exact_tax_replay.attestation_id, exact_tax.attestation_id);
    let conflicting_tax_replay = attest_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "pr32-stale-signoffs-exact-tax",
        "tax_bir_currency_signoff",
        "conflicting statement",
        json!({"archive_payload_sha256": replacement.payload_sha256}),
        Some(replacement.artifact_id),
        Some(replacement_verification.verification_report_id),
    )
    .await;
    assert!(conflicting_tax_replay.is_err());
    assert_eq!(
        conflicting_tax_replay.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );

    Box::pin(complete_terminal_recovery_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        replacement.batch_id,
        replacement.artifact_id,
        replacement.payload_sha256.clone(),
        replacement.canonical_snapshot_sha256.clone(),
        replacement.member_count,
        replacement_verification.verification_report_id,
        &user,
        "pr32-stale-signoffs-fresh",
    ))
    .await?;

    let preserved_after_commit: Vec<(Uuid, Value, Option<Uuid>, Option<Uuid>)> = db::query!(
        "SELECT id, evidence_json, bound_artifact_id, bound_verification_report_id
         FROM migration_cutover_attestations
         WHERE workspace_id = {workspace_id} AND batch_id = {cutover.cutover_batch_id}
           AND idempotency_key IN (
               'stale-legacy-tax-unbound', 'stale-misbound-tax-artifact',
               'stale-legacy-recon-unbound', 'stale-misbound-cutoff'
           )
         ORDER BY id"
    )
    .select_as()
    .await?;
    assert_eq!(preserved_after_commit, preserved_attestation_rows);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr32_concurrent_terminal_archive_supersessions_are_serialized(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "pr32-concurrent-supersession").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;
    start_cutover(workspace_id, root_batch_id, &user, "pr32-concurrent-start").await?;
    let wrong_archive = import_final_archive(
        workspace_id,
        root_batch_id,
        &user,
        "pr32-concurrent-wrong-archive",
        parallel_fixture_without_bank(),
    )
    .await?;
    let failed = verify_final(
        workspace_id,
        wrong_archive.batch_id,
        &user,
        "pr32-concurrent-wrong-verify",
    )
    .await?;
    assert_eq!(failed.overall_result, "failed");

    let first = supersede_final_archive(
        workspace_id,
        root_batch_id,
        wrong_archive.batch_id,
        &user,
        WorkspaceRole::Owner,
        "pr32-concurrent-first",
        full_fixture_zip(),
    );
    let second = supersede_final_archive(
        workspace_id,
        root_batch_id,
        wrong_archive.batch_id,
        &user,
        WorkspaceRole::Owner,
        "pr32-concurrent-second",
        full_fixture_zip(),
    );
    let (first, second) = tokio::join!(first, second);
    let (success, failure) = match (first, second) {
        (Ok(success), Err(failure)) | (Err(failure), Ok(success)) => (success, failure),
        _ => return Err(laravel::Error::msg("exactly one concurrent supersession must succeed")),
    };
    assert_eq!(failure.status(), laravel::http::StatusCode::CONFLICT);
    let current_archive: Option<Uuid> =
        db::query!("SELECT final_archive_batch_id FROM workspace_migration_states WHERE workspace_id = {workspace_id}")
            .scalar()
            .await?;
    assert_eq!(current_archive, Some(success.batch_id));
    let supersession_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_final_archive_supersessions WHERE workspace_id = {workspace_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(supersession_count, 1);
    let final_archive_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_batches
         WHERE workspace_id = {workspace_id} AND root_batch_id = {root_batch_id} AND batch_kind = 'final_archive'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(final_archive_count, 2);
    let wrong_exception_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_archive.batch_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    let valid_closure_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_archive.batch_id}
           AND status = 'resolved' AND migration_exception_closure_is_valid(workspace_id, id)"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert!(wrong_exception_count > 0);
    assert_eq!(valid_closure_count, wrong_exception_count);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr32_failed_replacement_terminal_archive_can_be_superseded_again(app: Application) -> laravel::Result<()> {
    let slug = "pr32-archive-recovery-chain";
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, slug).await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;
    start_cutover(workspace_id, root_batch_id, &user, "pr32-chain-start").await?;

    let wrong_archive = import_final_archive(
        workspace_id,
        root_batch_id,
        &user,
        "pr32-chain-wrong-archive",
        parallel_fixture_without_bank(),
    )
    .await?;
    let wrong_verification =
        verify_final(workspace_id, wrong_archive.batch_id, &user, "pr32-chain-wrong-verify").await?;
    assert_eq!(wrong_verification.overall_result, "failed");

    let accountant = create_user("pr32-chain-accountant@example.com").await;
    let accountant_member_id = str::uuid();
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         VALUES ({accountant_member_id}, {workspace_id}, {accountant.id}, 'accountant')"
    )
    .insert()
    .await?;
    let altered_journal = journal_csv().replacen("Opening", "Incorrect opening", 1);
    let wrong_replacement_bytes = zip_files(vec![
        ("Journal.csv", altered_journal.as_bytes().to_vec()),
        ("Accounts.csv", accounts_csv().as_bytes().to_vec()),
    ]);
    let wrong_replacement = supersede_final_archive(
        workspace_id,
        root_batch_id,
        wrong_archive.batch_id,
        &accountant,
        WorkspaceRole::Accountant,
        "pr32-chain-first-supersession",
        wrong_replacement_bytes,
    )
    .await?;
    let wrong_replacement_verification = verify_final(
        workspace_id,
        wrong_replacement.batch_id,
        &user,
        "pr32-chain-wrong-replacement-verify",
    )
    .await?;
    assert_eq!(wrong_replacement_verification.overall_result, "failed");
    assert!(wrong_replacement_verification.exception_count > 0);

    let mut prior_closure_evidence: Value = db::query!(
        "SELECT evidence_json FROM migration_exception_resolutions
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_archive.batch_id}
           AND action = 'resolved' AND actor_type = 'system'
         ORDER BY created_at ASC, id ASC LIMIT 1"
    )
    .scalar()
    .await?
    .expect("prior terminal archive closure evidence");
    prior_closure_evidence["reason"] = json!("forged terminal archive closure");
    #[derive(db::FromRow)]
    struct ActiveReplacementExceptionRow {
        id: Uuid,
        batch_id: Uuid,
        status: String,
        version: i64,
    }
    let active_replacement_exception: ActiveReplacementExceptionRow = db::query!(
        "SELECT id, batch_id, status, version FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_replacement.batch_id}
           AND severity = 'critical' AND status IN ('open', 'acknowledged')
         ORDER BY created_at ASC, id ASC LIMIT 1"
    )
    .select_one_as()
    .await?
    .expect("active wrong-replacement critical exception");
    let forged_resolution_id = str::uuid();
    let forged_resolution_key = format!("pr32-forged-closure-{}", str::uuid());
    let forged_resolution_hash = "0000000000000000000000000000000000000000000000000000000000000000";
    let forged_resolution_correlation_id = str::uuid();
    let forged_closure = db::query!(
        "INSERT INTO migration_exception_resolutions (
             id, workspace_id, migration_exception_id, batch_id, action, previous_status, next_status,
             exact_exception_version, reason, evidence_json, idempotency_key, request_sha256,
             actor_type, actor_user_id, signer_capability, correlation_id
         ) VALUES (
             {forged_resolution_id}, {workspace_id}, {active_replacement_exception.id}, {active_replacement_exception.batch_id},
             'resolved', {active_replacement_exception.status}, 'resolved', {active_replacement_exception.version},
             'forged terminal archive closure', {prior_closure_evidence}, {forged_resolution_key}, {forged_resolution_hash},
             'system', {user.id}, 'owner', {forged_resolution_correlation_id}
         )"
    )
    .insert()
    .await;
    assert!(forged_closure.is_err());
    assert!(
        forged_closure
            .unwrap_err()
            .to_string()
            .contains("terminal archive supersession closure must bind exact causal immutable replacement evidence"),
        "unbound copied closure evidence must fail closed"
    );
    let pre_second_supersession_blockers: i64 = db::query!(
        "SELECT COUNT(*)::bigint
         FROM migration_exceptions exceptions
         JOIN migration_batches batches
           ON batches.workspace_id = exceptions.workspace_id AND batches.id = exceptions.batch_id
         WHERE exceptions.workspace_id = {workspace_id}
           AND batches.root_batch_id = {root_batch_id}
           AND exceptions.severity = 'critical'
           AND NOT migration_exception_closure_is_valid(exceptions.workspace_id, exceptions.id)"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    let active_middle_exception_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_replacement.batch_id}
           AND severity = 'critical' AND status IN ('open', 'acknowledged')"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert!(active_middle_exception_count > 0);
    assert_eq!(pre_second_supersession_blockers, active_middle_exception_count);

    let correct_replacement = supersede_final_archive(
        workspace_id,
        root_batch_id,
        wrong_replacement.batch_id,
        &user,
        WorkspaceRole::Owner,
        "pr32-chain-second-supersession",
        full_fixture_zip(),
    )
    .await?;
    assert_eq!(
        correct_replacement.superseded_final_archive_batch_id,
        Some(wrong_replacement.batch_id)
    );
    let current_archive: Option<Uuid> =
        db::query!("SELECT final_archive_batch_id FROM workspace_migration_states WHERE workspace_id = {workspace_id}")
            .scalar()
            .await?;
    assert_eq!(current_archive, Some(correct_replacement.batch_id));

    let chain_rows: Vec<(Uuid, Uuid, String)> = db::query!(
        "SELECT superseded_final_archive_batch_id, replacement_final_archive_batch_id, actor_capability
         FROM migration_final_archive_supersessions
         WHERE workspace_id = {workspace_id}
         ORDER BY created_at ASC, id ASC"
    )
    .select_as()
    .await?;
    let mut actual_chain_rows = chain_rows;
    actual_chain_rows.sort();
    let mut expected_chain_rows = vec![
        (
            wrong_archive.batch_id,
            wrong_replacement.batch_id,
            "accountant".to_string(),
        ),
        (
            wrong_replacement.batch_id,
            correct_replacement.batch_id,
            "owner".to_string(),
        ),
    ];
    expected_chain_rows.sort();
    assert_eq!(actual_chain_rows, expected_chain_rows);

    let middle_detail_response = app
        .get(format!("/w/{slug}/migration/batches/{}", wrong_replacement.batch_id))
        .acting_as(&user)
        .await;
    middle_detail_response.assert_status(200);
    let middle_detail = middle_detail_response.json();
    let projected_chain = middle_detail["cutover_evidence"]["final_archive_supersessions"]
        .as_array()
        .expect("middle archive supersession chain projection");
    assert_eq!(projected_chain.len(), 2);
    assert!(projected_chain.iter().any(|row| {
        row["superseded_final_archive_batch_id"] == json!(wrong_archive.batch_id)
            && row["replacement_final_archive_batch_id"] == json!(wrong_replacement.batch_id)
    }));
    assert!(projected_chain.iter().any(|row| {
        row["superseded_final_archive_batch_id"] == json!(wrong_replacement.batch_id)
            && row["replacement_final_archive_batch_id"] == json!(correct_replacement.batch_id)
    }));

    let correct_verification = verify_final(
        workspace_id,
        correct_replacement.batch_id,
        &user,
        "pr32-chain-correct-verify",
    )
    .await?;
    assert_eq!(correct_verification.overall_result, "passed");
    assert_eq!(correct_verification.batch_status, "verified");
    let final_chain_blockers: i64 = db::query!(
        "SELECT COUNT(*)::bigint
         FROM migration_exceptions exceptions
         JOIN migration_batches batches
           ON batches.workspace_id = exceptions.workspace_id AND batches.id = exceptions.batch_id
         WHERE exceptions.workspace_id = {workspace_id}
           AND batches.root_batch_id = {root_batch_id}
           AND exceptions.severity = 'critical'
           AND NOT migration_exception_closure_is_valid(exceptions.workspace_id, exceptions.id)"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(final_chain_blockers, 0);
    let middle_closure_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {wrong_replacement.batch_id}
           AND status = 'resolved'
           AND migration_exception_closure_is_valid(workspace_id, id)"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(middle_closure_count, active_middle_exception_count);
    Ok(())
}

async fn resolve_exception(
    workspace_id: Uuid,
    exception_id: Uuid,
    user: &User,
    action: &str,
    version: i64,
    key: &str,
) -> laravel::Result<app::migration::cutover::ExceptionResolutionResult> {
    let input = ExceptionResolutionInput {
        workspace_id,
        migration_exception_id: exception_id,
        actor_user_id: user.id as i64,
        action: action.to_string(),
        exact_exception_version: version,
        reason: format!("{action} exact comparison evidence"),
        evidence_json: json!({"exception_resolution_surface_test": true}),
        idempotency_key: key.to_string(),
    };
    resolve_exception_with_evidence(workspace_id, user, input).await
}

async fn resolve_exception_with_evidence(
    workspace_id: Uuid,
    user: &User,
    input: ExceptionResolutionInput,
) -> laravel::Result<app::migration::cutover::ExceptionResolutionResult> {
    with_workspace_context(
        workspace_id,
        Some(user.id as i64),
        WorkspaceRole::Owner,
        async move |_ctx| MigrationCutoverService::resolve_exception(input).await,
    )
    .await
}

async fn unresolved_exception_for_comparison(workspace_id: Uuid, comparison_id: Uuid) -> laravel::Result<(Uuid, i64)> {
    db::query!(
        "SELECT exceptions.id, exceptions.version
         FROM migration_parallel_comparison_exceptions links
         JOIN migration_exceptions exceptions
           ON exceptions.workspace_id = links.workspace_id AND exceptions.id = links.migration_exception_id
         WHERE links.workspace_id = {workspace_id}
           AND links.comparison_id = {comparison_id}
           AND exceptions.reason_code = 'parallel_comparison_unresolved'
         ORDER BY exceptions.created_at, exceptions.id LIMIT 1"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("unresolved comparison exception missing"))
}

async fn resolve_exception_with_comparison_evidence(
    workspace_id: Uuid,
    user: &User,
    exception_id: Uuid,
    exception_version: i64,
    comparison_id: Uuid,
    reason: &str,
    idempotency_key: &str,
) -> laravel::Result<()> {
    let comparison_hash: String = db::query!(
        "SELECT canonical_comparison_sha256 FROM migration_parallel_run_comparisons
         WHERE workspace_id = {workspace_id} AND id = {comparison_id}"
    )
    .scalar()
    .await?
    .expect("comparison hash");
    resolve_exception_with_evidence(
        workspace_id,
        user,
        ExceptionResolutionInput {
            workspace_id,
            migration_exception_id: exception_id,
            actor_user_id: user.id as i64,
            action: "resolved".to_string(),
            exact_exception_version: exception_version,
            reason: reason.to_string(),
            evidence_json: json!({
                "resolution_evidence": {
                    "parallel_comparison_id": comparison_id,
                    "canonical_comparison_sha256": comparison_hash,
                }
            }),
            idempotency_key: idempotency_key.to_string(),
        },
    )
    .await
    .map(|_| ())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_parallel_drift_acknowledgment_is_visibility_only_but_exact_acceptance_closes_q4(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "pr31-drift-ack").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    seed_elapsed_shadow_activation_for_nov_2026(workspace_id, root_batch_id, &user).await?;
    for (index, start, end) in [(1, 1, 7), (2, 8, 14), (3, 15, 21), (4, 22, 28)] {
        let import = import_delta(
            workspace_id,
            root_batch_id,
            &user,
            &format!("drift-ack-weekly-{index}"),
            parallel_fixture_zip("100.12345678", "Customer deposit"),
            nov(start),
            nov(end),
            Some("drift-ack-weekly"),
        )
        .await?;
        let comparison = compare(workspace_id, import.batch_id, &user).await?;
        assert_eq!(comparison.drift_classification, "none");
    }
    let monthly = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "drift-ack-monthly",
        parallel_fixture_zip_with_bank(empty_bank_csv()),
        nov(1),
        nov(30),
        Some("drift-ack-monthly"),
    )
    .await?;
    let drift_comparison = compare(workspace_id, monthly.batch_id, &user).await?;
    assert_eq!(drift_comparison.drift_classification, "source_change");
    let exception_rows: Vec<(Uuid, i64, String)> = db::query!(
        "SELECT exceptions.id, exceptions.version, exceptions.status
         FROM migration_parallel_comparison_exceptions links
         JOIN migration_exceptions exceptions
           ON exceptions.workspace_id = links.workspace_id AND exceptions.id = links.migration_exception_id
         WHERE links.workspace_id = {workspace_id} AND links.comparison_id = {drift_comparison.comparison_id}
         ORDER BY exceptions.created_at, exceptions.id"
    )
    .select_as()
    .await?;
    assert!(exception_rows.len() >= 2);

    let drift_hash: String = db::query!(
        "SELECT canonical_comparison_sha256 FROM migration_parallel_run_comparisons
         WHERE workspace_id = {workspace_id} AND id = {drift_comparison.comparison_id}"
    )
    .scalar()
    .await?
    .expect("drift comparison hash");
    let detail = app
        .get(format!(
            "/w/pr31-drift-ack/migration/parallel-comparisons/{}",
            drift_comparison.comparison_id
        ))
        .acting_as(&user)
        .await;
    detail.assert_status(200);
    let detail_json = detail.json();
    let detail_comparison = &detail_json["parallel_comparison"];
    assert_eq!(detail_comparison["root_batch_id"], json!(root_batch_id));
    assert_eq!(detail_comparison["delta_batch_id"], json!(monthly.batch_id));
    assert_eq!(detail_comparison["canonical_comparison_sha256"], json!(drift_hash));
    assert!(
        detail_comparison["root_chain_sequence"]
            .as_i64()
            .is_some_and(|sequence| sequence > 0)
    );
    let projected_exceptions = detail_comparison["exceptions"]
        .as_array()
        .expect("comparison detail exceptions");
    assert!(projected_exceptions.len() >= 2);
    let first_exception_id = exception_rows[0].0;
    let projected_first = projected_exceptions
        .iter()
        .find(|exception| exception["id"] == json!(first_exception_id))
        .expect("original comparison exception projection")
        .clone();
    assert_eq!(projected_first["batch_id"], json!(monthly.batch_id));
    assert_eq!(projected_first["root_batch_id"], json!(root_batch_id));
    assert!(projected_first["verification_report_id"].is_null());
    assert!(projected_first["linked_exact_evidence"]["verification_report"].is_null());
    assert_eq!(projected_first["version"], json!(exception_rows[0].1));
    assert!(projected_first["resolution_evidence"].is_null());
    let linked_comparisons = projected_first["linked_exact_evidence"]["parallel_comparisons"]
        .as_array()
        .expect("linked exact comparison evidence");
    assert!(linked_comparisons.iter().any(|comparison| {
        comparison["comparison_id"] == json!(drift_comparison.comparison_id)
            && comparison["canonical_comparison_sha256"] == json!(drift_hash)
            && comparison["root_chain_sequence"]
                .as_i64()
                .is_some_and(|sequence| sequence > 0)
    }));
    assert_eq!(projected_first["acceptance_eligibility"]["eligible"], json!(true));
    assert_eq!(projected_first["acceptance_eligibility"]["blocking_reasons"], json!([]));
    assert!(linked_comparisons.iter().any(|comparison| {
        comparison["comparison_id"] == json!(drift_comparison.comparison_id)
            && comparison["acceptance_evidence_eligible"] == json!(true)
            && comparison["coverage_object_families_complete"] == json!(true)
            && comparison["coverage_watermark_complete"] == json!(true)
    }));

    let projected_ack_version = projected_first["version"]
        .as_i64()
        .expect("projected original exception version");
    let http_ack = app
        .post(format!(
            "/w/pr31-drift-ack/migration/exceptions/{first_exception_id}/resolutions"
        ))
        .acting_as(&user)
        .json(json!({
            "action": "acknowledged",
            "exact_exception_version": projected_ack_version,
            "reason": "acknowledge original comparison exception using projected exact version",
            "evidence_json": {},
            "idempotency_key": "drift-ack-0"
        }))
        .await;
    http_ack.assert_status(201);
    assert_eq!(
        http_ack.json()["exception_resolution"]["next_status"],
        json!("acknowledged")
    );

    let cutover = start_cutover(workspace_id, root_batch_id, &user, "drift-ack-start").await?;
    for (index, (exception_id, version, _)) in exception_rows.iter().enumerate() {
        if index == 0 {
            continue;
        }
        let resolution = resolve_exception(
            workspace_id,
            *exception_id,
            &user,
            "acknowledged",
            *version,
            &format!("drift-ack-{index}"),
        )
        .await?;
        assert_eq!(resolution.next_status, "acknowledged");
    }
    let (first_exception_id, first_version, _) = exception_rows[0];
    let evidenceless_resolution = resolve_exception_with_evidence(
        workspace_id,
        &user,
        ExceptionResolutionInput {
            workspace_id,
            migration_exception_id: first_exception_id,
            actor_user_id: user.id as i64,
            action: "resolved".to_string(),
            exact_exception_version: first_version + 1,
            reason: "resolution without exact proof must fail".to_string(),
            evidence_json: json!({"unproven_resolution": true}),
            idempotency_key: "drift-resolve-without-proof".to_string(),
        },
    )
    .await;
    assert!(evidenceless_resolution.is_err());
    assert_eq!(
        evidenceless_resolution.unwrap_err().status(),
        laravel::http::StatusCode::UNPROCESSABLE_ENTITY
    );

    let acknowledged_readiness = verify_final(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "drift-ack-readiness-acknowledged",
    )
    .await?;
    assert_eq!(acknowledged_readiness.overall_result, "unresolved");
    let q4_after_ack: Option<Value> = db::query!(
        "SELECT tolerance_policy_json FROM migration_control_totals
         WHERE workspace_id = {workspace_id} AND verification_report_id = {acknowledged_readiness.verification_report_id}
           AND subject_key = 'q4_parallel_proof' LIMIT 1"
    )
    .scalar()
    .await?;
    let q4_after_ack = q4_after_ack.expect("q4 control");
    assert_eq!(q4_after_ack["passed"], Value::Bool(false));
    assert_eq!(q4_after_ack["detail"]["full_calendar_month_comparison_id"], Value::Null);

    for (index, (exception_id, _, _)) in exception_rows.iter().enumerate() {
        if index == 0 {
            let refreshed_detail = app
                .get(format!(
                    "/w/pr31-drift-ack/migration/parallel-comparisons/{}",
                    drift_comparison.comparison_id
                ))
                .acting_as(&user)
                .await;
            refreshed_detail.assert_status(200);
            let refreshed = refreshed_detail.json()["parallel_comparison"]["exceptions"]
                .as_array()
                .expect("refreshed comparison exceptions")
                .iter()
                .find(|exception| exception["id"] == json!(*exception_id))
                .expect("refreshed original exception")
                .clone();
            let current_version = refreshed["version"]
                .as_i64()
                .expect("refreshed projected exception version");
            let payload = json!({
                "action": "accepted",
                "exact_exception_version": current_version,
                "reason": "accept original comparison exception using projected exact immutable evidence",
                "evidence_json": {},
                "idempotency_key": format!("drift-accept-{index}")
            });
            let accepted = app
                .post(format!(
                    "/w/pr31-drift-ack/migration/exceptions/{exception_id}/resolutions"
                ))
                .acting_as(&user)
                .json(payload.clone())
                .await;
            accepted.assert_status(201);
            assert_eq!(
                accepted.json()["exception_resolution"]["next_status"],
                json!("accepted")
            );
            let replay = app
                .post(format!(
                    "/w/pr31-drift-ack/migration/exceptions/{exception_id}/resolutions"
                ))
                .acting_as(&user)
                .json(payload)
                .await;
            replay.assert_status(200);
            assert_eq!(replay.json()["exception_resolution"]["idempotent_replay"], json!(true));
            continue;
        }
        let current_version: i64 = db::query!(
            "SELECT version FROM migration_exceptions WHERE workspace_id = {workspace_id} AND id = {exception_id}"
        )
        .scalar()
        .await?
        .expect("exception version");
        let resolution = resolve_exception(
            workspace_id,
            *exception_id,
            &user,
            "accepted",
            current_version,
            &format!("drift-accept-{index}"),
        )
        .await?;
        assert_eq!(resolution.next_status, "accepted");
        let replay = resolve_exception(
            workspace_id,
            *exception_id,
            &user,
            "accepted",
            current_version,
            &format!("drift-accept-{index}"),
        )
        .await?;
        assert!(replay.idempotent_replay);
        assert_eq!(replay.resolution_id, resolution.resolution_id);
    }
    let accepted_readiness = verify_final(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "drift-ack-readiness-accepted",
    )
    .await?;
    let q4_after_accept: Option<Value> = db::query!(
        "SELECT tolerance_policy_json FROM migration_control_totals
         WHERE workspace_id = {workspace_id} AND verification_report_id = {accepted_readiness.verification_report_id}
           AND subject_key = 'q4_parallel_proof' LIMIT 1"
    )
    .scalar()
    .await?;
    let q4_after_accept = q4_after_accept.expect("q4 control");
    assert_eq!(q4_after_accept["passed"], Value::Bool(true));
    assert!(q4_after_accept["detail"]["full_calendar_month_comparison_id"].is_string());
    assert_eq!(accepted_readiness.overall_result, "unresolved");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr32_target_correction_acceptance_evidence_is_projected_eligible(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "pr32-target-acceptance-projection").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "target-acceptance-weekly-clean",
        parallel_fixture_zip("100.12345678", "Customer deposit"),
        nov(1),
        nov(7),
        Some("target-acceptance-weekly"),
    )
    .await?;
    let clean_comparison = compare(workspace_id, import.batch_id, &user).await?;
    assert_eq!(clean_comparison.drift_classification, "none");
    assert_eq!(
        clean_comparison.canonical_deltas_json["coverage_completeness"]["object_families"]["complete"],
        json!(true)
    );
    assert_eq!(
        clean_comparison.canonical_deltas_json["coverage_completeness"]["watermark"]["complete"],
        json!(true)
    );

    let mut target_canonical = clean_comparison.canonical_deltas_json.clone();
    target_canonical["controls"]["journal"]["difference_detected"] = json!(true);
    target_canonical["controls"]["journal"]["count_delta"] = json!(1);
    target_canonical["controls"]["journal"]["count_result"] = json!("documented_difference");
    target_canonical["drift"]["classification"] = json!("target_correction");
    target_canonical["drift"]["control_difference_detected"] = json!(true);
    target_canonical["drift"]["corrective_remediation_activity_detected"] = json!(true);
    let target_hash = dependency_input_sha256(&target_canonical);
    let target_comparison_id = str::uuid();
    let comparison_correlation_id = str::uuid();
    db::query!(
        "INSERT INTO migration_parallel_run_comparisons (
             id, workspace_id, root_batch_id, comparison_period_start, comparison_period_end,
             currency_code, financial_account_id, comparison_epoch, parallel_run_write_policy,
             authority_transition_event_id, quickbooks_snapshot_artifact_id, books_snapshot_artifact_id,
             quickbooks_snapshot_sha256, books_snapshot_sha256, quickbooks_compared_at, books_compared_at,
             compared_at, balance_delta, journal_count_delta, bank_transaction_count_delta, tax_amount_delta,
             reconciliation_match_count_delta, canonical_deltas_json, canonical_comparison_sha256,
             drift_classification, actor_type, actor_user_id, correlation_id, created_at
         )
         SELECT {target_comparison_id}, workspace_id, root_batch_id, comparison_period_start, comparison_period_end,
                currency_code, financial_account_id, comparison_epoch, parallel_run_write_policy,
                authority_transition_event_id, quickbooks_snapshot_artifact_id, books_snapshot_artifact_id,
                quickbooks_snapshot_sha256, books_snapshot_sha256, quickbooks_compared_at, books_compared_at,
                compared_at, balance_delta, journal_count_delta, bank_transaction_count_delta, tax_amount_delta,
                reconciliation_match_count_delta, {target_canonical}::jsonb, {target_hash},
                'target_correction', actor_type, actor_user_id, {comparison_correlation_id}, now()
         FROM migration_parallel_run_comparisons
         WHERE workspace_id = {workspace_id} AND id = {clean_comparison.comparison_id}"
    )
    .statement()
    .await?;

    let exception_id = str::uuid();
    let exception_correlation_id = str::uuid();
    let actor_user_id = user.id as i64;
    db::query!(
        "INSERT INTO migration_exceptions (
             id, workspace_id, batch_id, severity, reason_code, status, owner_explanation,
             actor_type, actor_user_id, correlation_id
         ) VALUES (
             {exception_id}, {workspace_id}, {import.batch_id}, 'warning', 'parallel_target_correction_drift', 'open',
             'target-correction projection regression evidence', 'user', {actor_user_id}, {exception_correlation_id}
         )"
    )
    .statement()
    .await?;
    let link_id = str::uuid();
    db::query!(
        "INSERT INTO migration_parallel_comparison_exceptions (id, workspace_id, comparison_id, migration_exception_id)
         VALUES ({link_id}, {workspace_id}, {target_comparison_id}, {exception_id})"
    )
    .statement()
    .await?;

    let detail = app
        .get(format!(
            "/w/pr32-target-acceptance-projection/migration/parallel-comparisons/{target_comparison_id}"
        ))
        .acting_as(&user)
        .await;
    detail.assert_status(200);
    let projected_exception = detail.json()["parallel_comparison"]["exceptions"]
        .as_array()
        .expect("target-correction comparison exceptions")
        .iter()
        .find(|exception| exception["id"] == json!(exception_id))
        .expect("target-correction exception projection")
        .clone();
    assert_eq!(projected_exception["acceptance_eligibility"]["eligible"], json!(true));
    assert_eq!(
        projected_exception["acceptance_eligibility"]["blocking_reasons"],
        json!([])
    );
    assert!(
        projected_exception["linked_exact_evidence"]["parallel_comparisons"]
            .as_array()
            .expect("linked target-correction evidence")
            .iter()
            .any(|comparison| {
                comparison["comparison_id"] == json!(target_comparison_id)
                    && comparison["drift_classification"] == json!("target_correction")
                    && comparison["acceptance_evidence_eligible"] == json!(true)
                    && comparison["coverage_object_families_complete"] == json!(true)
                    && comparison["coverage_watermark_complete"] == json!(true)
            })
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_parallel_drift_resolution_requires_exact_clean_comparison_evidence(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "pr31-drift-resolve").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    seed_elapsed_shadow_activation_for_nov_2026(workspace_id, root_batch_id, &user).await?;
    for (index, start, end) in [(1, 1, 7), (2, 8, 14), (3, 15, 21), (4, 22, 28)] {
        let import = import_delta(
            workspace_id,
            root_batch_id,
            &user,
            &format!("drift-resolve-weekly-{index}"),
            parallel_fixture_zip("100.12345678", "Customer deposit"),
            nov(start),
            nov(end),
            Some("drift-resolve-weekly"),
        )
        .await?;
        let comparison = compare(workspace_id, import.batch_id, &user).await?;
        assert_eq!(comparison.drift_classification, "none");
    }
    let drifted_monthly = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "drift-resolve-monthly-drifted",
        parallel_fixture_zip("125.00000000", "Customer deposit edited"),
        nov(1),
        nov(30),
        Some("drift-resolve-monthly-drifted"),
    )
    .await?;
    let drift_comparison = compare(workspace_id, drifted_monthly.batch_id, &user).await?;
    assert_eq!(drift_comparison.drift_classification, "source_change");
    let resolution_monthly = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "drift-resolution-monthly-clean",
        parallel_fixture_zip("100.12345678", "Customer deposit"),
        nov(1),
        nov(30),
        Some("drift-resolution-monthly-clean"),
    )
    .await?;
    let clean_comparison = compare(workspace_id, resolution_monthly.batch_id, &user).await?;
    assert_eq!(clean_comparison.drift_classification, "none");
    let clean_hash: String = db::query!(
        "SELECT canonical_comparison_sha256 FROM migration_parallel_run_comparisons
         WHERE workspace_id = {workspace_id} AND id = {clean_comparison.comparison_id}"
    )
    .scalar()
    .await?
    .expect("clean comparison hash");
    let exception_rows: Vec<(Uuid, i64)> = db::query!(
        "SELECT exceptions.id, exceptions.version
         FROM migration_parallel_comparison_exceptions links
         JOIN migration_exceptions exceptions
           ON exceptions.workspace_id = links.workspace_id AND exceptions.id = links.migration_exception_id
         WHERE links.workspace_id = {workspace_id} AND links.comparison_id = {drift_comparison.comparison_id}
         ORDER BY exceptions.created_at, exceptions.id"
    )
    .select_as()
    .await?;
    assert!(exception_rows.len() >= 2);

    let root_index = app
        .get(format!(
            "/w/pr31-drift-resolve/migration/batches/{root_batch_id}/parallel-comparisons"
        ))
        .acting_as(&user)
        .await;
    root_index.assert_status(200);
    let root_index_json = root_index.json();
    assert_no_raw_parallel_comparison_sequences(&root_index_json);
    let root_comparisons = root_index_json["parallel_comparisons"]
        .as_array()
        .expect("root-chain comparison list")
        .clone();
    assert!(root_comparisons.iter().any(|comparison| {
        comparison["id"] == json!(drift_comparison.comparison_id)
            && comparison["root_chain_sequence"]
                .as_i64()
                .is_some_and(|sequence| sequence > 0)
    }));
    let drift_root_chain_sequence = root_comparisons
        .iter()
        .find(|comparison| comparison["id"] == json!(drift_comparison.comparison_id))
        .and_then(|comparison| comparison["root_chain_sequence"].as_i64())
        .expect("drift comparison root-chain sequence");
    let clean_root_chain_sequence = root_comparisons
        .iter()
        .find(|comparison| comparison["id"] == json!(clean_comparison.comparison_id))
        .and_then(|comparison| comparison["root_chain_sequence"].as_i64())
        .expect("clean comparison root-chain sequence");
    assert!(clean_root_chain_sequence > drift_root_chain_sequence);
    let delta_index = app
        .get(format!(
            "/w/pr31-drift-resolve/migration/delta-refresh-batches/{}/parallel-comparisons",
            drifted_monthly.batch_id
        ))
        .acting_as(&user)
        .await;
    delta_index.assert_status(200);
    let delta_index_json = delta_index.json();
    let delta_comparisons = delta_index_json["parallel_comparisons"]
        .as_array()
        .expect("delta comparison list");
    assert!(
        delta_comparisons
            .iter()
            .any(|comparison| comparison["id"] == json!(drift_comparison.comparison_id))
    );
    assert!(
        !delta_comparisons
            .iter()
            .any(|comparison| comparison["id"] == json!(clean_comparison.comparison_id))
    );

    let detail = app
        .get(format!(
            "/w/pr31-drift-resolve/migration/parallel-comparisons/{}",
            drift_comparison.comparison_id
        ))
        .acting_as(&user)
        .await;
    detail.assert_status(200);
    let detail_json = detail.json();
    let first_exception_id = exception_rows[0].0;
    let projected_first = detail_json["parallel_comparison"]["exceptions"]
        .as_array()
        .expect("comparison detail exceptions")
        .iter()
        .find(|exception| exception["id"] == json!(first_exception_id))
        .expect("original comparison exception projection")
        .clone();
    assert_eq!(projected_first["root_batch_id"], json!(root_batch_id));
    assert_eq!(projected_first["batch_id"], json!(drifted_monthly.batch_id));
    assert!(
        projected_first["linked_exact_evidence"]["parallel_comparisons"]
            .as_array()
            .expect("linked original comparisons")
            .iter()
            .any(|comparison| comparison["comparison_id"] == json!(drift_comparison.comparison_id))
    );
    let clean_candidate = projected_first["resolution_candidates"]
        .as_array()
        .expect("backend-projected resolution candidates")
        .iter()
        .find(|candidate| candidate["comparison_id"] == json!(clean_comparison.comparison_id))
        .expect("later clean comparison must be projected as a resolution candidate");
    assert_eq!(clean_candidate["eligible"], json!(true));
    assert_eq!(clean_candidate["blocking_reasons"], json!([]));
    assert_eq!(clean_candidate["coverage_object_families_complete"], json!(true));
    assert_eq!(clean_candidate["coverage_watermark_complete"], json!(true));
    assert_eq!(clean_candidate["non_acceptance_eligible_exception_reasons"], json!([]));
    let projected_version = projected_first["version"]
        .as_i64()
        .expect("projected original exception version");
    let resolved = app
        .post(format!(
            "/w/pr31-drift-resolve/migration/exceptions/{first_exception_id}/resolutions"
        ))
        .acting_as(&user)
        .json(json!({
            "action": "resolved",
            "exact_exception_version": projected_version,
            "reason": "corrective source state was re-exported and the exact clean monthly comparison is bound",
            "evidence_json": {
                "resolution_evidence": {
                    "parallel_comparison_id": clean_comparison.comparison_id,
                    "canonical_comparison_sha256": clean_hash,
                }
            },
            "idempotency_key": "drift-resolve-0"
        }))
        .await;
    resolved.assert_status(201);
    assert_eq!(
        resolved.json()["exception_resolution"]["next_status"],
        json!("resolved")
    );

    let stored_resolution_evidence: Option<Value> = db::query!(
        "SELECT resolution_evidence_json FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND id = {first_exception_id}"
    )
    .scalar()
    .await?;
    let stored_resolution_evidence = stored_resolution_evidence.expect("stored resolution evidence");
    assert!(
        stored_resolution_evidence["validated_resolution_evidence"]["comparison_sequence"].is_number(),
        "immutable stored evidence retains the internal global ordering counter"
    );
    assert!(
        stored_resolution_evidence["validated_resolution_evidence"]["superseded_drift_comparison_sequence"].is_number(),
        "immutable stored evidence retains the superseded global ordering counter"
    );

    let post_resolution_detail = app
        .get(format!(
            "/w/pr31-drift-resolve/migration/parallel-comparisons/{}",
            drift_comparison.comparison_id
        ))
        .acting_as(&user)
        .await;
    post_resolution_detail.assert_status(200);
    let post_resolution_json = post_resolution_detail.json();
    assert_no_raw_parallel_comparison_sequences(&post_resolution_json);
    let resolved_projection = post_resolution_json["parallel_comparison"]["exceptions"]
        .as_array()
        .expect("post-resolution comparison exceptions")
        .iter()
        .find(|exception| exception["id"] == json!(first_exception_id))
        .expect("post-resolution original exception projection");
    let validated_evidence = &resolved_projection["resolution_evidence"]["validated_resolution_evidence"];
    assert_eq!(validated_evidence["kind"], json!("parallel_comparison"));
    assert_eq!(
        validated_evidence["parallel_comparison_id"],
        json!(clean_comparison.comparison_id)
    );
    assert_eq!(validated_evidence["canonical_comparison_sha256"], json!(clean_hash));
    assert!(validated_evidence.get("comparison_sequence").is_none());
    assert!(validated_evidence.get("superseded_drift_comparison_sequence").is_none());
    assert!(
        resolved_projection["linked_exact_evidence"]["parallel_comparisons"]
            .as_array()
            .expect("post-resolution linked exact evidence")
            .iter()
            .any(|comparison| {
                comparison["comparison_id"] == json!(drift_comparison.comparison_id)
                    && comparison["canonical_comparison_sha256"].as_str().is_some()
                    && comparison["root_chain_sequence"]
                        .as_i64()
                        .is_some_and(|sequence| sequence > 0)
            })
    );

    let cutover = start_cutover(workspace_id, root_batch_id, &user, "drift-resolve-start").await?;
    for (index, (exception_id, version)) in exception_rows.iter().enumerate() {
        if index == 0 {
            continue;
        }
        let resolution = resolve_exception_with_evidence(
            workspace_id,
            &user,
            ExceptionResolutionInput {
                workspace_id,
                migration_exception_id: *exception_id,
                actor_user_id: user.id as i64,
                action: "resolved".to_string(),
                exact_exception_version: *version,
                reason: "corrective source state was re-exported and the exact clean monthly comparison is bound"
                    .to_string(),
                evidence_json: json!({
                    "resolution_evidence": {
                        "parallel_comparison_id": clean_comparison.comparison_id,
                        "canonical_comparison_sha256": clean_hash,
                    }
                }),
                idempotency_key: format!("drift-resolve-{index}"),
            },
        )
        .await?;
        assert_eq!(resolution.next_status, "resolved");
    }
    let readiness = verify_final(workspace_id, cutover.cutover_batch_id, &user, "drift-resolve-readiness").await?;
    let q4_control: Option<Value> = db::query!(
        "SELECT tolerance_policy_json FROM migration_control_totals
         WHERE workspace_id = {workspace_id} AND verification_report_id = {readiness.verification_report_id}
           AND subject_key = 'q4_parallel_proof' LIMIT 1"
    )
    .scalar()
    .await?;
    let q4_control = q4_control.expect("q4 control");
    assert_eq!(q4_control["passed"], Value::Bool(true));
    assert!(q4_control["detail"]["full_calendar_month_comparison_id"].is_string());
    assert_eq!(readiness.overall_result, "unresolved");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_stale_clean_comparison_cannot_resolve_later_drift_or_satisfy_q4(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "pr31-stale-resolution").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    seed_elapsed_shadow_activation_for_nov_2026(workspace_id, root_batch_id, &user).await?;
    for (index, start, end) in [(1, 1, 7), (2, 8, 14), (3, 15, 21), (4, 22, 28)] {
        let import = import_delta(
            workspace_id,
            root_batch_id,
            &user,
            &format!("stale-resolution-weekly-{index}"),
            parallel_fixture_zip("100.12345678", "Customer deposit"),
            nov(start),
            nov(end),
            Some("stale-resolution-weekly"),
        )
        .await?;
        let comparison = compare(workspace_id, import.batch_id, &user).await?;
        assert_eq!(comparison.drift_classification, "none");
    }
    let earlier_clean_monthly = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "stale-resolution-clean-monthly-first",
        parallel_fixture_zip("100.12345678", "Customer deposit"),
        nov(1),
        nov(30),
        Some("stale-resolution-clean-monthly-first"),
    )
    .await?;
    let clean_comparison = compare(workspace_id, earlier_clean_monthly.batch_id, &user).await?;
    assert_eq!(clean_comparison.drift_classification, "none");
    let later_drifted_monthly = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "stale-resolution-drifted-monthly-later",
        parallel_fixture_zip_with_bank(empty_bank_csv()),
        nov(1),
        nov(30),
        Some("stale-resolution-drifted-monthly-later"),
    )
    .await?;
    let drift_comparison = compare(workspace_id, later_drifted_monthly.batch_id, &user).await?;
    assert_eq!(drift_comparison.drift_classification, "source_change");
    let clean_hash: String = db::query!(
        "SELECT canonical_comparison_sha256 FROM migration_parallel_run_comparisons
         WHERE workspace_id = {workspace_id} AND id = {clean_comparison.comparison_id}"
    )
    .scalar()
    .await?
    .expect("clean comparison hash");
    let exception_rows: Vec<(Uuid, i64)> = db::query!(
        "SELECT exceptions.id, exceptions.version
         FROM migration_parallel_comparison_exceptions links
         JOIN migration_exceptions exceptions
           ON exceptions.workspace_id = links.workspace_id AND exceptions.id = links.migration_exception_id
         WHERE links.workspace_id = {workspace_id} AND links.comparison_id = {drift_comparison.comparison_id}
         ORDER BY exceptions.created_at, exceptions.id"
    )
    .select_as()
    .await?;
    assert!(exception_rows.len() >= 2);
    let cutover = start_cutover(workspace_id, root_batch_id, &user, "stale-resolution-start").await?;
    for (index, (exception_id, version)) in exception_rows.iter().enumerate() {
        let resolution = resolve_exception_with_evidence(
            workspace_id,
            &user,
            ExceptionResolutionInput {
                workspace_id,
                migration_exception_id: *exception_id,
                actor_user_id: user.id as i64,
                action: "resolved".to_string(),
                exact_exception_version: *version,
                reason: "stale clean comparison predates the drift".to_string(),
                evidence_json: json!({
                    "resolution_evidence": {
                        "parallel_comparison_id": clean_comparison.comparison_id,
                        "canonical_comparison_sha256": clean_hash,
                    }
                }),
                idempotency_key: format!("stale-resolution-{index}"),
            },
        )
        .await;
        assert!(
            resolution.is_err(),
            "stale clean comparison must not resolve later drift exception {index}"
        );
        assert_eq!(
            resolution.unwrap_err().status(),
            laravel::http::StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    let readiness = verify_final(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "stale-resolution-readiness",
    )
    .await?;
    let q4_control: Option<Value> = db::query!(
        "SELECT tolerance_policy_json FROM migration_control_totals
         WHERE workspace_id = {workspace_id} AND verification_report_id = {readiness.verification_report_id}
           AND subject_key = 'q4_parallel_proof' LIMIT 1"
    )
    .scalar()
    .await?;
    let q4_control = q4_control.expect("q4 control");
    assert_eq!(q4_control["passed"], Value::Bool(false));
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_stale_clean_comparison_cannot_resolve_later_critical_incomplete_evidence(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "pr31-stale-critical").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let earlier_clean_monthly = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "stale-critical-clean-monthly-first",
        parallel_fixture_zip("100.12345678", "Customer deposit"),
        nov(1),
        nov(30),
        Some("stale-critical-clean-monthly-first"),
    )
    .await?;
    let clean_comparison = compare(workspace_id, earlier_clean_monthly.batch_id, &user).await?;
    assert_eq!(clean_comparison.drift_classification, "none");
    let later_incomplete_monthly = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "stale-critical-incomplete-monthly-later",
        parallel_fixture_without_bank(),
        nov(1),
        nov(30),
        Some("stale-critical-incomplete-monthly-later"),
    )
    .await?;
    let incomplete_comparison = compare(workspace_id, later_incomplete_monthly.batch_id, &user).await?;
    assert_eq!(incomplete_comparison.drift_classification, "unresolved");
    let clean_hash: String = db::query!(
        "SELECT canonical_comparison_sha256 FROM migration_parallel_run_comparisons
         WHERE workspace_id = {workspace_id} AND id = {clean_comparison.comparison_id}"
    )
    .scalar()
    .await?
    .expect("clean comparison hash");
    let exception_rows: Vec<(Uuid, i64, String)> = db::query!(
        "SELECT exceptions.id, exceptions.version, exceptions.severity
         FROM migration_parallel_comparison_exceptions links
         JOIN migration_exceptions exceptions
           ON exceptions.workspace_id = links.workspace_id AND exceptions.id = links.migration_exception_id
         WHERE links.workspace_id = {workspace_id} AND links.comparison_id = {incomplete_comparison.comparison_id}
         ORDER BY exceptions.created_at, exceptions.id"
    )
    .select_as()
    .await?;
    assert!(exception_rows.iter().any(|(_, _, severity)| severity == "critical"));
    let premature_start = start_cutover(workspace_id, root_batch_id, &user, "stale-critical-start").await;
    assert!(
        premature_start.is_err(),
        "incomplete Q4 coverage evidence must not allow irreversible cutover freeze"
    );
    assert_eq!(
        premature_start.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );
    for (index, (exception_id, version, _)) in exception_rows.iter().enumerate() {
        let resolution = resolve_exception_with_evidence(
            workspace_id,
            &user,
            ExceptionResolutionInput {
                workspace_id,
                migration_exception_id: *exception_id,
                actor_user_id: user.id as i64,
                action: "resolved".to_string(),
                exact_exception_version: *version,
                reason: "stale clean comparison predates later incomplete evidence".to_string(),
                evidence_json: json!({
                    "resolution_evidence": {
                        "parallel_comparison_id": clean_comparison.comparison_id,
                        "canonical_comparison_sha256": clean_hash,
                    }
                }),
                idempotency_key: format!("stale-critical-resolution-{index}"),
            },
        )
        .await;
        assert!(
            resolution.is_err(),
            "stale evidence must not resolve critical exception {index}"
        );
    }
    let open_critical: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_exceptions exceptions
         JOIN migration_batches batches ON batches.workspace_id = exceptions.workspace_id AND batches.id = exceptions.batch_id
         WHERE exceptions.workspace_id = {workspace_id}
           AND batches.root_batch_id = {root_batch_id}
           AND exceptions.severity = 'critical'
           AND exceptions.status IN ('open', 'acknowledged')"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert!(
        open_critical > 0,
        "critical unresolved exceptions must remain open when stale evidence is rejected"
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_exact_acceptance_cannot_be_relinked_to_later_drift(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "pr31-acceptance-relink").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let first_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "acceptance-relink-first-drift",
        parallel_fixture_zip("125.00000000", "Customer deposit edited"),
        nov(1),
        nov(30),
        Some("acceptance-relink-first-drift"),
    )
    .await?;
    let first_comparison = compare(workspace_id, first_import.batch_id, &user).await?;
    assert_eq!(first_comparison.drift_classification, "source_change");
    let (exception_id, version): (Uuid, i64) = db::query!(
        "SELECT exceptions.id, exceptions.version
         FROM migration_parallel_comparison_exceptions links
         JOIN migration_exceptions exceptions
           ON exceptions.workspace_id = links.workspace_id AND exceptions.id = links.migration_exception_id
         WHERE links.workspace_id = {workspace_id} AND links.comparison_id = {first_comparison.comparison_id}
         ORDER BY exceptions.created_at, exceptions.id LIMIT 1"
    )
    .select_one_as()
    .await?
    .expect("drift exception");
    let accepted = resolve_exception(
        workspace_id,
        exception_id,
        &user,
        "accepted",
        version,
        "acceptance-relink-accept",
    )
    .await?;
    assert_eq!(accepted.next_status, "accepted");

    let later_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "acceptance-relink-later-drift",
        parallel_fixture_zip("150.00000000", "Customer deposit re-edited"),
        nov(1),
        nov(30),
        Some("acceptance-relink-later-drift"),
    )
    .await?;
    let later_comparison = compare(workspace_id, later_import.batch_id, &user).await?;
    assert_eq!(later_comparison.drift_classification, "source_change");
    assert_ne!(first_comparison.comparison_id, later_comparison.comparison_id);
    let relink_id = str::uuid();
    let relink = db::query!(
        "INSERT INTO migration_parallel_comparison_exceptions (id, workspace_id, comparison_id, migration_exception_id)
         VALUES ({relink_id}, {workspace_id}, {later_comparison.comparison_id}, {exception_id})"
    )
    .insert()
    .await;
    assert!(
        relink.is_err(),
        "an exact-evidence accepted exception must not be relinked to later re-drift evidence"
    );
    let link_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_parallel_comparison_exceptions
         WHERE workspace_id = {workspace_id} AND migration_exception_id = {exception_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(link_count, 1);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_cutover_start_requires_complete_q4_coverage_before_freeze(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "pr31-premature-start").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    let premature = start_cutover(workspace_id, root_batch_id, &user, "pr31-premature-start").await;
    assert!(
        premature.is_err(),
        "cutover freeze must not begin before complete Q4 proof exists"
    );
    assert_eq!(premature.unwrap_err().status(), laravel::http::StatusCode::CONFLICT);
    let mode: String = db::query!(
        "SELECT migration_interaction_mode FROM workspace_migration_states WHERE workspace_id = {workspace_id}"
    )
    .scalar()
    .await?
    .expect("migration mode");
    assert_eq!(mode, "quickbooks_authoritative_shadow");
    import_q4_proof(workspace_id, root_batch_id, &user).await?;
    let started = start_cutover(workspace_id, root_batch_id, &user, "pr31-premature-start").await?;
    assert_eq!(started.migration_interaction_mode, "cutover_frozen");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_concurrent_cutover_start_is_serialized_and_exactly_replayable(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "pr31-concurrent-start").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;
    let first = start_cutover(workspace_id, root_batch_id, &user, "pr31-concurrent-start-key");
    let second = start_cutover(workspace_id, root_batch_id, &user, "pr31-concurrent-start-key");
    let (first, second) = tokio::join!(first, second);
    let first = first?;
    let second = second?;
    assert_eq!(first.cutover_batch_id, second.cutover_batch_id);
    assert_eq!(
        first.authority_transition_event_id,
        second.authority_transition_event_id
    );
    assert_ne!(first.idempotent_replay, second.idempotent_replay);
    let conflicting_start = start_cutover(
        workspace_id,
        root_batch_id,
        &user,
        "pr31-concurrent-start-different-key",
    )
    .await;
    assert!(conflicting_start.is_err());
    assert_eq!(
        conflicting_start.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_unresolved_latest_evidence_cannot_freeze_or_be_accepted_but_later_clean_supersedes(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "pr31-unresolved-latest-prefreeze").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;
    let accounts = concat!(
        "QuickBooks Accounts Export
",
        "name,account_number,account_type,subtype,currency,institution_name,account_mask
",
        "Cash on Hand,10100,asset,cash,php,Bank of the Philippine Islands,8821
",
        "Sales Revenue - Vatable,40100,revenue,sales,php,,
",
        "Other Income,40900,revenue,other,php,,
"
    );
    let journal = concat!(
        "date,transaction_type,transaction_id,memo,account,debit,credit,vendor,tax_code,class,location,status,reversal_of
",
        "2026-11-01,Journal,T-1,Opening,Cash on Hand,100.12345678,,,,,,posted,
",
        "2026-11-01,Journal,T-1,Opening,Sales Revenue - Vatable,,100.12345678,,,,,posted,
",
        "2026-11-02,Journal,T-2,Unmapped,Other Income,10.00000000,,,,,,posted,
",
        "2026-11-02,Journal,T-2,Unmapped,Other Income,,10.00000000,,,,,posted,
"
    );
    let unresolved_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "unresolved-latest-monthly",
        parallel_fixture_with_journal(accounts, journal, bank_csv("100.12345678", "Customer deposit")),
        nov(1),
        nov(30),
        Some("unresolved-latest-monthly"),
    )
    .await?;
    let unresolved_comparison = compare(workspace_id, unresolved_import.batch_id, &user).await?;
    assert_eq!(unresolved_comparison.drift_classification, "unresolved");
    assert_eq!(
        unresolved_comparison.canonical_deltas_json["coverage_completeness"]["object_families"]["complete"],
        Value::Bool(true)
    );

    let unresolved_exception: Option<(Uuid, i64)> = db::query!(
        "SELECT exceptions.id, exceptions.version
         FROM migration_parallel_comparison_exceptions links
         JOIN migration_exceptions exceptions
           ON exceptions.workspace_id = links.workspace_id AND exceptions.id = links.migration_exception_id
         WHERE links.workspace_id = {workspace_id}
           AND links.comparison_id = {unresolved_comparison.comparison_id}
           AND exceptions.reason_code = 'parallel_comparison_unresolved'
         ORDER BY exceptions.created_at, exceptions.id LIMIT 1"
    )
    .select_one_as()
    .await?;
    let Some((unresolved_exception_id, unresolved_exception_version)) = unresolved_exception else {
        return Err(laravel::Error::msg("unresolved comparison exception missing"));
    };
    let accept_unresolved = resolve_exception(
        workspace_id,
        unresolved_exception_id,
        &user,
        "accepted",
        unresolved_exception_version,
        "unresolved-latest-accept",
    )
    .await;
    assert!(accept_unresolved.is_err());
    assert_eq!(
        accept_unresolved.unwrap_err().status(),
        laravel::http::StatusCode::UNPROCESSABLE_ENTITY
    );

    let premature_freeze = start_cutover(workspace_id, root_batch_id, &user, "unresolved-latest-start-cutover").await;
    assert!(premature_freeze.is_err());
    assert_eq!(
        premature_freeze.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );
    let mode: Option<String> = db::query!(
        "SELECT migration_interaction_mode FROM workspace_migration_states WHERE workspace_id = {workspace_id}"
    )
    .scalar()
    .await?;
    assert_eq!(mode.as_deref(), Some("quickbooks_authoritative_shadow"));

    let later_clean_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "unresolved-latest-clean-supersession",
        parallel_fixture_zip("100.12345678", "Customer deposit"),
        nov(1),
        nov(30),
        Some("unresolved-latest-clean-supersession"),
    )
    .await?;
    let clean_comparison = compare(workspace_id, later_clean_import.batch_id, &user).await?;
    assert_eq!(clean_comparison.drift_classification, "none");
    let clean_hash: String = db::query!(
        "SELECT canonical_comparison_sha256 FROM migration_parallel_run_comparisons
         WHERE workspace_id = {workspace_id} AND id = {clean_comparison.comparison_id}"
    )
    .scalar()
    .await?
    .expect("clean comparison hash");
    let resolved = resolve_exception_with_evidence(
        workspace_id,
        &user,
        ExceptionResolutionInput {
            workspace_id,
            migration_exception_id: unresolved_exception_id,
            actor_user_id: user.id as i64,
            action: "resolved".to_string(),
            exact_exception_version: unresolved_exception_version,
            reason: "complete evidence was re-exported and the exact clean monthly comparison supersedes the unresolved evidence".to_string(),
            evidence_json: json!({
                "resolution_evidence": {
                    "parallel_comparison_id": clean_comparison.comparison_id,
                    "canonical_comparison_sha256": clean_hash,
                }
            }),
            idempotency_key: "unresolved-latest-clean-resolution".to_string(),
        },
    )
    .await?;
    assert_eq!(resolved.next_status, "resolved");
    let recovered = start_cutover(
        workspace_id,
        root_batch_id,
        &user,
        "unresolved-latest-recovered-start-cutover",
    )
    .await?;
    assert_eq!(recovered.migration_interaction_mode, "cutover_frozen");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_unresolved_scoped_latest_evidence_outside_q4_windows_still_blocks_freeze(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "pr31-unresolved-extra-prefreeze").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;
    let financial_account_id: Uuid = db::query!(
        "SELECT id FROM financial_accounts WHERE workspace_id = {workspace_id} ORDER BY created_at ASC, id ASC LIMIT 1"
    )
    .scalar()
    .await?
    .expect("migration financial account");
    let accounts = concat!(
        "QuickBooks Accounts Export
",
        "name,account_number,account_type,subtype,currency,institution_name,account_mask
",
        "Cash on Hand,10100,asset,cash,php,Bank of the Philippine Islands,8821
",
        "Sales Revenue - Vatable,40100,revenue,sales,php,,
",
        "Other Income,40900,revenue,other,php,,
"
    );
    let journal = concat!(
        "date,transaction_type,transaction_id,memo,account,debit,credit,vendor,tax_code,class,location,status,reversal_of
",
        "2026-11-01,Journal,T-1,Opening,Cash on Hand,100.12345678,,,,,,posted,
",
        "2026-11-01,Journal,T-1,Opening,Sales Revenue - Vatable,,100.12345678,,,,,posted,
",
        "2026-11-02,Journal,T-2,Unmapped,Other Income,10.00000000,,,,,,posted,
",
        "2026-11-02,Journal,T-2,Unmapped,Other Income,,10.00000000,,,,,posted,
"
    );
    let unresolved_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "unresolved-extra-two-day",
        parallel_fixture_with_journal(accounts, journal, bank_csv("100.12345678", "Customer deposit")),
        nov(1),
        nov(2),
        Some("unresolved-extra-two-day"),
    )
    .await?;
    let unresolved_comparison = compare_scoped(
        workspace_id,
        unresolved_import.batch_id,
        &user,
        Some("PHP".to_string()),
        Some(financial_account_id),
    )
    .await?;
    assert_eq!(unresolved_comparison.drift_classification, "unresolved");
    assert_eq!(
        unresolved_comparison.canonical_deltas_json["coverage_completeness"]["object_families"]["complete"],
        Value::Bool(true)
    );
    let premature_freeze = start_cutover(workspace_id, root_batch_id, &user, "unresolved-extra-start-cutover").await;
    assert!(premature_freeze.is_err());
    assert_eq!(
        premature_freeze.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );

    let later_clean_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "unresolved-extra-clean-supersession",
        parallel_fixture_zip("100.12345678", "Customer deposit"),
        nov(1),
        nov(2),
        Some("unresolved-extra-clean-supersession"),
    )
    .await?;
    let clean_comparison = compare_scoped(
        workspace_id,
        later_clean_import.batch_id,
        &user,
        Some("PHP".to_string()),
        Some(financial_account_id),
    )
    .await?;
    assert_eq!(clean_comparison.drift_classification, "none");
    let recovered = start_cutover(
        workspace_id,
        root_batch_id,
        &user,
        "unresolved-extra-recovered-start-cutover",
    )
    .await?;
    assert_eq!(recovered.migration_interaction_mode, "cutover_frozen");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_superseded_unresolved_month_with_evaluable_exact_drift_can_close_during_freeze(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "pr31-superseded-unresolved-drifted").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;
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
    let unresolved_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "superseded-unresolved-month",
        parallel_fixture_with_journal(accounts, journal, bank_csv("100.12345678", "Customer deposit")),
        nov(1),
        nov(30),
        Some("superseded-unresolved-month"),
    )
    .await?;
    let unresolved_comparison = compare(workspace_id, unresolved_import.batch_id, &user).await?;
    assert_eq!(unresolved_comparison.drift_classification, "unresolved");
    assert_eq!(
        unresolved_comparison.canonical_deltas_json["coverage_completeness"]["object_families"]["complete"],
        Value::Bool(true)
    );

    let drifted_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "superseded-drifted-month",
        parallel_fixture_zip_with_bank(empty_bank_csv()),
        nov(1),
        nov(30),
        Some("superseded-drifted-month"),
    )
    .await?;
    let drifted_comparison = compare(workspace_id, drifted_import.batch_id, &user).await?;
    assert_eq!(drifted_comparison.drift_classification, "source_change");
    assert_ne!(drifted_comparison.comparison_id, unresolved_comparison.comparison_id);
    assert_eq!(
        drifted_comparison.canonical_deltas_json["coverage_completeness"]["object_families"]["complete"],
        Value::Bool(true)
    );
    assert_eq!(
        drifted_comparison.canonical_deltas_json["coverage_completeness"]["watermark"]["complete"],
        Value::Bool(true)
    );

    let unresolved_exception: Option<(Uuid, i64)> = db::query!(
        "SELECT exceptions.id, exceptions.version
         FROM migration_parallel_comparison_exceptions links
         JOIN migration_exceptions exceptions
           ON exceptions.workspace_id = links.workspace_id AND exceptions.id = links.migration_exception_id
         WHERE links.workspace_id = {workspace_id}
           AND links.comparison_id = {unresolved_comparison.comparison_id}
           AND exceptions.reason_code = 'parallel_comparison_unresolved'
         ORDER BY exceptions.created_at, exceptions.id LIMIT 1"
    )
    .select_one_as()
    .await?;
    let Some((unresolved_exception_id, unresolved_exception_version)) = unresolved_exception else {
        return Err(laravel::Error::msg("unresolved comparison exception missing"));
    };

    let cutover = start_cutover(
        workspace_id,
        root_batch_id,
        &user,
        "superseded-unresolved-drifted-start-cutover",
    )
    .await?;
    assert_eq!(cutover.migration_interaction_mode, "cutover_frozen");

    let drifted_hash: String = db::query!(
        "SELECT canonical_comparison_sha256 FROM migration_parallel_run_comparisons
         WHERE workspace_id = {workspace_id} AND id = {drifted_comparison.comparison_id}"
    )
    .scalar()
    .await?
    .expect("drifted comparison hash");
    let resolved = match resolve_exception_with_evidence(
        workspace_id,
        &user,
        ExceptionResolutionInput {
            workspace_id,
            migration_exception_id: unresolved_exception_id,
            actor_user_id: user.id as i64,
            action: "resolved".to_string(),
            exact_exception_version: unresolved_exception_version,
            reason: "the later exact monthly comparison is complete and evaluable; its legitimate source drift is separately documented".to_string(),
            evidence_json: json!({
                "resolution_evidence": {
                    "parallel_comparison_id": drifted_comparison.comparison_id,
                    "canonical_comparison_sha256": drifted_hash,
                }
            }),
            idempotency_key: "superseded-unresolved-drifted-resolution".to_string(),
        },
    )
    .await
    {
        Ok(resolution) => resolution,
        Err(error) => panic!(
            "complete evaluable later comparison must resolve proof failure during freeze, got status {}",
            error.status()
        ),
    };
    assert_eq!(resolved.next_status, "resolved");

    let drift_exceptions: Vec<(Uuid, i64)> = db::query!(
        "SELECT exceptions.id, exceptions.version
         FROM migration_parallel_comparison_exceptions links
         JOIN migration_exceptions exceptions
           ON exceptions.workspace_id = links.workspace_id AND exceptions.id = links.migration_exception_id
         WHERE links.workspace_id = {workspace_id} AND links.comparison_id = {drifted_comparison.comparison_id}
         ORDER BY exceptions.created_at, exceptions.id"
    )
    .select_as()
    .await?;
    assert!(drift_exceptions.len() >= 2);
    for (index, (exception_id, version)) in drift_exceptions.iter().enumerate() {
        let accepted = resolve_exception(
            workspace_id,
            *exception_id,
            &user,
            "accepted",
            *version,
            &format!("superseded-drift-accept-{index}"),
        )
        .await?;
        assert_eq!(accepted.next_status, "accepted");
    }

    let readiness = verify_final(
        workspace_id,
        cutover.cutover_batch_id,
        &user,
        "superseded-unresolved-drifted-readiness",
    )
    .await?;
    let q4_control: Option<Value> = db::query!(
        "SELECT tolerance_policy_json FROM migration_control_totals
         WHERE workspace_id = {workspace_id} AND verification_report_id = {readiness.verification_report_id}
           AND subject_key = 'q4_parallel_proof' LIMIT 1"
    )
    .scalar()
    .await?;
    assert_eq!(q4_control.expect("q4 control")["passed"], Value::Bool(true));
    let critical_control: Option<Value> = db::query!(
        "SELECT tolerance_policy_json FROM migration_control_totals
         WHERE workspace_id = {workspace_id} AND verification_report_id = {readiness.verification_report_id}
           AND subject_key = 'critical_exceptions_closed' LIMIT 1"
    )
    .scalar()
    .await?;
    assert_eq!(critical_control.expect("critical control")["passed"], Value::Bool(true));
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_direct_sql_resolved_unclosable_incident_cannot_pass_prefreeze(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "pr31-direct-sql-prefreeze").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;

    let import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "direct-sql-operational-window",
        parallel_fixture_zip("100.12345678", "Customer deposit"),
        nov(1),
        nov(7),
        Some("direct-sql-scope"),
    )
    .await?;
    let journal_id = str::uuid();
    let direct_entry_number = format!("DIRECT-SQL-{}", str::uuid().simple());
    db::query!(
        "INSERT INTO journal_headers (
             id, workspace_id, entry_number, entry_date, transaction_type, status, description, currency_code
         ) VALUES (
             {journal_id}, {workspace_id}, {direct_entry_number}, '2026-11-02', 'journal', 'draft',
             'Direct operational write', 'PHP'
         )"
    )
    .insert()
    .await?;
    let operational_comparison = compare(workspace_id, import.batch_id, &user).await?;
    assert_eq!(operational_comparison.drift_classification, "operational_write_drift");

    let before_manipulation = start_cutover(workspace_id, root_batch_id, &user, "direct-sql-before-manipulation").await;
    assert!(before_manipulation.is_err());
    assert_eq!(
        before_manipulation.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );

    let direct_resolution_evidence =
        json!({"probe": "direct SQL status manipulation without migration_exception_resolutions evidence"});
    db::query!(
        "UPDATE migration_exceptions
         SET status = 'resolved', resolution_evidence_json = {direct_resolution_evidence}, version = version + 1, updated_at = now()
         WHERE workspace_id = {workspace_id}
           AND id IN (
               SELECT migration_exception_id
               FROM migration_parallel_comparison_exceptions
               WHERE workspace_id = {workspace_id} AND comparison_id = {operational_comparison.comparison_id}
           )"
    )
    .statement()
    .await?;

    let after_manipulation = start_cutover(workspace_id, root_batch_id, &user, "direct-sql-after-manipulation").await;
    assert!(
        after_manipulation.is_err(),
        "directly marking unclosable comparison exceptions resolved must not satisfy irreversible prefreeze"
    );
    assert_eq!(
        after_manipulation.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );
    let mode: Option<String> = db::query!(
        "SELECT migration_interaction_mode FROM workspace_migration_states WHERE workspace_id = {workspace_id}"
    )
    .scalar()
    .await?;
    assert_eq!(mode.as_deref(), Some("quickbooks_authoritative_shadow"));
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_unresolved_or_operational_evidence_cannot_resolve_prior_proof_failure(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "pr31-non-evaluable-resolution").await?;
    activate(workspace_id, root_batch_id, &user).await?;

    let first_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "non-evaluable-unresolved-first",
        unmapped_journal_fixture(bank_csv("100.12345678", "Customer deposit")),
        nov(1),
        nov(30),
        Some("non-evaluable-unresolved-first"),
    )
    .await?;
    let first_unresolved = compare(workspace_id, first_import.batch_id, &user).await?;
    assert_eq!(first_unresolved.drift_classification, "unresolved");
    let (exception_id, exception_version) =
        unresolved_exception_for_comparison(workspace_id, first_unresolved.comparison_id).await?;

    let second_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "non-evaluable-unresolved-second",
        unmapped_journal_fixture(bank_csv("100.12345678", "Customer deposit")),
        nov(1),
        nov(30),
        Some("non-evaluable-unresolved-second"),
    )
    .await?;
    let second_unresolved = compare(workspace_id, second_import.batch_id, &user).await?;
    assert_eq!(second_unresolved.drift_classification, "unresolved");
    let unresolved_resolution = resolve_exception_with_comparison_evidence(
        workspace_id,
        &user,
        exception_id,
        exception_version,
        second_unresolved.comparison_id,
        "unresolved evidence must not close proof failure",
        "non-evaluable-unresolved-resolution",
    )
    .await;
    assert!(unresolved_resolution.is_err());
    assert_eq!(
        unresolved_resolution.unwrap_err().status(),
        laravel::http::StatusCode::UNPROCESSABLE_ENTITY
    );

    let operational_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "non-evaluable-operational-window",
        parallel_fixture_zip("100.12345678", "Customer deposit"),
        nov(1),
        nov(30),
        Some("non-evaluable-operational-window"),
    )
    .await?;
    let journal_id = str::uuid();
    let entry_number = format!("NON-EVALUABLE-{}", str::uuid().simple());
    db::query!(
        "INSERT INTO journal_headers (
             id, workspace_id, entry_number, entry_date, transaction_type, status, description, currency_code
         ) VALUES (
             {journal_id}, {workspace_id}, {entry_number}, '2026-11-02', 'journal', 'draft',
             'Operational write before comparison', 'PHP'
         )"
    )
    .insert()
    .await?;
    let operational_comparison = compare(workspace_id, operational_import.batch_id, &user).await?;
    assert_eq!(operational_comparison.drift_classification, "operational_write_drift");
    let operational_resolution = resolve_exception_with_comparison_evidence(
        workspace_id,
        &user,
        exception_id,
        exception_version,
        operational_comparison.comparison_id,
        "operational incident evidence must not close proof failure",
        "non-evaluable-operational-resolution",
    )
    .await;
    assert!(operational_resolution.is_err());
    assert_eq!(
        operational_resolution.unwrap_err().status(),
        laravel::http::StatusCode::UNPROCESSABLE_ENTITY
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_bare_resolved_superseded_proof_failure_cannot_pass_prefreeze(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "pr31-bare-resolved-superseded").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;

    let unresolved_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "bare-resolved-unresolved-month",
        unmapped_journal_fixture(bank_csv("100.12345678", "Customer deposit")),
        nov(1),
        nov(30),
        Some("bare-resolved-unresolved-month"),
    )
    .await?;
    let unresolved_comparison = compare(workspace_id, unresolved_import.batch_id, &user).await?;
    assert_eq!(unresolved_comparison.drift_classification, "unresolved");
    let (exception_id, _) =
        unresolved_exception_for_comparison(workspace_id, unresolved_comparison.comparison_id).await?;

    let drifted_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "bare-resolved-drifted-month",
        parallel_fixture_zip("125.00000000", "Customer deposit edited"),
        nov(1),
        nov(30),
        Some("bare-resolved-drifted-month"),
    )
    .await?;
    let drifted_comparison = compare(workspace_id, drifted_import.batch_id, &user).await?;
    assert_eq!(drifted_comparison.drift_classification, "source_change");

    let direct_resolution_evidence = json!({"probe": "bare resolved status without immutable resolution linkage"});
    db::query!(
        "UPDATE migration_exceptions
         SET status = 'resolved', resolution_evidence_json = {direct_resolution_evidence}, version = version + 1, updated_at = now()
         WHERE workspace_id = {workspace_id} AND id = {exception_id}"
    )
    .statement()
    .await?;

    let freeze = start_cutover(workspace_id, root_batch_id, &user, "bare-resolved-start-cutover").await;
    assert!(
        freeze.is_err(),
        "bare resolved status must not close a chain-wide critical exception during prefreeze even when recovery evidence exists"
    );
    assert_eq!(freeze.unwrap_err().status(), laravel::http::StatusCode::CONFLICT);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_ordering_instability_evidence_cannot_resolve_prior_proof_failure(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root_with_fixture(
        &app,
        "pr31-ordering-resolution",
        full_fixture_zip_with_bank(two_row_bank_csv(false)),
    )
    .await?;
    activate(workspace_id, root_batch_id, &user).await?;

    let unresolved_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "ordering-resolution-unresolved-month",
        unmapped_journal_fixture(two_row_bank_csv(false)),
        nov(1),
        nov(30),
        Some("ordering-resolution-unresolved-month"),
    )
    .await?;
    let unresolved_comparison = compare(workspace_id, unresolved_import.batch_id, &user).await?;
    assert_eq!(unresolved_comparison.drift_classification, "unresolved");
    let (exception_id, exception_version) =
        unresolved_exception_for_comparison(workspace_id, unresolved_comparison.comparison_id).await?;

    let ordering_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "ordering-resolution-reordered-month",
        parallel_fixture_zip_with_bank(two_row_bank_csv(true)),
        nov(1),
        nov(30),
        Some("ordering-resolution-reordered-month"),
    )
    .await?;
    let ordering_comparison = compare(workspace_id, ordering_import.batch_id, &user).await?;
    assert_eq!(ordering_comparison.drift_classification, "none");
    assert_eq!(
        ordering_comparison.canonical_deltas_json["row_hash_evidence"]["ordering_instability"],
        Value::Bool(true)
    );

    let detail = app
        .get(format!(
            "/w/pr31-ordering-resolution/migration/parallel-comparisons/{}",
            unresolved_comparison.comparison_id
        ))
        .acting_as(&user)
        .await;
    detail.assert_status(200);
    let projected_exception = detail.json()["parallel_comparison"]["exceptions"]
        .as_array()
        .expect("comparison detail exceptions")
        .iter()
        .find(|exception| exception["id"] == json!(exception_id))
        .expect("original unresolved exception projection")
        .clone();
    let ordering_candidate = projected_exception["resolution_candidates"]
        .as_array()
        .expect("backend-projected resolution candidates")
        .iter()
        .find(|candidate| candidate["comparison_id"] == json!(ordering_comparison.comparison_id))
        .expect("ordering-instability comparison must remain visible as an ineligible candidate");
    assert_eq!(ordering_candidate["drift_classification"], json!("none"));
    assert_eq!(ordering_candidate["coverage_object_families_complete"], json!(true));
    assert_eq!(ordering_candidate["coverage_watermark_complete"], json!(true));
    assert_eq!(ordering_candidate["eligible"], json!(false));
    assert!(
        ordering_candidate["non_acceptance_eligible_exception_reasons"]
            .as_array()
            .expect("candidate non-acceptance-eligible reason classes")
            .iter()
            .any(|reason| reason == &json!("parallel_hash_ordering_instability"))
    );
    assert!(
        ordering_candidate["blocking_reasons"]
            .as_array()
            .expect("candidate blocking reasons")
            .iter()
            .any(|reason| reason == &json!("non_acceptance_eligible_exception_present"))
    );

    let resolution = resolve_exception_with_comparison_evidence(
        workspace_id,
        &user,
        exception_id,
        exception_version,
        ordering_comparison.comparison_id,
        "ordering-instability evidence must not close proof failure",
        "ordering-resolution-attempt",
    )
    .await;
    assert!(resolution.is_err());
    assert_eq!(
        resolution.unwrap_err().status(),
        laravel::http::StatusCode::UNPROCESSABLE_ENTITY
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_drifted_evidence_cannot_manually_resolve_business_drift(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "pr31-business-drift-strict-resolution").await?;
    activate(workspace_id, root_batch_id, &user).await?;

    let first_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "business-drift-first-month",
        parallel_fixture_zip("125.00000000", "Customer deposit edited"),
        nov(1),
        nov(30),
        Some("business-drift-first-month"),
    )
    .await?;
    let first_drift = compare(workspace_id, first_import.batch_id, &user).await?;
    assert_eq!(first_drift.drift_classification, "source_change");
    let (exception_id, exception_version): (Uuid, i64) = db::query!(
        "SELECT exceptions.id, exceptions.version
         FROM migration_parallel_comparison_exceptions links
         JOIN migration_exceptions exceptions
           ON exceptions.workspace_id = links.workspace_id AND exceptions.id = links.migration_exception_id
         WHERE links.workspace_id = {workspace_id} AND links.comparison_id = {first_drift.comparison_id}
         ORDER BY exceptions.created_at, exceptions.id LIMIT 1"
    )
    .select_one_as()
    .await?
    .expect("business drift exception");

    let second_import = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "business-drift-second-month",
        parallel_fixture_zip("125.00000000", "Customer deposit edited"),
        nov(1),
        nov(30),
        Some("business-drift-second-month"),
    )
    .await?;
    let second_drift = compare(workspace_id, second_import.batch_id, &user).await?;
    assert_eq!(second_drift.drift_classification, "source_change");
    let resolution = resolve_exception_with_comparison_evidence(
        workspace_id,
        &user,
        exception_id,
        exception_version,
        second_drift.comparison_id,
        "drifted evidence must not manually resolve business drift",
        "business-drift-strict-resolution",
    )
    .await;
    assert!(resolution.is_err());
    assert_eq!(
        resolution.unwrap_err().status(),
        laravel::http::StatusCode::UNPROCESSABLE_ENTITY
    );
    Ok(())
}

async fn post_commit_input_snapshot_id(workspace_id: Uuid, root_batch_id: Uuid) -> laravel::Result<Uuid> {
    db::query!(
        "SELECT inputs.input_snapshot_id
         FROM migration_verification_report_inputs inputs
         JOIN migration_verification_reports reports
           ON reports.workspace_id = inputs.workspace_id AND reports.id = inputs.verification_report_id
         WHERE inputs.workspace_id = {workspace_id}
           AND reports.batch_id = {root_batch_id}
           AND reports.verification_type = 'post_commit_verification'
         ORDER BY inputs.position ASC LIMIT 1"
    )
    .scalar()
    .await?
    .ok_or_else(|| laravel::Error::msg("post-commit input snapshot missing"))
}

async fn insert_verification_report_fixture(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    input_snapshot_id: Uuid,
    overall_result: &str,
    critical_count: i32,
    report_hash: String,
) -> laravel::Result<Uuid> {
    let report_id = str::uuid();
    let report_input_id = str::uuid();
    let report_correlation_id = str::uuid();
    db::transaction(async move |tx| {
        db::query!(
            tx,
            "INSERT INTO migration_verification_reports (
                 id, workspace_id, batch_id, verification_type, verifier_version, rules_version,
                 started_at, finished_at, overall_result, critical_count, blocking_count,
                 summary_json, report_sha256, actor_type, correlation_id
             ) VALUES (
                 {report_id}, {workspace_id}, {root_batch_id}, 'post_commit_verification', 'closure-fixture', 'closure-fixture',
                 now(), now(), {overall_result}, {critical_count}, {critical_count},
                 '{{}}'::jsonb, {report_hash}, 'system', {report_correlation_id}
             )"
        )
        .insert()
        .await?;
        db::query!(
            tx,
            "INSERT INTO migration_verification_report_inputs (
                 id, workspace_id, verification_report_id, input_snapshot_id, position
             ) VALUES (
                 {report_input_id}, {workspace_id}, {report_id}, {input_snapshot_id}, 1
             )"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    Ok(report_id)
}

async fn insert_verification_control_fixture(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    report_id: Uuid,
    result: &str,
) -> laravel::Result<Uuid> {
    let control_total_id = str::uuid();
    let control_hash = "c".repeat(64);
    let tolerance_policy = json!({
        "comparison": {
            "report_kind": "journal_count",
            "subject_type": "batch",
            "subject_key": "batch",
            "measure": "debit_total",
            "expected_value": "100.00000000",
            "actual_value": "125.00000000",
            "delta_value": "25.00000000",
        },
    });
    db::query!(
        "INSERT INTO migration_control_totals (
             id, workspace_id, batch_id, verification_report_id, report_kind, subject_type, subject_key, measure,
             expected_value, actual_value, delta_value, canonical_comparison_sha256, tolerance_policy_json, result
         ) VALUES (
             {control_total_id}, {workspace_id}, {root_batch_id}, {report_id}, 'journal_count', 'batch', 'batch', 'debit_total',
             100.00000000, 125.00000000, 25.00000000, {control_hash}, {tolerance_policy}::jsonb, {result}
         )"
    )
    .insert()
    .await?;
    Ok(control_total_id)
}

async fn insert_corrective_batch_fixture(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    operation_scope_key: &str,
    remediates_report_id: Uuid,
) -> laravel::Result<Uuid> {
    let corrective_batch_id = str::uuid();
    let corrective_correlation_id = str::uuid();
    let corrective_config = json!({
        "remediates_verification_report_id": remediates_report_id,
    });
    let corrective_config_hash = "5".repeat(64);
    let idempotency_key = format!("corrective-batch-{operation_scope_key}");
    db::query!(
        "INSERT INTO migration_batches (
             id, workspace_id, batch_kind, parent_batch_id, root_batch_id, import_lane, migration_mode,
             cutoff_date, operation_scope_type, operation_scope_key, functional_currency, timezone, status,
             batch_config_json, batch_config_sha256, idempotency_key, correlation_id, actor_type
         ) VALUES (
             {corrective_batch_id}, {workspace_id}, 'corrective_remediation', {root_batch_id}, {root_batch_id},
             'file_export', 'full_history', CURRENT_DATE, 'corrective_remediation', {operation_scope_key},
             'USD', 'UTC', 'verified', {corrective_config}::jsonb, {corrective_config_hash},
             {idempotency_key}, {corrective_correlation_id}, 'system'
         )"
    )
    .insert()
    .await?;
    Ok(corrective_batch_id)
}

async fn insert_verification_operation_fixture(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    operation_key: &str,
    ordering_index: i32,
    attempt_count: i32,
) -> laravel::Result<Uuid> {
    let operation_id = str::uuid();
    let correlation_id = str::uuid();
    let request_hash = "d".repeat(64);
    db::query!(
        "INSERT INTO migration_operations (
             id, workspace_id, batch_id, operation_key, operation_type, status, ordering_index,
             attempt_count, request_sha256, actor_type, correlation_id
         ) VALUES (
             {operation_id}, {workspace_id}, {root_batch_id}, {operation_key}, 'verify_post_commit', 'failed',
             {ordering_index}, {attempt_count}, {request_hash}, 'system', {correlation_id}
         )"
    )
    .insert()
    .await?;
    Ok(operation_id)
}

async fn insert_verification_report_fixture_with_summary_topology(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    input_snapshot_id: Uuid,
    result: (&str, i32),
    report_hash: String,
    operation_id: Option<Uuid>,
    summary_json: Value,
) -> laravel::Result<Uuid> {
    let (overall_result, critical_count) = result;
    let report_id = str::uuid();
    let report_input_id = str::uuid();
    let report_correlation_id = str::uuid();
    db::transaction(async move |tx| {
        db::query!(
            tx,
            "INSERT INTO migration_verification_reports (
                 id, workspace_id, batch_id, verification_type, verifier_version, rules_version,
                 started_at, finished_at, overall_result, critical_count, blocking_count,
                 summary_json, report_sha256, actor_type, correlation_id, operation_id
             ) VALUES (
                 {report_id}, {workspace_id}, {root_batch_id}, 'post_commit_verification', 'closure-fixture', 'closure-fixture',
                 now(), now(), {overall_result}, {critical_count}, {critical_count},
                 {summary_json}::jsonb, {report_hash}, 'system', {report_correlation_id}, {operation_id}
             )"
        )
        .insert()
        .await?;
        db::query!(
            tx,
            "INSERT INTO migration_verification_report_inputs (
                 id, workspace_id, verification_report_id, input_snapshot_id, position
             ) VALUES (
                 {report_input_id}, {workspace_id}, {report_id}, {input_snapshot_id}, 1
             )"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    Ok(report_id)
}

async fn insert_verification_report_fixture_with_topology(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    input_snapshot_id: Uuid,
    overall_result: &str,
    critical_count: i32,
    report_hash: String,
    topology: (Uuid, i64),
) -> laravel::Result<Uuid> {
    let (operation_id, attempt_count) = topology;
    let summary_json = json!({
        "operation_id": operation_id,
        "attempt_count": attempt_count,
    });
    insert_verification_report_fixture_with_summary_topology(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        (overall_result, critical_count),
        report_hash,
        Some(operation_id),
        summary_json,
    )
    .await
}

async fn insert_verification_exception_fixture(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    report_id: Uuid,
    control_total_id: Option<Uuid>,
    severity: &str,
    reason_code: &str,
    owner_explanation: &str,
) -> laravel::Result<Uuid> {
    let exception_id = str::uuid();
    let correlation_id = str::uuid();
    db::query!(
        "INSERT INTO migration_exceptions (
             id, workspace_id, batch_id, verification_report_id, control_total_id, severity, reason_code, status,
             owner_explanation, actor_type, correlation_id
         ) VALUES (
             {exception_id}, {workspace_id}, {root_batch_id}, {report_id}, {control_total_id}, {severity}, {reason_code}, 'open',
             {owner_explanation}, 'system', {correlation_id}
         )"
    )
    .insert()
    .await?;
    Ok(exception_id)
}

async fn insert_verification_acceptance_fixture(
    workspace_id: Uuid,
    report_id: Uuid,
    report_hash: &str,
    acceptance_scope: &Value,
    signer_user_id: i64,
    reason: &str,
) -> laravel::Result<Uuid> {
    let acceptance_id = str::uuid();
    let correlation_id = str::uuid();
    let scope = acceptance_scope.clone();
    db::query!(
        "INSERT INTO migration_verification_acceptances (
             id, workspace_id, verification_report_id, report_sha256, acceptance_scope_json,
             reason, signer_user_id, signer_capability, correlation_id
         ) VALUES (
             {acceptance_id}, {workspace_id}, {report_id}, {report_hash}, {scope}::jsonb,
             {reason}, {signer_user_id}, 'owner', {correlation_id}
         )"
    )
    .insert()
    .await?;
    Ok(acceptance_id)
}

async fn exception_closure_valid(workspace_id: Uuid, exception_id: Uuid) -> laravel::Result<bool> {
    db::query!("SELECT migration_exception_closure_is_valid({workspace_id}, {exception_id})")
        .scalar()
        .await
        .map(|valid| valid.unwrap_or(false))
}

async fn verification_acceptance_capable(workspace_id: Uuid, exception_id: Uuid) -> laravel::Result<bool> {
    db::query!("SELECT migration_exception_verification_acceptance_evidence_is_capable({workspace_id}, {exception_id})")
        .scalar()
        .await
        .map(|valid| valid.unwrap_or(false))
}

fn verification_acceptance_evidence(
    acceptance_id: Uuid,
    report_id: Uuid,
    report_hash: &str,
    acceptance_scope: &Value,
    reason: &str,
) -> Value {
    json!({
        "acceptance_id": acceptance_id,
        "verification_report_id": report_id,
        "report_sha256": report_hash,
        "acceptance_scope": acceptance_scope,
        "reason": reason,
    })
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_orphaned_acceptance_eligible_critical_cannot_pass_prefreeze(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "pr31-orphan-eligible-critical").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;

    let orphan_exception_id = str::uuid();
    let correlation_id = str::uuid();
    db::query!(
        "INSERT INTO migration_exceptions (
             id, workspace_id, batch_id, severity, reason_code, status, owner_explanation,
             actor_type, correlation_id
         ) VALUES (
             {orphan_exception_id}, {workspace_id}, {root_batch_id}, 'critical', 'parallel_control_total_drift', 'open',
             'malformed legacy critical without immutable comparison or verification evidence', 'system', {correlation_id}
         )"
    )
    .insert()
    .await?;

    let acceptance = resolve_exception_with_evidence(
        workspace_id,
        &user,
        ExceptionResolutionInput {
            workspace_id,
            migration_exception_id: orphan_exception_id,
            actor_user_id: user.id as i64,
            action: "accepted".to_string(),
            exact_exception_version: 1,
            reason: "orphaned malformed critical has no exact immutable evidence to accept".to_string(),
            evidence_json: json!({}),
            idempotency_key: "orphan-critical-acceptance".to_string(),
        },
    )
    .await;
    assert!(acceptance.is_err());
    assert_eq!(
        acceptance.unwrap_err().status(),
        laravel::http::StatusCode::UNPROCESSABLE_ENTITY
    );
    let resolution = resolve_exception_with_evidence(
        workspace_id,
        &user,
        ExceptionResolutionInput {
            workspace_id,
            migration_exception_id: orphan_exception_id,
            actor_user_id: user.id as i64,
            action: "resolved".to_string(),
            exact_exception_version: 1,
            reason: "orphaned malformed critical has no exact immutable evidence to resolve".to_string(),
            evidence_json: json!({"resolution_evidence": {"parallel_comparison_id": str::uuid(), "canonical_comparison_sha256": "0".repeat(64)}}),
            idempotency_key: "orphan-critical-resolution".to_string(),
        },
    )
    .await;
    assert!(resolution.is_err());
    assert_eq!(
        resolution.unwrap_err().status(),
        laravel::http::StatusCode::UNPROCESSABLE_ENTITY
    );

    let freeze = start_cutover(workspace_id, root_batch_id, &user, "orphan-critical-start").await;
    assert!(freeze.is_err());
    assert_eq!(freeze.unwrap_err().status(), laravel::http::StatusCode::CONFLICT);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_self_referenced_failed_verification_report_cannot_close_exception(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "pr31-verification-self-closure").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;

    let input_snapshot_id = post_commit_input_snapshot_id(workspace_id, root_batch_id).await?;
    let report_hash = "f".repeat(64);
    let report_id =
        insert_verification_report_fixture(workspace_id, root_batch_id, input_snapshot_id, "failed", 1, report_hash)
            .await?;
    let exception_id = insert_verification_exception_fixture(
        workspace_id,
        root_batch_id,
        report_id,
        None,
        "critical",
        "journal_sum_mismatch",
        "malformed legacy verification exception",
    )
    .await?;

    let superseded_evidence = json!({
        "resolution": "superseded_verification_passed_or_no_longer_raises_this_exception",
        "resolution_verification_report_id": report_id,
    });
    db::query!(
        "UPDATE migration_exceptions
         SET status = 'resolved', resolution_evidence_json = {superseded_evidence}, version = version + 1, updated_at = now()
         WHERE workspace_id = {workspace_id} AND id = {exception_id}"
    )
    .statement()
    .await?;

    assert!(!exception_closure_valid(workspace_id, exception_id).await?);
    let freeze = start_cutover(workspace_id, root_batch_id, &user, "verification-self-closure-start").await;
    assert!(freeze.is_err());
    assert_eq!(freeze.unwrap_err().status(), laravel::http::StatusCode::CONFLICT);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_verification_supersession_requires_distinct_evaluable_omitting_report(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "pr31-verification-supersession-closure").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;

    let input_snapshot_id = post_commit_input_snapshot_id(workspace_id, root_batch_id).await?;
    let operation_id = insert_verification_operation_fixture(
        workspace_id,
        root_batch_id,
        "verification-supersession-topology",
        900,
        4,
    )
    .await?;
    let original_report_id = insert_verification_report_fixture_with_topology(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        "failed",
        1,
        "a".repeat(64),
        (operation_id, 1),
    )
    .await?;
    let exception_id = insert_verification_exception_fixture(
        workspace_id,
        root_batch_id,
        original_report_id,
        None,
        "critical",
        "journal_sum_mismatch",
        "original failed verification exception",
    )
    .await?;
    let mark_superseded = |resolution_report_id: Uuid| {
        let evidence = json!({
            "resolution": "superseded_verification_passed_or_no_longer_raises_this_exception",
            "resolution_verification_report_id": resolution_report_id,
        });
        async move {
            db::query!(
                "UPDATE migration_exceptions
                 SET status = 'resolved', resolution_evidence_json = {evidence}, version = version + 1, updated_at = now()
                 WHERE workspace_id = {workspace_id} AND id = {exception_id}"
            )
            .statement()
            .await
        }
    };

    let unresolved_report_id = insert_verification_report_fixture_with_topology(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        "unresolved",
        1,
        "b".repeat(64),
        (operation_id, 2),
    )
    .await?;
    mark_superseded(unresolved_report_id).await?;
    assert!(!exception_closure_valid(workspace_id, exception_id).await?);

    let still_raises_report_id = insert_verification_report_fixture_with_topology(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        "failed",
        1,
        "c".repeat(64),
        (operation_id, 3),
    )
    .await?;
    insert_verification_exception_fixture(
        workspace_id,
        root_batch_id,
        still_raises_report_id,
        None,
        "warning",
        "journal_sum_mismatch",
        "same reason and object identity still raises in the later report",
    )
    .await?;
    mark_superseded(still_raises_report_id).await?;
    assert!(!exception_closure_valid(workspace_id, exception_id).await?);

    let omitting_report_id = insert_verification_report_fixture_with_topology(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        "documented_difference",
        1,
        "d".repeat(64),
        (operation_id, 4),
    )
    .await?;
    insert_verification_exception_fixture(
        workspace_id,
        root_batch_id,
        omitting_report_id,
        None,
        "warning",
        "journal_count_mismatch",
        "unrelated later documented exception",
    )
    .await?;
    mark_superseded(omitting_report_id).await?;
    assert!(exception_closure_valid(workspace_id, exception_id).await?);

    let sequenced_report_ids: Vec<Uuid> = db::query!(
        "SELECT id
         FROM migration_verification_reports
         WHERE workspace_id = {workspace_id}
           AND id IN ({original_report_id}, {unresolved_report_id}, {still_raises_report_id}, {omitting_report_id})
         ORDER BY verification_sequence"
    )
    .select_as()
    .await?;
    assert_eq!(
        sequenced_report_ids,
        vec![
            original_report_id,
            unresolved_report_id,
            still_raises_report_id,
            omitting_report_id,
        ]
    );

    let freeze = start_cutover(
        workspace_id,
        root_batch_id,
        &user,
        "verification-supersession-valid-start",
    )
    .await?;
    assert_eq!(freeze.migration_interaction_mode, "cutover_frozen");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_verification_acceptance_scope_controls_exact_exception_closure(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "pr31-acceptance-scope-closure").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;

    let malformed_scope_shape_valid: bool = db::query!(
        "SELECT migration_verification_acceptance_scope_shape_is_valid('\"malformed\"'::jsonb)
            OR migration_verification_acceptance_scope_shape_is_valid('[]'::jsonb)
            OR migration_verification_acceptance_scope_shape_is_valid('null'::jsonb)"
    )
    .scalar()
    .await?
    .unwrap_or(true);
    assert!(!malformed_scope_shape_valid);

    let input_snapshot_id = post_commit_input_snapshot_id(workspace_id, root_batch_id).await?;
    let report_hash = "e".repeat(64);
    let report_id = insert_verification_report_fixture(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        "documented_difference",
        3,
        report_hash.clone(),
    )
    .await?;

    let control_total_id =
        insert_verification_control_fixture(workspace_id, root_batch_id, report_id, "documented_difference").await?;

    let covered_exception_id = insert_verification_exception_fixture(
        workspace_id,
        root_batch_id,
        report_id,
        Some(control_total_id),
        "critical",
        "journal_sum_mismatch",
        "covered documented exception",
    )
    .await?;
    let uncovered_exception_id = insert_verification_exception_fixture(
        workspace_id,
        root_batch_id,
        report_id,
        Some(control_total_id),
        "critical",
        "journal_sum_mismatch",
        "uncovered documented exception",
    )
    .await?;
    let control_exception_id = insert_verification_exception_fixture(
        workspace_id,
        root_batch_id,
        report_id,
        Some(control_total_id),
        "critical",
        "journal_sum_mismatch",
        "control-scoped documented exception",
    )
    .await?;

    let narrow_scope = json!({"exception_ids": [covered_exception_id.to_string().to_uppercase()]});
    let narrow_acceptance_id = insert_verification_acceptance_fixture(
        workspace_id,
        report_id,
        &report_hash,
        &narrow_scope,
        user.id as i64,
        "acceptance scoped only to the covered exception",
    )
    .await?;
    let narrow_evidence = verification_acceptance_evidence(
        narrow_acceptance_id,
        report_id,
        &report_hash,
        &narrow_scope,
        "acceptance scoped only to the covered exception",
    );
    db::query!(
        "UPDATE migration_exceptions
         SET status = 'accepted', resolution_evidence_json = {narrow_evidence}, version = version + 1, updated_at = now()
         WHERE workspace_id = {workspace_id} AND id IN ({covered_exception_id}, {uncovered_exception_id}, {control_exception_id})"
    )
    .statement()
    .await?;

    assert!(exception_closure_valid(workspace_id, covered_exception_id).await?);
    assert!(!exception_closure_valid(workspace_id, uncovered_exception_id).await?);
    assert!(!exception_closure_valid(workspace_id, control_exception_id).await?);
    let narrow_freeze = start_cutover(workspace_id, root_batch_id, &user, "acceptance-scope-narrow-start").await;
    assert!(narrow_freeze.is_err());
    assert_eq!(narrow_freeze.unwrap_err().status(), laravel::http::StatusCode::CONFLICT);

    let control_scope = json!({"control_total_ids": [control_total_id]});
    let control_acceptance_id = insert_verification_acceptance_fixture(
        workspace_id,
        report_id,
        &report_hash,
        &control_scope,
        user.id as i64,
        "acceptance scoped to the exact control total",
    )
    .await?;
    let control_evidence = verification_acceptance_evidence(
        control_acceptance_id,
        report_id,
        &report_hash,
        &control_scope,
        "acceptance scoped to the exact control total",
    );
    db::query!(
        "UPDATE migration_exceptions
         SET resolution_evidence_json = {control_evidence}, version = version + 1, updated_at = now()
         WHERE workspace_id = {workspace_id} AND id = {control_exception_id}"
    )
    .statement()
    .await?;
    assert!(exception_closure_valid(workspace_id, control_exception_id).await?);
    let control_freeze = start_cutover(workspace_id, root_batch_id, &user, "acceptance-scope-control-start").await;
    assert!(control_freeze.is_err());
    assert_eq!(
        control_freeze.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT
    );

    let entire_scope = json!({"scope": "entire_exact_report"});
    let entire_acceptance_id = insert_verification_acceptance_fixture(
        workspace_id,
        report_id,
        &report_hash,
        &entire_scope,
        user.id as i64,
        "acceptance covering the entire exact report",
    )
    .await?;
    let entire_evidence = verification_acceptance_evidence(
        entire_acceptance_id,
        report_id,
        &report_hash,
        &entire_scope,
        "acceptance covering the entire exact report",
    );
    db::query!(
        "UPDATE migration_exceptions
         SET resolution_evidence_json = {entire_evidence}, version = version + 1, updated_at = now()
         WHERE workspace_id = {workspace_id} AND id = {uncovered_exception_id}"
    )
    .statement()
    .await?;
    assert!(exception_closure_valid(workspace_id, uncovered_exception_id).await?);

    let freeze = start_cutover(workspace_id, root_batch_id, &user, "acceptance-scope-entire-start").await?;
    assert_eq!(freeze.migration_interaction_mode, "cutover_frozen");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr31_acceptance_eligible_critical_with_exact_evaluable_evidence_can_recover_during_freeze(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "pr31-feasible-acceptance-recovery").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;

    let input_snapshot_id = post_commit_input_snapshot_id(workspace_id, root_batch_id).await?;
    let report_id = insert_verification_report_fixture(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        "documented_difference",
        1,
        "9".repeat(64),
    )
    .await?;
    let control_total_id =
        insert_verification_control_fixture(workspace_id, root_batch_id, report_id, "documented_difference").await?;
    let exception_id = insert_verification_exception_fixture(
        workspace_id,
        root_batch_id,
        report_id,
        Some(control_total_id),
        "critical",
        "journal_sum_mismatch",
        "acceptance-eligible exact documented journal mismatch",
    )
    .await?;

    let freeze = start_cutover(workspace_id, root_batch_id, &user, "feasible-acceptance-start").await?;
    assert_eq!(freeze.migration_interaction_mode, "cutover_frozen");

    let detail = app
        .get(format!(
            "/w/pr31-feasible-acceptance-recovery/migration/verification-reports/{report_id}"
        ))
        .acting_as(&user)
        .await;
    detail.assert_status(200);
    let detail_json = detail.json();
    let projected = detail_json["exceptions"]
        .as_array()
        .expect("verification detail exceptions")
        .iter()
        .find(|exception| exception["id"] == json!(exception_id))
        .expect("projected exact exception")
        .clone();
    assert_eq!(projected["batch_id"], json!(root_batch_id));
    assert_eq!(projected["root_batch_id"], json!(root_batch_id));
    assert_eq!(projected["verification_report_id"], json!(report_id));
    assert_eq!(projected["verification_report_sha256"], json!("9".repeat(64)));
    assert_eq!(projected["version"], json!(1));
    assert!(projected["resolution_evidence"].is_null());
    assert_eq!(
        projected["linked_exact_evidence"]["verification_report"]["report_sha256"],
        json!("9".repeat(64))
    );
    assert_eq!(projected["linked_exact_evidence"]["parallel_comparisons"], json!([]));
    let exact_exception_version = projected["version"]
        .as_i64()
        .expect("projected exact exception version");

    let resolution = app
        .post(format!(
            "/w/pr31-feasible-acceptance-recovery/migration/exceptions/{exception_id}/resolutions"
        ))
        .acting_as(&user)
        .json(json!({
            "action": "accepted",
            "exact_exception_version": exact_exception_version,
            "reason": "acceptance uses the exact projected exception version",
            "evidence_json": {
                "comparison_sequence": 12345,
                "nested": {
                    "superseded_drift_comparison_sequence": 12344
                }
            },
            "idempotency_key": "feasible-acceptance-resolution"
        }))
        .await;
    resolution.assert_status(201);
    assert_eq!(
        resolution.json()["exception_resolution"]["next_status"],
        json!("accepted")
    );

    let post_resolution_detail = app
        .get(format!(
            "/w/pr31-feasible-acceptance-recovery/migration/verification-reports/{report_id}"
        ))
        .acting_as(&user)
        .await;
    post_resolution_detail.assert_status(200);
    let post_resolution_json = post_resolution_detail.json();
    assert_no_raw_parallel_comparison_sequences(&post_resolution_json);
    let resolved_projection = post_resolution_json["exceptions"]
        .as_array()
        .expect("post-resolution verification exceptions")
        .iter()
        .find(|exception| exception["id"] == json!(exception_id))
        .expect("post-resolution verification exception projection");
    assert_eq!(
        resolved_projection["resolution_evidence"]["linked_exact_evidence"]["verification_report"]["verification_report_id"],
        json!(report_id)
    );
    assert_eq!(
        resolved_projection["resolution_evidence"]["linked_exact_evidence"]["verification_report"]["report_sha256"],
        json!("9".repeat(64))
    );
    assert!(resolved_projection["resolution_evidence"]["user_evidence"].is_object());

    let cutover_report_id = insert_verification_report_fixture(
        workspace_id,
        freeze.cutover_batch_id,
        input_snapshot_id,
        "documented_difference",
        1,
        "8".repeat(64),
    )
    .await?;
    let cutover_control_total_id = insert_verification_control_fixture(
        workspace_id,
        freeze.cutover_batch_id,
        cutover_report_id,
        "documented_difference",
    )
    .await?;
    let cutover_exception_id = insert_verification_exception_fixture(
        workspace_id,
        freeze.cutover_batch_id,
        cutover_report_id,
        Some(cutover_control_total_id),
        "critical",
        "journal_sum_mismatch",
        "cutover-batch exact documented journal mismatch",
    )
    .await?;
    let cutover_resolution = app
        .post(format!(
            "/w/pr31-feasible-acceptance-recovery/migration/exceptions/{cutover_exception_id}/resolutions"
        ))
        .acting_as(&user)
        .json(json!({
            "action": "accepted",
            "exact_exception_version": 1,
            "reason": "acceptance evidence is projected through cutover batch detail",
            "evidence_json": {
                "nested": {
                    "comparison_sequence": 12345,
                    "superseded_drift_comparison_sequence": 12344
                }
            },
            "idempotency_key": "feasible-acceptance-cutover-resolution"
        }))
        .await;
    cutover_resolution.assert_status(201);

    let cutover_batch_detail = app
        .get(format!(
            "/w/pr31-feasible-acceptance-recovery/migration/batches/{}",
            freeze.cutover_batch_id
        ))
        .acting_as(&user)
        .await;
    cutover_batch_detail.assert_status(200);
    let cutover_batch_json = cutover_batch_detail.json();
    let exception_resolutions = &cutover_batch_json["cutover_evidence"]["exception_resolutions"];
    assert_no_raw_parallel_comparison_sequences(exception_resolutions);
    let projected_cutover_resolution = exception_resolutions
        .as_array()
        .expect("cutover exception resolutions")
        .iter()
        .find(|resolution| resolution["migration_exception_id"] == json!(cutover_exception_id))
        .expect("projected cutover exception resolution");
    assert_eq!(
        projected_cutover_resolution["evidence_json"]["linked_exact_evidence"]["verification_report"]["verification_report_id"],
        json!(cutover_report_id)
    );
    assert_eq!(
        projected_cutover_resolution["evidence_json"]["linked_exact_evidence"]["verification_report"]["report_sha256"],
        json!("8".repeat(64))
    );
    assert!(projected_cutover_resolution["evidence_json"]["user_evidence"]["nested"].is_object());

    assert!(exception_closure_valid(workspace_id, exception_id).await?);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr118_reviewer_verification_backfill_must_preserve_retry_order_when_transaction_start_inverted(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, _user, root_batch_id) =
        prepare_verified_parallel_root(&app, "pr118-reviewer-sequence-backfill-order").await?;
    let input_snapshot_id = post_commit_input_snapshot_id(workspace_id, root_batch_id).await?;
    let original_report_id = str::uuid();
    let retry_report_id = str::uuid();
    let original_input_id = str::uuid();
    let retry_input_id = str::uuid();
    let correlation_id = str::uuid();
    let original_hash = "a".repeat(64);
    let retry_hash = "b".repeat(64);
    let operation_id = insert_verification_operation_fixture(
        workspace_id,
        root_batch_id,
        "inverted-transaction-start-verification",
        950,
        2,
    )
    .await?;
    let original_summary = json!({
        "operation_id": operation_id,
        "attempt_count": 1,
    });
    let retry_summary = json!({
        "operation_id": operation_id,
        "attempt_count": 2,
    });

    db::transaction(async move |tx| {
        db::query!(
            tx,
            "INSERT INTO migration_verification_reports (
                 id, workspace_id, batch_id, verification_type, verifier_version, rules_version,
                 started_at, finished_at, overall_result, critical_count, blocking_count,
                 summary_json, report_sha256, actor_type, correlation_id, created_at
             ) VALUES (
                 {original_report_id}, {workspace_id}, {root_batch_id}, 'post_commit_verification', 'closure-fixture', 'closure-fixture',
                 now(), now(), 'failed', 1, 1,
                 {original_summary}::jsonb, {original_hash}, 'system', {correlation_id}, now() + interval '2 seconds'
             )"
        )
        .insert()
        .await?;
        db::query!(
            tx,
            "INSERT INTO migration_verification_report_inputs (
                 id, workspace_id, verification_report_id, input_snapshot_id, position
             ) VALUES ({original_input_id}, {workspace_id}, {original_report_id}, {input_snapshot_id}, 1)"
        )
        .insert()
        .await?;
        db::query!(
            tx,
            "INSERT INTO migration_verification_reports (
                 id, workspace_id, batch_id, verification_type, verifier_version, rules_version,
                 started_at, finished_at, overall_result, critical_count, blocking_count,
                 summary_json, report_sha256, actor_type, correlation_id, created_at
             ) VALUES (
                 {retry_report_id}, {workspace_id}, {root_batch_id}, 'post_commit_verification', 'closure-fixture', 'closure-fixture',
                 now(), now(), 'documented_difference', 0, 0,
                 {retry_summary}::jsonb, {retry_hash}, 'system', {correlation_id}, now() + interval '1 second'
             )"
        )
        .insert()
        .await?;
        db::query!(
            tx,
            "INSERT INTO migration_verification_report_inputs (
                 id, workspace_id, verification_report_id, input_snapshot_id, position
             ) VALUES ({retry_input_id}, {workspace_id}, {retry_report_id}, {input_snapshot_id}, 1)"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;

    let ordered_ids: Vec<Uuid> = db::query!(
        "SELECT id
         FROM migration_verification_report_topology_order()
         WHERE id IN ({original_report_id}, {retry_report_id})
         ORDER BY sequence"
    )
    .select_as()
    .await?;
    assert_eq!(ordered_ids, vec![original_report_id, retry_report_id]);

    db::query!(
        "CREATE TEMPORARY TABLE migration_topology_unique_backfill_probe (
             id TEXT PRIMARY KEY,
             verification_type TEXT NOT NULL,
             verification_sequence BIGINT NOT NULL UNIQUE
         )"
    )
    .statement()
    .await?;
    db::query!(
        "INSERT INTO migration_topology_unique_backfill_probe
         VALUES ('pre', 'pre_commit_validation', 1), ('post', 'post_commit_verification', 2)"
    )
    .statement()
    .await?;
    db::query!(
        "UPDATE migration_topology_unique_backfill_probe probe
         SET verification_sequence = -ordered.sequence
         FROM (
             SELECT id, row_number() OVER (ORDER BY verification_type, id) AS sequence
             FROM migration_topology_unique_backfill_probe
         ) ordered
         WHERE probe.id = ordered.id"
    )
    .statement()
    .await?;
    db::query!(
        "UPDATE migration_topology_unique_backfill_probe probe
         SET verification_sequence = ordered.sequence
         FROM (
             SELECT id, row_number() OVER (ORDER BY verification_type, id) AS sequence
             FROM migration_topology_unique_backfill_probe
         ) ordered
         WHERE probe.id = ordered.id"
    )
    .statement()
    .await?;
    let staged_swap_order: Vec<String> =
        db::query!("SELECT id FROM migration_topology_unique_backfill_probe ORDER BY verification_sequence")
            .select_as()
            .await?;
    db::query!("DROP TABLE migration_topology_unique_backfill_probe")
        .statement()
        .await?;
    assert_eq!(staged_swap_order, vec!["post".to_string(), "pre".to_string()]);

    let causal_order: bool = db::query!(
        "SELECT migration_verification_report_causally_postdates({workspace_id}, {original_report_id}, {retry_report_id})"
    )
    .scalar()
    .await?
    .unwrap_or(false);
    assert!(causal_order);

    let exception_id = insert_verification_exception_fixture(
        workspace_id,
        root_batch_id,
        original_report_id,
        None,
        "critical",
        "journal_sum_mismatch",
        "original inverted-transaction-start exception",
    )
    .await?;
    let superseded_evidence = json!({
        "resolution": "superseded_verification_passed_or_no_longer_raises_this_exception",
        "resolution_verification_report_id": retry_report_id,
    });
    db::query!(
        "UPDATE migration_exceptions
         SET status = 'resolved', resolution_evidence_json = {superseded_evidence}, version = version + 1, updated_at = now()
         WHERE workspace_id = {workspace_id} AND id = {exception_id}"
    )
    .statement()
    .await?;
    assert!(exception_closure_valid(workspace_id, exception_id).await?);

    let corrective_batch_id =
        insert_corrective_batch_fixture(workspace_id, root_batch_id, "ordering-remediation", original_report_id)
            .await?;
    let remediation_operation_key = format!("verify-post-commit-remediation-{corrective_batch_id}");
    let remediation_operation_id =
        insert_verification_operation_fixture(workspace_id, root_batch_id, &remediation_operation_key, 901, 1).await?;
    let remediation_report_id = insert_verification_report_fixture_with_topology(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        "documented_difference",
        0,
        "3".repeat(64),
        (remediation_operation_id, 1),
    )
    .await?;
    let remediation_causal_order: bool = db::query!(
        "SELECT migration_verification_report_causally_postdates({workspace_id}, {original_report_id}, {remediation_report_id})"
    )
    .scalar()
    .await?
    .unwrap_or(false);
    assert!(remediation_causal_order);

    let ambiguous_original_id = insert_verification_report_fixture(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        "failed",
        1,
        "2".repeat(64),
    )
    .await?;
    let ambiguous_retry_id = insert_verification_report_fixture(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        "documented_difference",
        1,
        "1".repeat(64),
    )
    .await?;
    let ambiguous_exception_id = insert_verification_exception_fixture(
        workspace_id,
        root_batch_id,
        ambiguous_original_id,
        None,
        "critical",
        "journal_sum_mismatch",
        "ambiguous legacy exception without retry topology",
    )
    .await?;
    let ambiguous_evidence = json!({
        "resolution": "superseded_verification_passed_or_no_longer_raises_this_exception",
        "resolution_verification_report_id": ambiguous_retry_id,
    });
    db::query!(
        "UPDATE migration_exceptions
         SET status = 'resolved', resolution_evidence_json = {ambiguous_evidence}, version = version + 1, updated_at = now()
         WHERE workspace_id = {workspace_id} AND id = {ambiguous_exception_id}"
    )
    .statement()
    .await?;
    assert!(!exception_closure_valid(workspace_id, ambiguous_exception_id).await?);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr118_reviewer_passed_verification_report_must_not_be_acceptance_evidence_for_critical_exception(
    app: Application,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "pr118-reviewer-passed-report-acceptance").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;

    let input_snapshot_id = post_commit_input_snapshot_id(workspace_id, root_batch_id).await?;
    let report_id = insert_verification_report_fixture(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        "passed",
        0,
        "7".repeat(64),
    )
    .await?;
    let control_total_id =
        insert_verification_control_fixture(workspace_id, root_batch_id, report_id, "documented_difference").await?;
    let exception_id = insert_verification_exception_fixture(
        workspace_id,
        root_batch_id,
        report_id,
        Some(control_total_id),
        "critical",
        "journal_sum_mismatch",
        "malformed legacy critical attached to a passed verification report",
    )
    .await?;
    assert!(!verification_acceptance_capable(workspace_id, exception_id).await?);
    let passed_acceptance = resolve_exception(
        workspace_id,
        exception_id,
        &user,
        "accepted",
        1,
        "passed-report-acceptance-resolution",
    )
    .await;
    assert!(passed_acceptance.is_err());
    assert_eq!(
        passed_acceptance.unwrap_err().status(),
        laravel::http::StatusCode::UNPROCESSABLE_ENTITY
    );

    let missing_control_exception_id = insert_verification_exception_fixture(
        workspace_id,
        root_batch_id,
        report_id,
        None,
        "critical",
        "journal_sum_mismatch",
        "malformed legacy critical missing exact control linkage",
    )
    .await?;
    assert!(!verification_acceptance_capable(workspace_id, missing_control_exception_id).await?);

    let other_report_id = insert_verification_report_fixture(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        "documented_difference",
        1,
        "8".repeat(64),
    )
    .await?;
    let wrong_control_total_id =
        insert_verification_control_fixture(workspace_id, root_batch_id, other_report_id, "documented_difference")
            .await?;
    let wrong_control_exception_id = insert_verification_exception_fixture(
        workspace_id,
        root_batch_id,
        report_id,
        Some(wrong_control_total_id),
        "critical",
        "journal_sum_mismatch",
        "malformed legacy critical linked to a control in another report",
    )
    .await?;
    assert!(!verification_acceptance_capable(workspace_id, wrong_control_exception_id).await?);

    let wrong_shape_control_total_id = str::uuid();
    let wrong_shape_control_hash = "5".repeat(64);
    db::query!(
        "INSERT INTO migration_control_totals (
             id, workspace_id, batch_id, verification_report_id, report_kind, subject_type, subject_key, measure,
             canonical_comparison_sha256, tolerance_policy_json, result
         ) VALUES (
             {wrong_shape_control_total_id}, {workspace_id}, {root_batch_id}, {other_report_id}, 'journal_count', 'batch', 'batch', 'count',
             {wrong_shape_control_hash}, '{{}}'::jsonb, 'documented_difference'
         )"
    )
    .insert()
    .await?;
    let wrong_shape_exception_id = insert_verification_exception_fixture(
        workspace_id,
        root_batch_id,
        other_report_id,
        Some(wrong_shape_control_total_id),
        "critical",
        "journal_sum_mismatch",
        "malformed legacy critical linked to a differently measuring control",
    )
    .await?;
    assert!(!verification_acceptance_capable(workspace_id, wrong_shape_exception_id).await?);

    let failed_report_id = insert_verification_report_fixture(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        "failed",
        1,
        "6".repeat(64),
    )
    .await?;
    let corrective_batch_id = insert_corrective_batch_fixture(
        workspace_id,
        root_batch_id,
        "passed-report-remediation",
        failed_report_id,
    )
    .await?;
    let remediation_report_id = str::uuid();
    let remediation_input_id = str::uuid();
    let remediation_correlation_id = str::uuid();
    let remediation_hash = "4".repeat(64);
    db::transaction(async move |tx| {
        db::query!(
            tx,
            "INSERT INTO migration_verification_reports (
                 id, workspace_id, batch_id, verification_type, verifier_version, rules_version,
                 started_at, finished_at, overall_result, critical_count, blocking_count,
                 summary_json, report_sha256, actor_type, correlation_id,
                 corrective_remediation_batch_id, remediates_verification_report_id
             ) VALUES (
                 {remediation_report_id}, {workspace_id}, {root_batch_id}, 'post_commit_verification', 'closure-fixture', 'closure-fixture',
                 now(), now(), 'passed_with_remediation', 0, 0,
                 '{{}}'::jsonb, {remediation_hash}, 'system', {remediation_correlation_id},
                 {corrective_batch_id}, {failed_report_id}
             )"
        )
        .insert()
        .await?;
        db::query!(
            tx,
            "INSERT INTO migration_verification_report_inputs (
                 id, workspace_id, verification_report_id, input_snapshot_id, position
             ) VALUES ({remediation_input_id}, {workspace_id}, {remediation_report_id}, {input_snapshot_id}, 1)"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    let remediation_control_total_id = insert_verification_control_fixture(
        workspace_id,
        root_batch_id,
        remediation_report_id,
        "documented_difference",
    )
    .await?;
    let remediation_exception_id = insert_verification_exception_fixture(
        workspace_id,
        root_batch_id,
        remediation_report_id,
        Some(remediation_control_total_id),
        "critical",
        "journal_sum_mismatch",
        "malformed legacy critical attached to a passed-with-remediation report",
    )
    .await?;
    assert!(!verification_acceptance_capable(workspace_id, remediation_exception_id).await?);
    let remediation_acceptance = resolve_exception(
        workspace_id,
        remediation_exception_id,
        &user,
        "accepted",
        1,
        "passed-with-remediation-acceptance-resolution",
    )
    .await;
    assert!(remediation_acceptance.is_err());
    assert_eq!(
        remediation_acceptance.unwrap_err().status(),
        laravel::http::StatusCode::UNPROCESSABLE_ENTITY
    );

    let freeze = start_cutover(workspace_id, root_batch_id, &user, "passed-report-acceptance-start").await;
    assert!(freeze.is_err());
    assert_eq!(freeze.unwrap_err().status(), laravel::http::StatusCode::CONFLICT);
    Ok(())
}

async fn assert_conflicting_remediation_operation_identity_fails_closed(
    app: &Application,
    probe_label: &str,
    conflicting_operation_id: String,
) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(app, probe_label).await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;

    let input_snapshot_id = post_commit_input_snapshot_id(workspace_id, root_batch_id).await?;
    let original_report_id = insert_verification_report_fixture(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        "failed",
        1,
        "a".repeat(64),
    )
    .await?;
    let exception_id = insert_verification_exception_fixture(
        workspace_id,
        root_batch_id,
        original_report_id,
        None,
        "critical",
        "mapping_validation_failed",
        "original proof failure requiring causal supersession evidence",
    )
    .await?;

    let corrective_scope_key = format!("{probe_label}-corrective");
    let corrective_batch_id =
        insert_corrective_batch_fixture(workspace_id, root_batch_id, &corrective_scope_key, original_report_id).await?;
    let remediation_operation_key = format!("verify-post-commit-remediation-{corrective_batch_id}");
    let remediation_operation_id =
        insert_verification_operation_fixture(workspace_id, root_batch_id, &remediation_operation_key, 920, 1).await?;

    let resolution_report_id = str::uuid();
    let resolution_input_id = str::uuid();
    let resolution_correlation_id = str::uuid();
    let resolution_hash = "b".repeat(64);
    let conflicting_summary = json!({
        "operation_id": conflicting_operation_id.clone(),
        "attempt_count": 1,
    });
    let resolution_hash_for_insert = resolution_hash.clone();
    db::transaction(async move |tx| {
        db::query!(
            tx,
            "INSERT INTO migration_verification_reports (
                 id, workspace_id, batch_id, verification_type, verifier_version, rules_version,
                 started_at, finished_at, overall_result, critical_count, blocking_count,
                 summary_json, report_sha256, actor_type, correlation_id, operation_id
             ) VALUES (
                 {resolution_report_id}, {workspace_id}, {root_batch_id}, 'post_commit_verification', 'closure-fixture', 'closure-fixture',
                 now(), now(), 'documented_difference', 0, 0,
                 {conflicting_summary}::jsonb, {resolution_hash_for_insert}, 'system', {resolution_correlation_id}, {remediation_operation_id}
             )"
        )
        .insert()
        .await?;
        db::query!(
            tx,
            "INSERT INTO migration_verification_report_inputs (
                 id, workspace_id, verification_report_id, input_snapshot_id, position
             ) VALUES ({resolution_input_id}, {workspace_id}, {resolution_report_id}, {input_snapshot_id}, 1)"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;

    let entire_scope = json!({"scope": "entire_exact_report"});
    insert_verification_acceptance_fixture(
        workspace_id,
        resolution_report_id,
        &resolution_hash,
        &entire_scope,
        user.id as i64,
        "acceptance making the conflicting remediation report operationally acceptable",
    )
    .await?;

    let superseded_evidence = json!({
        "resolution": "superseded_verification_passed_or_no_longer_raises_this_exception",
        "resolution_verification_report_id": resolution_report_id,
    });
    db::query!(
        "UPDATE migration_exceptions
         SET status = 'resolved', resolution_evidence_json = {superseded_evidence}, version = version + 1, updated_at = now()
         WHERE workspace_id = {workspace_id} AND id = {exception_id}"
    )
    .statement()
    .await?;
    let closure_valid = exception_closure_valid(workspace_id, exception_id).await?;
    eprintln!(
        "conflict probe closure state: exception={}, original_report={}, resolution_report={}, linked_operation={}, conflicting_summary_operation={}, closure_valid={}",
        exception_id,
        original_report_id,
        resolution_report_id,
        remediation_operation_id,
        conflicting_operation_id,
        closure_valid
    );
    let start_scope_key = format!("{probe_label}-start");
    let freeze = start_cutover(workspace_id, root_batch_id, &user, &start_scope_key).await;
    if !closure_valid {
        let Err(error) = freeze else {
            panic!("conflicting remediation operation identity passed prefreeze without valid closure");
        };
        assert_eq!(error.status(), laravel::http::StatusCode::CONFLICT);
        return Ok(());
    }
    let frozen = freeze.expect("freeze outcome checked");
    panic!(
        "conflicting remediation operation identity closed exception and passed prefreeze: exception={}, original_report={}, resolution_report={}, linked_operation={}, conflicting_summary_operation={}, closure_valid={}, freeze_batch={}",
        exception_id,
        original_report_id,
        resolution_report_id,
        remediation_operation_id,
        conflicting_operation_id,
        closure_valid,
        frozen.cutover_batch_id
    );
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr118_reviewer_conflicting_remediation_operation_identity_must_fail_closed(
    app: Application,
) -> laravel::Result<()> {
    assert_conflicting_remediation_operation_identity_fails_closed(
        &app,
        "pr118-reviewer-remediation-operation-valid-uuid-conflict",
        str::uuid().to_string(),
    )
    .await
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr118_reviewer_malformed_remediation_operation_identity_must_fail_closed(
    app: Application,
) -> laravel::Result<()> {
    assert_conflicting_remediation_operation_identity_fails_closed(
        &app,
        "pr118-reviewer-remediation-operation-malformed",
        "not-a-valid-operation-id".to_string(),
    )
    .await
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr118_reviewer_zero_attempt_count_must_not_be_causal_topology(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "pr118-reviewer-zero-attempt-topology").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;

    let input_snapshot_id = post_commit_input_snapshot_id(workspace_id, root_batch_id).await?;
    let operation_id =
        insert_verification_operation_fixture(workspace_id, root_batch_id, "zero-attempt-topology", 930, 1).await?;
    let original_report_id = insert_verification_report_fixture_with_topology(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        "failed",
        1,
        "a".repeat(64),
        (operation_id, 0),
    )
    .await?;
    let exception_id = insert_verification_exception_fixture(
        workspace_id,
        root_batch_id,
        original_report_id,
        None,
        "critical",
        "mapping_validation_failed",
        "original proof failure with impossible zero attempt topology",
    )
    .await?;
    let resolution_report_id = insert_verification_report_fixture_with_topology(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        "documented_difference",
        0,
        "b".repeat(64),
        (operation_id, 1),
    )
    .await?;
    let superseded_evidence = json!({
        "resolution": "superseded_verification_passed_or_no_longer_raises_this_exception",
        "resolution_verification_report_id": resolution_report_id,
    });
    db::query!(
        "UPDATE migration_exceptions
         SET status = 'resolved', resolution_evidence_json = {superseded_evidence}, version = version + 1, updated_at = now()
         WHERE workspace_id = {workspace_id} AND id = {exception_id}"
    )
    .statement()
    .await?;
    let closure_valid = exception_closure_valid(workspace_id, exception_id).await?;
    eprintln!(
        "zero-attempt probe closure state: exception={}, original_report={}, resolution_report={}, operation={}, closure_valid={}",
        exception_id, original_report_id, resolution_report_id, operation_id, closure_valid
    );
    let freeze = start_cutover(workspace_id, root_batch_id, &user, "zero-attempt-topology-start").await;
    if !closure_valid {
        let Err(error) = freeze else {
            panic!("zero-attempt topology passed prefreeze without valid closure");
        };
        assert_eq!(error.status(), laravel::http::StatusCode::CONFLICT);
        return Ok(());
    }
    let frozen = freeze.expect("freeze outcome checked");
    panic!(
        "impossible zero attempt topology closed exception and passed prefreeze: exception={}, original_report={}, resolution_report={}, operation={}, closure_valid={}, freeze_batch={}",
        exception_id, original_report_id, resolution_report_id, operation_id, closure_valid, frozen.cutover_batch_id
    );
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn malformed_attempt_count_topology_is_not_absent_causal_evidence(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_verified_parallel_root(&app, "malformed-attempt-count-topology").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;

    let input_snapshot_id = post_commit_input_snapshot_id(workspace_id, root_batch_id).await?;
    let operation_id =
        insert_verification_operation_fixture(workspace_id, root_batch_id, "malformed-attempt-topology", 931, 2)
            .await?;
    let original_report_id = insert_verification_report_fixture_with_topology(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        "failed",
        1,
        "a".repeat(64),
        (operation_id, 1),
    )
    .await?;
    let resolution_report_id = insert_verification_report_fixture_with_topology(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        "documented_difference",
        0,
        "b".repeat(64),
        (operation_id, 2),
    )
    .await?;
    let valid_causal_order: bool = db::query!(
        "SELECT migration_verification_report_causally_postdates({workspace_id}, {original_report_id}, {resolution_report_id})"
    )
    .scalar()
    .await?
    .unwrap_or(false);
    assert!(valid_causal_order);

    let malformed_original_attempts = [json!(-1), json!("one"), json!(null), json!(1.5)];
    for (index, malformed_attempt) in malformed_original_attempts.into_iter().enumerate() {
        let malformed_summary = json!({
            "operation_id": operation_id,
            "attempt_count": malformed_attempt,
        });
        let malformed_original_report_id = insert_verification_report_fixture_with_summary_topology(
            workspace_id,
            root_batch_id,
            input_snapshot_id,
            ("failed", 1),
            format!("{:064x}", index + 16),
            Some(operation_id),
            malformed_summary,
        )
        .await?;
        let malformed_original_causal_order: bool = db::query!(
            "SELECT migration_verification_report_causally_postdates({workspace_id}, {malformed_original_report_id}, {resolution_report_id})"
        )
        .scalar()
        .await?
        .unwrap_or(false);
        assert!(!malformed_original_causal_order);
    }

    let malformed_resolution_summary = json!({
        "operation_id": operation_id,
        "attempt_count": "2",
    });
    let malformed_resolution_report_id = insert_verification_report_fixture_with_summary_topology(
        workspace_id,
        root_batch_id,
        input_snapshot_id,
        ("documented_difference", 0),
        "f".repeat(64),
        Some(operation_id),
        malformed_resolution_summary,
    )
    .await?;
    let malformed_resolution_causal_order: bool = db::query!(
        "SELECT migration_verification_report_causally_postdates({workspace_id}, {original_report_id}, {malformed_resolution_report_id})"
    )
    .scalar()
    .await?
    .unwrap_or(false);
    assert!(!malformed_resolution_causal_order);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn malformed_terminal_archive_is_recoverable_by_exact_supersession(app: Application) -> laravel::Result<()> {
    let slug = "malformed-terminal-archive-recovery";
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, slug).await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;
    let cutover = start_cutover(workspace_id, root_batch_id, &user, "malformed-archive-start").await?;

    // A truncated upload parses as a quarantined snapshot rather than an error, so it is
    // stored as the frozen workspace's terminal archive.
    let good_bytes = full_fixture_zip();
    let truncated_bytes = good_bytes[..good_bytes.len() / 2].to_vec();
    let malformed = import_final_archive(
        workspace_id,
        root_batch_id,
        &user,
        "malformed-archive-import",
        truncated_bytes,
    )
    .await?;
    assert!(
        malformed.quarantined_count > 0,
        "a truncated ZIP must be quarantined, not trusted"
    );

    let failed = verify_final(workspace_id, malformed.batch_id, &user, "malformed-archive-verify").await?;
    assert_eq!(failed.overall_result, "failed");
    assert!(failed.exception_count > 0);

    let plain_reimport = import_final_archive(
        workspace_id,
        root_batch_id,
        &user,
        "malformed-archive-plain-reimport",
        good_bytes.clone(),
    )
    .await;
    assert_eq!(
        plain_reimport.unwrap_err().status(),
        laravel::http::StatusCode::CONFLICT,
        "a second plain import stays refused; recovery must go through exact supersession"
    );

    let replacement = supersede_final_archive(
        workspace_id,
        root_batch_id,
        malformed.batch_id,
        &user,
        WorkspaceRole::Owner,
        "malformed-archive-supersession",
        good_bytes,
    )
    .await?;
    assert_eq!(replacement.superseded_final_archive_batch_id, Some(malformed.batch_id));
    assert_eq!(replacement.quarantined_count, 0);

    let replacement_verification = verify_final(
        workspace_id,
        replacement.batch_id,
        &user,
        "malformed-archive-replacement-verify",
    )
    .await?;
    assert_eq!(replacement_verification.overall_result, "passed");
    assert_eq!(replacement_verification.batch_status, "verified");

    Box::pin(complete_terminal_recovery_cutover(
        workspace_id,
        cutover.cutover_batch_id,
        replacement.batch_id,
        replacement.artifact_id,
        replacement.payload_sha256.clone(),
        replacement.canonical_snapshot_sha256.clone(),
        replacement.member_count,
        replacement_verification.verification_report_id,
        &user,
        "malformed-archive-recovery",
    ))
    .await?;
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr_d_elapsed_parallel_run_blocks_backfilled_and_incomplete_windows(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "pr-d-elapsed-q4").await?;
    activate(workspace_id, root_batch_id, &user).await?;

    // Immediately submitting 4 historical weekly + 1 monthly windows on the day of activation
    // must NOT satisfy Q4 elapsed parallel-run gating.
    for (index, start, end) in [(1, 1, 7), (2, 8, 14), (3, 15, 21), (4, 22, 28)] {
        let import = import_delta(
            workspace_id,
            root_batch_id,
            &user,
            &format!("backfilled-weekly-{index}"),
            parallel_fixture_zip("100.12345678", "Customer deposit"),
            nov(start),
            nov(end),
            Some("backfilled-weekly"),
        )
        .await?;
        let comparison = compare(workspace_id, import.batch_id, &user).await?;
        assert_eq!(comparison.drift_classification, "none");
    }
    let monthly = import_delta(
        workspace_id,
        root_batch_id,
        &user,
        "backfilled-monthly",
        parallel_fixture_zip("100.12345678", "Customer deposit"),
        nov(1),
        nov(30),
        Some("backfilled-monthly"),
    )
    .await?;
    let monthly_cmp = compare(workspace_id, monthly.batch_id, &user).await?;
    assert_eq!(monthly_cmp.drift_classification, "none");

    let blocked = start_cutover(workspace_id, root_batch_id, &user, "pr-d-backfilled-start").await;
    assert!(
        blocked.is_err(),
        "backfilled historical windows recorded immediately after shadow activation must not pass Q4 cutover freeze"
    );

    // Once shadow activation actually preceded the elapsed Nov 2026 windows, cutover freeze succeeds.
    seed_elapsed_shadow_activation_for_nov_2026(workspace_id, root_batch_id, &user).await?;
    let cutover = start_cutover(workspace_id, root_batch_id, &user, "pr-d-elapsed-start").await?;
    assert_eq!(cutover.migration_interaction_mode, "cutover_frozen");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_cutover_does_not_start_while_rows_of_later_files_are_not_in_books(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) = prepare_verified_parallel_root(&app, "later-rows").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    import_q4_proof(workspace_id, root_batch_id, &user).await?;
    for (key, start, bank) in [
        ("later-rows-month", 1, two_row_bank_csv(false)),
        ("later-rows-days", 29, two_row_bank_csv(true)),
    ] {
        let import = import_delta(
            workspace_id,
            root_batch_id,
            &user,
            key,
            parallel_fixture_zip_with_bank(bank),
            nov(start),
            nov(30),
            Some(key),
        )
        .await?;
        let comparison = compare(workspace_id, import.batch_id, &user).await?;
        let exceptions: Vec<(Uuid, i64)> = db::query!(
            "SELECT exceptions.id, exceptions.version
             FROM migration_parallel_comparison_exceptions links
             JOIN migration_exceptions exceptions
               ON exceptions.workspace_id = links.workspace_id AND exceptions.id = links.migration_exception_id
             WHERE links.workspace_id = {workspace_id} AND links.comparison_id = {comparison.comparison_id}"
        )
        .select_as()
        .await?;
        for (exception_id, version) in exceptions {
            resolve_exception(
                workspace_id,
                exception_id,
                &user,
                "accepted",
                version,
                &format!("accept-{exception_id}"),
            )
            .await?;
        }
    }

    let refused = start_cutover(workspace_id, root_batch_id, &user, "later-rows-start")
        .await
        .expect_err("the books do not have the row of the later files");
    assert_eq!(refused.status(), laravel::http::StatusCode::CONFLICT);
    let message = refused.to_string();
    assert!(
        message.starts_with("1 row of the later QuickBooks files is not in Books."),
        "{message}"
    );
    assert!(
        message.contains("cannot yet take over rows that were entered in QuickBooks after the import"),
        "{message}"
    );
    assert!(message.contains("QuickBooks stays the official record"), "{message}");
    assert!(!message.contains("new workspace"), "{message}");
    let mode: Option<String> = db::query!(
        "SELECT migration_interaction_mode FROM workspace_migration_states WHERE workspace_id = {workspace_id}"
    )
    .scalar()
    .await?;
    assert_eq!(mode.as_deref(), Some("quickbooks_authoritative_shadow"));

    // A corrected file of the same period replaces the earlier file.
    for (key, start) in [("later-rows-month-again", 1), ("later-rows-days-again", 29)] {
        let import = import_delta(
            workspace_id,
            root_batch_id,
            &user,
            key,
            parallel_fixture_zip("100.12345678", "Customer deposit"),
            nov(start),
            nov(30),
            Some(key),
        )
        .await?;
        compare(workspace_id, import.batch_id, &user).await?;
    }
    let started = start_cutover(workspace_id, root_batch_id, &user, "later-rows-start").await?;
    let readiness = verify_final(workspace_id, started.cutover_batch_id, &user, "later-rows-readiness").await?;
    let point: Option<serde_json::Value> = db::query!(
        "SELECT tolerance_policy_json FROM migration_control_totals
         WHERE workspace_id = {workspace_id} AND verification_report_id = {readiness.verification_report_id}
           AND subject_key = 'later_rows_in_books'"
    )
    .scalar()
    .await?;
    let point = point.expect("readiness point");
    assert_eq!(point["passed"], json!(true));
    assert_eq!(point["detail"]["rows_not_in_books"], json!(0));
    Ok(())
}

async fn insert_passed_precommit_report(workspace_id: Uuid, batch_id: Uuid) -> laravel::Result<()> {
    let input_snapshot = str::uuid();
    let report = str::uuid();
    let correlation_id = str::uuid();
    let snapshot_hash = dependency_input_sha256(&json!({"test": "parallel-run-input"}));
    let report_hash = dependency_input_sha256(&json!({"test": "parallel-run-report"}));
    db::transaction(async move |tx| {
        db::query!(
            tx,
            "INSERT INTO migration_verification_input_snapshots (
                 id, workspace_id, batch_id, canonical_inputs_json, object_chain_heads_json,
                 mapping_decisions_json, effective_target_links_json, target_references_json,
                 verifier_version, rule_version, schema_version, canonical_snapshot_sha256,
                 actor_type, correlation_id
             ) VALUES (
                 {input_snapshot}, {workspace_id}, {batch_id}, '{{}}'::jsonb, '[]'::jsonb,
                 '[]'::jsonb, '[]'::jsonb, '[]'::jsonb,
                 'test', 'test', 'test', {snapshot_hash}, 'system', {correlation_id}
             )"
        )
        .insert()
        .await?;
        db::query!(
            tx,
            "INSERT INTO migration_verification_reports (
                 id, workspace_id, batch_id, verification_type, verifier_version, rules_version,
                 started_at, finished_at, overall_result, critical_count, blocking_count,
                 summary_json, report_sha256, actor_type, correlation_id
             ) VALUES (
                 {report}, {workspace_id}, {batch_id}, 'pre_commit_validation', 'test', 'test',
                 now(), now(), 'passed', 0, 0,
                 '{{}}'::jsonb, {report_hash}, 'system', {correlation_id}
             )"
        )
        .insert()
        .await?;
        db::query!(
            tx,
            "INSERT INTO migration_verification_report_inputs (
                 id, workspace_id, verification_report_id, input_snapshot_id, position
             ) VALUES (gen_random_uuid(), {workspace_id}, {report}, {input_snapshot}, 1)"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await
}

/// The opening balance is of 30 November. JE-9 is dated later, so it is in neither the opening balance nor the ledger.
fn opening_fixture_with_later_journal() -> Vec<u8> {
    let journal = format!(
        "{}{}",
        journal_csv(),
        concat!(
            "2026-12-05,Journal,JE-9,Later,Cash on Hand,40,,,,,,posted,\n",
            "2026-12-05,Journal,JE-9,Later,Sales Revenue - Vatable,,40,,,,,posted,\n"
        )
    );
    zip_files(vec![
        ("Accounts.csv", accounts_csv().as_bytes().to_vec()),
        ("Journal.csv", journal.into_bytes()),
        (
            "Opening Balance.csv",
            b"account,debit,credit\nCash on Hand,50,\nSales Revenue - Vatable,,50\n".to_vec(),
        ),
        ("Bank.csv", bank_csv("100.12345678", "Customer deposit").into_bytes()),
    ])
}

async fn prepare_opening_root_with_later_journal(app: &Application, slug: &str) -> laravel::Result<(Uuid, User, Uuid)> {
    let (workspace_id, user) = workspace(app, slug).await;
    let actor = user.id as i64;
    let mode = "opening_balance_plus_archive";
    let input = MigrationSnapshotImportInput {
        workspace_id,
        actor_user_id: actor,
        filename: "initial.zip".to_string(),
        content_type: Some("application/zip".to_string()),
        bytes: opening_fixture_with_later_journal(),
        idempotency_key: format!("{slug}-initial"),
        migration_mode: mode.to_string(),
        cutoff_date: nov(30),
        source_product_region: None,
    };
    let batch_id = with_workspace_context(workspace_id, Some(actor), WorkspaceRole::Owner, async move |_ctx| {
        MigrationSnapshotImportService::import(input).await
    })
    .await?
    .batch_id;
    generate(workspace_id, batch_id, &user).await?;
    approve_fixture_mappings(workspace_id, &user).await?;
    let policy_key = format!("opening_balance_policy:{mode}:2026-11-30");
    for mapping in mapping_ids_for_subject_key(workspace_id, "opening_balance_policy", &policy_key).await? {
        let (version, hash, _) = mapping_details(workspace_id, mapping).await?;
        let input = MappingSignoffInput {
            workspace_id,
            actor_user_id: actor,
            mapping_id: mapping,
            expected_mapping_version: version,
            expected_dependency_input_sha256: hash,
            decision_type: "create_new".to_string(),
            decision_target_type: None,
            decision_target_id: None,
            resolution_reason: Some("parallel-run test approval".to_string()),
            accountant_note: None,
            decision_evidence_json: Some(json!({
                "opening_balance_date_basis": "adjudicated migration cutoff",
                "opening_balance_equity_treatment": "source export supplies the complete balancing equity side",
                "period_lock_policy": "never bypass existing Books period locks",
            })),
            idempotency_key: format!("parallel-signoff-{mapping}-{version}"),
        };
        with_workspace_context(workspace_id, Some(actor), WorkspaceRole::Owner, async move |_ctx| {
            MigrationMappingReviewService::signoff(input).await
        })
        .await?;
    }
    // The validation refuses such a file, so the report comes from the fixture.
    transition_batch(workspace_id, batch_id, "validating").await?;
    insert_passed_precommit_report(workspace_id, batch_id).await?;
    let request_hash = "c".repeat(64);
    db::query!(
        "INSERT INTO migration_operations (
             id, workspace_id, batch_id, operation_key, operation_type, status, ordering_index,
             attempt_count, request_sha256, actor_type, correlation_id
         ) VALUES (
             gen_random_uuid(), {workspace_id}, {batch_id}, 'validate-pre-commit', 'validate_pre_commit', 'succeeded', 5,
             1, {request_hash}, 'system', gen_random_uuid()
         )"
    )
    .insert()
    .await?;
    transition_batch(workspace_id, batch_id, "ready_for_commit").await?;
    transition_batch(workspace_id, batch_id, "committing").await?;
    with_workspace_context(workspace_id, Some(actor), WorkspaceRole::Owner, async move |_ctx| {
        ReferenceDataApplicationService::apply(workspace_id, batch_id, actor).await?;
        MigrationJournalHistoryService::commit(workspace_id, batch_id, actor).await?;
        BankTransactionStagingService::stage(workspace_id, batch_id, actor).await
    })
    .await?;
    transition_batch(workspace_id, batch_id, "committed").await?;
    let verification = with_workspace_context(workspace_id, Some(actor), WorkspaceRole::Owner, async move |_ctx| {
        MigrationVerificationService::verify_post_commit(workspace_id, batch_id, actor).await
    })
    .await?;
    assert_eq!(verification.batch_status, "verified");
    Ok((workspace_id, user, batch_id))
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn an_archived_journal_after_the_cutoff_date_is_not_in_books(app: Application) -> laravel::Result<()> {
    let (workspace_id, user, root_batch_id) =
        prepare_opening_root_with_later_journal(&app, "archived-later-journal").await?;
    activate(workspace_id, root_batch_id, &user).await?;
    seed_elapsed_shadow_activation_for_nov_2026(workspace_id, root_batch_id, &user).await?;
    for (key, start, end, scope) in [
        ("days-1", 1, 7, "weekly"),
        ("days-2", 8, 14, "weekly"),
        ("days-3", 15, 21, "weekly"),
        ("days-4", 22, 28, "weekly"),
        ("month", 1, 30, "monthly"),
    ] {
        let import = import_delta(
            workspace_id,
            root_batch_id,
            &user,
            key,
            opening_fixture_with_later_journal(),
            nov(start),
            nov(end),
            Some(scope),
        )
        .await?;
        let comparison = compare(workspace_id, import.batch_id, &user).await?;
        assert_eq!(
            comparison.drift_classification, "none",
            "{}",
            comparison.canonical_deltas_json
        );
    }

    let refused = start_cutover(workspace_id, root_batch_id, &user, "later-journal-start")
        .await
        .expect_err("the books do not have the journal after the cutoff date");
    assert_eq!(refused.status(), laravel::http::StatusCode::CONFLICT);
    assert!(
        refused
            .to_string()
            .starts_with("2 rows of the later QuickBooks files are not in Books."),
        "{refused}"
    );
    Ok(())
}
