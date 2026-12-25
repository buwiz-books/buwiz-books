use std::collections::{BTreeMap, BTreeSet};

use laravel::db;
use laravel::http::StatusCode;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::time::civil::Date;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::accounting::money::MONEY_SCALE;
use crate::migration::dependency_input_sha256;
use crate::migration::file_import::{
    MAX_QBO_UPLOAD_BYTES, ParsedObject, QBO_FILE_NORMALIZER_VERSION, QBO_FILE_PARSER_VERSION,
    QBO_MEMBER_SCHEMA_VERSION, core_transaction_schema_families, parse_migration_date, parse_qbo_export,
};
use crate::migration::journal_history::payload_text;
use crate::migration::verification::{
    ActualBankRow, ActualJournalLineRow, Amounts, BankAmounts, BatchRow, RULE_VERSION, SourceObjectRow,
    VERIFIER_VERSION, actual_bank_amounts, build_expected_journals, expected_bank_amounts,
    inspect_remediation_bank_artifacts, inspect_remediation_journal_artifacts, load_actual_ledger, load_batch,
    load_root_chain_source_objects, load_source_objects, load_verification_oracle, validate_bank_object_item_lineage,
    validate_committed_journal_effects,
};

const PARALLEL_COMPARISON_VERSION: &str = "books.parallel-comparison.v1";
const BOOKS_SNAPSHOT_GENERATOR_VERSION: &str = "books.parallel-books-snapshot.v1";
const HASH_ONLY_COPY: &str = "QuickBooks file rows use hash-only degraded identity: row hashes are evidence, not QuickBooks object IDs; edits appear as missing-plus-new candidates; absence is never a tombstone.";

#[derive(Debug, Clone)]
pub struct ShadowParallelActivationInput {
    pub workspace_id: Uuid,
    pub root_batch_id: Uuid,
    pub actor_user_id: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct ShadowParallelActivationResult {
    pub root_batch_id: Uuid,
    pub authority_transition_event_id: Uuid,
    pub comparison_epoch: i64,
    pub parallel_run_write_policy: String,
    pub authoritative_system: String,
    pub migration_interaction_mode: String,
    pub batch_status: String,
    pub idempotent_replay: bool,
}

#[derive(Debug, Clone)]
pub struct DeltaRefreshImportInput {
    pub workspace_id: Uuid,
    pub root_batch_id: Uuid,
    pub actor_user_id: i64,
    pub filename: String,
    pub content_type: Option<String>,
    pub bytes: Vec<u8>,
    pub idempotency_key: String,
    pub operation_scope_key: Option<String>,
    pub operation_window_start: Date,
    pub operation_window_end: Date,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct DeltaRefreshImportResult {
    pub batch_id: Uuid,
    pub root_batch_id: Uuid,
    pub artifact_id: Uuid,
    pub operation_id: Uuid,
    pub status: String,
    pub operation_scope_key: String,
    pub operation_window_start: String,
    pub operation_window_end: String,
    pub idempotent_replay: bool,
    pub object_count: i64,
    pub quarantined_count: i64,
    pub payload_sha256: String,
    pub canonical_snapshot_sha256: String,
    pub identity_basis: String,
}

#[derive(Debug, Clone)]
pub struct ParallelComparisonInput {
    pub workspace_id: Uuid,
    pub delta_batch_id: Uuid,
    pub actor_user_id: i64,
    pub currency_code: Option<String>,
    pub financial_account_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct ParallelComparisonResult {
    pub comparison_id: Uuid,
    pub operation_id: Uuid,
    pub root_batch_id: Uuid,
    pub delta_batch_id: Uuid,
    pub operation_scope_key: String,
    pub comparison_period_start: String,
    pub comparison_period_end: String,
    pub currency_code: String,
    pub financial_account_id: Option<Uuid>,
    pub comparison_epoch: i64,
    pub parallel_run_write_policy: String,
    pub authoritative_system: String,
    pub books_system_role: String,
    pub drift_classification: String,
    pub balance_delta: Option<Decimal>,
    pub journal_count_delta: Option<i64>,
    pub bank_transaction_count_delta: Option<i64>,
    pub tax_amount_delta: Option<Decimal>,
    pub reconciliation_match_count_delta: Option<i64>,
    pub canonical_deltas_json: Value,
    pub canonical_comparison_sha256: String,
    pub idempotent_replay: bool,
}

pub struct MigrationParallelRunService;

impl MigrationParallelRunService {
    /// Must run inside `with_workspace_context`; activation, event evidence, and batch state are atomic.
    pub async fn activate_shadow_parallel(
        input: ShadowParallelActivationInput,
    ) -> laravel::Result<ShadowParallelActivationResult> {
        validate_owner_or_accountant(input.workspace_id, input.actor_user_id, "activate shadow parallel run").await?;
        let state = load_state_for_update(input.workspace_id).await?;
        let root = load_batch(input.workspace_id, input.root_batch_id).await?;
        if root.batch_kind != "initial_migration" || root.root_batch_id != root.id {
            return Err(unprocessable(
                "shadow parallel activation requires a root initial-migration batch",
            ));
        }

        if root.status == "parallel_running"
            && state.migration_interaction_mode == "quickbooks_authoritative_shadow"
            && state.parallel_run_write_policy.as_deref() == Some("hard_read_only")
            && state.active_cutover_candidate_batch_id == Some(root.id)
        {
            let event = load_epoch_opening_event(input.workspace_id, state.comparison_epoch, "hard_read_only").await?;
            return Ok(ShadowParallelActivationResult {
                root_batch_id: root.id,
                authority_transition_event_id: event.id,
                comparison_epoch: state.comparison_epoch,
                parallel_run_write_policy: "hard_read_only".to_string(),
                authoritative_system: state.current_authoritative_system,
                migration_interaction_mode: state.migration_interaction_mode,
                batch_status: root.status,
                idempotent_replay: true,
            });
        }

        if root.status != "verified" {
            return Err(conflict(format!(
                "shadow parallel activation requires verified root migration evidence; batch is {}",
                root.status
            )));
        }
        if state.current_authoritative_system != "quickbooks_online"
            || state.migration_interaction_mode != "migration_trial"
            || state.parallel_run_write_policy.is_some()
            || state.active_cutover_candidate_batch_id.is_some()
        {
            return Err(conflict(
                "workspace authority state does not permit shadow parallel activation for this migration",
            ));
        }

        let next_epoch = state.comparison_epoch + 1;
        let event_id = str::uuid();
        let correlation_id = str::uuid();
        let metadata = json!({
            "decision": "Q10=A hard_read_only shadow parallel run",
            "quickbooks_authoritative_until_cutover": true,
            "write_back": "none",
            "root_batch_id": root.id,
        });
        db::query!(
            "INSERT INTO workspace_migration_state_events (
                 id, workspace_id, workspace_migration_state_id, event_type,
                 previous_authoritative_system, next_authoritative_system,
                 previous_interaction_mode, next_interaction_mode,
                 previous_write_policy, next_write_policy, comparison_epoch,
                 previous_cutover_candidate_batch_id, next_cutover_candidate_batch_id,
                 reason, metadata, actor_type, actor_user_id, correlation_id
             ) VALUES (
                 {event_id}, {input.workspace_id}, {state.id}, 'authority_transition',
                 {state.current_authoritative_system}, 'quickbooks_online',
                 {state.migration_interaction_mode}, 'quickbooks_authoritative_shadow',
                 {state.parallel_run_write_policy}, 'hard_read_only', {next_epoch},
                 {state.active_cutover_candidate_batch_id}, {root.id},
                 'activate QuickBooks-authoritative shadow parallel run', {metadata},
                 'user', {input.actor_user_id}, {correlation_id}
             )"
        )
        .insert()
        .await?;
        db::query!(
            "UPDATE workspace_migration_states
             SET migration_interaction_mode = 'quickbooks_authoritative_shadow',
                 parallel_run_write_policy = 'hard_read_only',
                 active_cutover_candidate_batch_id = {root.id},
                 comparison_epoch = {next_epoch},
                 version = version + 1,
                 actor_type = 'user', actor_user_id = {input.actor_user_id}, correlation_id = {correlation_id}, updated_at = now()
             WHERE workspace_id = {input.workspace_id} AND id = {state.id}"
        )
        .statement()
        .await?;
        transition_batch(
            input.workspace_id,
            root.id,
            "verified",
            "parallel_running",
            input.actor_user_id,
        )
        .await?;

        Ok(ShadowParallelActivationResult {
            root_batch_id: root.id,
            authority_transition_event_id: event_id,
            comparison_epoch: next_epoch,
            parallel_run_write_policy: "hard_read_only".to_string(),
            authoritative_system: "quickbooks_online".to_string(),
            migration_interaction_mode: "quickbooks_authoritative_shadow".to_string(),
            batch_status: "parallel_running".to_string(),
            idempotent_replay: false,
        })
    }

    /// Must run inside `with_workspace_context`; the idempotency lock is transaction-scoped.
    pub async fn import_delta_refresh(input: DeltaRefreshImportInput) -> laravel::Result<DeltaRefreshImportResult> {
        validate_delta_input(&input)?;
        validate_batch_actor(
            input.workspace_id,
            input.actor_user_id,
            "import shadow parallel delta evidence",
        )
        .await?;
        let scope_key = input
            .operation_scope_key
            .clone()
            .unwrap_or_else(|| "parallel-comparison".to_string());
        validate_scope_key(&scope_key)?;
        let payload_sha256 = hex::encode(Sha256::digest(&input.bytes));
        let scope_lock_key = format!(
            "migration-parallel-delta-scope:{}:{}:{scope_key}",
            input.workspace_id, input.root_batch_id
        );
        db::query!("SELECT pg_advisory_xact_lock(hashtextextended({scope_lock_key}, 0))")
            .statement()
            .await?;
        let lock_key = format!(
            "migration-parallel-delta:{}:{}:{}",
            input.workspace_id, input.root_batch_id, input.idempotency_key
        );
        db::query!("SELECT pg_advisory_xact_lock(hashtextextended({lock_key}, 0))")
            .statement()
            .await?;

        let batch_config = json!({
            "content_type": input.content_type,
            "filename": input.filename,
            "import_lane": "file_export",
            "identity_semantics": "hash_only_file_row",
            "operation_scope_key": scope_key,
            "operation_window_start": input.operation_window_start.to_string(),
            "operation_window_end": input.operation_window_end.to_string(),
            "payload_sha256": payload_sha256,
            "root_batch_id": input.root_batch_id,
        });
        let batch_config_sha256 = dependency_input_sha256(&batch_config);
        if let Some(existing) = find_batch_by_idempotency(input.workspace_id, &input.idempotency_key).await? {
            if existing.batch_config_sha256 != batch_config_sha256 {
                return Err(conflict(
                    "migration_delta_import_idempotency_conflict: idempotency key was already used with different immutable delta input",
                ));
            }
            return load_delta_import_result(input.workspace_id, existing.id, true).await;
        }

        let state = load_state_for_update(input.workspace_id).await?;
        validate_parallel_authority(&state, input.root_batch_id)?;
        let root = load_batch(input.workspace_id, input.root_batch_id).await?;
        if root.batch_kind != "initial_migration" || root.status != "parallel_running" {
            return Err(conflict(
                "delta refresh requires the root initial migration to be parallel_running",
            ));
        }
        enforce_delta_watermark(
            input.workspace_id,
            input.root_batch_id,
            &scope_key,
            input.operation_window_start,
            input.operation_window_end,
        )
        .await?;

        let parsed = parse_qbo_export(&input.filename, input.content_type.as_deref(), &input.bytes)
            .map_err(|message| laravel::abort_with(StatusCode::UNPROCESSABLE_ENTITY, message))?;
        let batch_id = str::uuid();
        let batch_correlation_id = str::uuid();
        let canonical_snapshot_sha256 = parsed.canonical_snapshot_sha256.clone();
        let source_product_region: Option<String> = db::query!(
            "SELECT source_product_region FROM migration_batches WHERE workspace_id = {input.workspace_id} AND id = {input.root_batch_id}"
        )
        .scalar()
        .await?
        .flatten();
        let actor_user_id = input.actor_user_id;
        let timezone = root_timezone(input.workspace_id, input.root_batch_id).await?;
        let window_start = input.operation_window_start;
        let window_end = input.operation_window_end;
        db::query!(
            "INSERT INTO migration_batches (
                 id, workspace_id, batch_kind, parent_batch_id, root_batch_id, source_system,
                 source_product_region, import_lane, migration_mode, cutoff_date,
                 operation_scope_type, operation_scope_key, operation_window_start, operation_window_end,
                 functional_currency, timezone, status, source_snapshot_sha256, batch_config_json, batch_config_sha256,
                 idempotency_key, correlation_id, actor_type, actor_user_id
             ) VALUES (
                 {batch_id}, {input.workspace_id}, 'delta_refresh', {input.root_batch_id}, {input.root_batch_id}, 'quickbooks_online',
                 {source_product_region}, 'file_export', {root.migration_mode}, {root.cutoff_date},
                 'parallel_comparison_period', {scope_key}, {window_start}, {window_end},
                 {root.functional_currency}, {timezone}, 'received',
                 {canonical_snapshot_sha256}, {batch_config}, {batch_config_sha256}, {input.idempotency_key},
                 {batch_correlation_id}, 'user', {actor_user_id}
             )"
        )
        .insert()
        .await?;

        let artifact_id = insert_uploaded_artifact(
            input.workspace_id,
            batch_id,
            &parsed.artifact_kind,
            &input.filename,
            input.content_type.as_deref(),
            &input.bytes,
            &payload_sha256,
            json!({
                "canonical_snapshot_sha256": canonical_snapshot_sha256,
                "member_count": parsed.member_count,
                "members": parsed.members,
                "normalizer_version": QBO_FILE_NORMALIZER_VERSION,
                "parallel_evidence_only": true,
                "identity_semantics": "hash_only_file_row",
            }),
            actor_user_id,
            QBO_FILE_PARSER_VERSION,
        )
        .await?;

        transition_batch(input.workspace_id, batch_id, "received", "normalizing", actor_user_id).await?;
        let operation_id = str::uuid();
        let operation_correlation_id = str::uuid();
        let request_sha256 = dependency_input_sha256(&json!({
            "artifact_id": artifact_id,
            "batch_id": batch_id,
            "operation_type": "refresh_delta",
            "payload_sha256": payload_sha256,
        }));
        db::query!(
            "INSERT INTO migration_operations (
                 id, workspace_id, batch_id, operation_key, operation_type, ordering_index,
                 request_sha256, correlation_id, actor_type, actor_user_id
             ) VALUES (
                 {operation_id}, {input.workspace_id}, {batch_id}, 'refresh-delta', 'refresh_delta', 0,
                 {request_sha256}, {operation_correlation_id}, 'user', {actor_user_id}
             )"
        )
        .insert()
        .await?;
        transition_operation(
            input.workspace_id,
            batch_id,
            operation_id,
            "pending",
            "running",
            0,
            1,
            None,
            None,
            actor_user_id,
        )
        .await?;
        for object in &parsed.objects {
            insert_hash_only_object_version(
                input.workspace_id,
                input.root_batch_id,
                batch_id,
                artifact_id,
                object,
                actor_user_id,
            )
            .await?;
        }
        let result_json = json!({
            "batch_id": batch_id,
            "operation_id": operation_id,
            "object_count": parsed.object_count,
            "quarantined_count": parsed.quarantined_count,
            "skipped_non_goal_count": parsed.skipped_non_goal_count,
            "identity_semantics": "hash_only_file_row",
            "production_writes": "none_evidence_only",
        });
        let result_sha256 = dependency_input_sha256(&result_json);
        transition_operation(
            input.workspace_id,
            batch_id,
            operation_id,
            "running",
            "succeeded",
            1,
            1,
            Some(result_sha256.as_str()),
            None,
            actor_user_id,
        )
        .await?;
        transition_batch(
            input.workspace_id,
            batch_id,
            "normalizing",
            "mapping_review",
            actor_user_id,
        )
        .await?;
        load_delta_import_result(input.workspace_id, batch_id, false).await
    }

    /// Must run inside `with_workspace_context`; comparison evidence and exceptions are atomic.
    pub async fn compare_parallel_period(input: ParallelComparisonInput) -> laravel::Result<ParallelComparisonResult> {
        validate_batch_actor(
            input.workspace_id,
            input.actor_user_id,
            "run shadow parallel comparison",
        )
        .await?;
        let delta = load_batch(input.workspace_id, input.delta_batch_id).await?;
        if delta.batch_kind != "delta_refresh" || delta.root_batch_id == delta.id {
            return Err(unprocessable(
                "parallel comparison requires a child delta-refresh batch",
            ));
        }
        if delta.status == "quarantined" || delta.status == "failed" || delta.status == "cancelled" {
            return Err(conflict(format!(
                "terminal delta-refresh batch {} cannot produce a parallel comparison",
                delta.status
            )));
        }
        let (Some(period_start), Some(period_end)) = (delta.operation_window_start, delta.operation_window_end) else {
            return Err(unprocessable(
                "delta-refresh batch is missing its comparison period window",
            ));
        };
        let root_batch_id = delta.root_batch_id;
        let root = load_batch(input.workspace_id, root_batch_id).await?;
        if root.status != "parallel_running" {
            return Err(conflict(
                "parallel comparison requires the root migration to remain parallel_running",
            ));
        }
        let state = load_state_for_update(input.workspace_id).await?;
        validate_parallel_authority(&state, root_batch_id)?;
        if state.parallel_run_write_policy.as_deref() != Some("hard_read_only") {
            return Err(conflict(
                "PR29 supports only the adjudicated hard_read_only parallel-write policy",
            ));
        }
        let comparison_lock_key = format!(
            "migration-parallel-comparison:{}:{}:{}",
            input.workspace_id, root_batch_id, delta.id
        );
        db::query!("SELECT pg_advisory_xact_lock(hashtextextended({comparison_lock_key}, 0))")
            .statement()
            .await?;
        let event = load_epoch_opening_event(input.workspace_id, state.comparison_epoch, "hard_read_only").await?;
        let currency_code = input
            .currency_code
            .clone()
            .unwrap_or_else(|| root.functional_currency.clone())
            .to_ascii_uppercase();
        if currency_code != root.functional_currency {
            return Err(unprocessable(
                "hash-only file parallel comparisons are implemented only in the workspace functional currency; multi-currency report conversion remains unresolved evidence",
            ));
        }
        if let Some(financial_account_id) = input.financial_account_id {
            let exists: Option<Uuid> = db::query!(
                "SELECT id FROM financial_accounts WHERE workspace_id = {input.workspace_id} AND id = {financial_account_id}"
            )
            .scalar()
            .await?;
            if exists.is_none() {
                return Err(unprocessable(
                    "comparison financial-account scope does not exist in this workspace",
                ));
            }
        }

        let artifact = load_delta_upload_artifact(input.workspace_id, delta.id).await?;
        let operation_scope_fingerprint = dependency_input_sha256(&json!({
            "comparison_epoch": state.comparison_epoch,
            "currency_code": currency_code,
            "financial_account_id": input.financial_account_id,
            "period_end": period_end.to_string(),
            "period_start": period_start.to_string(),
        }));
        let operation_key = format!("compare-parallel-period-{}", &operation_scope_fingerprint[..32]);
        let request_sha256 = dependency_input_sha256(&json!({
            "comparison_epoch": state.comparison_epoch,
            "currency_code": currency_code,
            "delta_batch_id": delta.id,
            "financial_account_id": input.financial_account_id,
            "parallel_run_write_policy": "hard_read_only",
            "period_end": period_end.to_string(),
            "period_start": period_start.to_string(),
            "quickbooks_snapshot_artifact_id": artifact.id,
            "quickbooks_snapshot_sha256": artifact.payload_sha256,
            "version": PARALLEL_COMPARISON_VERSION,
        }));
        if let Some(existing) = load_operation(input.workspace_id, delta.id, &operation_key).await? {
            if existing.request_sha256 != request_sha256 {
                return Err(conflict(
                    "parallel comparison operation already exists for this epoch with different immutable input",
                ));
            }
            if existing.status == "succeeded" {
                return load_comparison_result(
                    input.workspace_id,
                    root_batch_id,
                    delta.id,
                    period_start,
                    period_end,
                    &currency_code,
                    input.financial_account_id,
                    state.comparison_epoch,
                    artifact.id,
                    existing.id,
                    true,
                )
                .await;
            }
            if matches!(existing.status.as_str(), "pending" | "running") {
                return Err(conflict("parallel comparison operation is already in progress"));
            }
        }

        let operation_id = if let Some(existing) = load_operation(input.workspace_id, delta.id, &operation_key).await? {
            transition_operation(
                input.workspace_id,
                delta.id,
                existing.id,
                "failed",
                "running",
                existing.attempt_count,
                existing.attempt_count + 1,
                None,
                None,
                input.actor_user_id,
            )
            .await?;
            existing.id
        } else {
            let operation_id = str::uuid();
            let operation_correlation_id = str::uuid();
            let ordering_index: i32 = db::query!(
                "SELECT COALESCE(max(ordering_index), 9) + 1 FROM migration_operations
                 WHERE workspace_id = {input.workspace_id} AND batch_id = {delta.id}"
            )
            .scalar()
            .await?
            .ok_or_else(|| laravel::Error::msg("parallel comparison operation ordering could not be allocated"))?;
            db::query!(
                "INSERT INTO migration_operations (
                     id, workspace_id, batch_id, operation_key, operation_type, ordering_index,
                     request_sha256, correlation_id, actor_type, actor_user_id
                 ) VALUES (
                     {operation_id}, {input.workspace_id}, {delta.id}, {operation_key}, 'compare_parallel_period', {ordering_index},
                     {request_sha256}, {operation_correlation_id}, 'user', {input.actor_user_id}
                 )"
            )
            .insert()
            .await?;
            let refresh_operation_id: Uuid = db::query!(
                "SELECT id FROM migration_operations
                 WHERE workspace_id = {input.workspace_id} AND batch_id = {delta.id} AND operation_key = 'refresh-delta'"
            )
            .scalar()
            .await?
            .ok_or_else(|| laravel::Error::msg("delta refresh dependency operation missing"))?;
            let dependency_id = str::uuid();
            db::query!(
                "INSERT INTO migration_operation_dependencies (
                     id, workspace_id, batch_id, operation_id, depends_on_operation_id
                 ) VALUES (
                     {dependency_id}, {input.workspace_id}, {delta.id}, {operation_id}, {refresh_operation_id}
                 )"
            )
            .insert()
            .await?;
            transition_operation(
                input.workspace_id,
                delta.id,
                operation_id,
                "pending",
                "running",
                0,
                1,
                None,
                None,
                input.actor_user_id,
            )
            .await?;
            operation_id
        };

        let computation = compute_parallel_comparison(
            input.workspace_id,
            &root,
            &delta,
            period_start,
            period_end,
            &currency_code,
            input.financial_account_id,
            &state,
            &event,
            &artifact,
        )
        .await?;
        let books_artifact_id = insert_books_snapshot_artifact(
            input.workspace_id,
            delta.id,
            &computation.books_snapshot_json,
            input.actor_user_id,
        )
        .await?;
        let comparison_id = str::uuid();
        let correlation_id = str::uuid();
        let canonical_deltas_json = computation.canonical_deltas_json.clone();
        if serde_json::to_vec(&canonical_deltas_json)
            .map_err(|error| {
                laravel::Error::msg(format!("parallel comparison canonical serialization failed: {error}"))
            })?
            .len()
            > 1_048_576
        {
            return Err(unprocessable(
                "canonical parallel comparison evidence exceeds the immutable report payload cap; narrow the comparison period or scope",
            ));
        }
        let canonical_comparison_sha256 = dependency_input_sha256(&canonical_deltas_json);
        let balance_delta = computation.balance_delta.clone();
        let journal_count_delta = computation.journal_count_delta;
        let bank_transaction_count_delta = computation.bank_transaction_count_delta;
        let tax_amount_delta = computation.tax_amount_delta.clone();
        let reconciliation_match_count_delta = computation.reconciliation_match_count_delta;
        let drift_classification = computation.drift_classification.as_str();
        let financial_account_id = input.financial_account_id;
        db::query!(
            "INSERT INTO migration_parallel_run_comparisons (
                 id, workspace_id, root_batch_id, comparison_period_start, comparison_period_end,
                 currency_code, financial_account_id, comparison_epoch, parallel_run_write_policy,
                 authority_transition_event_id, quickbooks_snapshot_artifact_id, books_snapshot_artifact_id,
                 quickbooks_snapshot_sha256, books_snapshot_sha256, quickbooks_compared_at, books_compared_at, compared_at,
                 balance_delta, journal_count_delta, bank_transaction_count_delta, tax_amount_delta,
                 reconciliation_match_count_delta, canonical_deltas_json, canonical_comparison_sha256,
                 drift_classification, actor_type, actor_user_id, correlation_id
             ) VALUES (
                 {comparison_id}, {input.workspace_id}, {root_batch_id}, {period_start}, {period_end},
                 {currency_code}, {financial_account_id}, {state.comparison_epoch}, 'hard_read_only',
                 {event.id}, {artifact.id}, {books_artifact_id},
                 {artifact.payload_sha256}, {computation.books_snapshot_sha256}, now(), now(), now(),
                 {balance_delta}, {journal_count_delta}, {bank_transaction_count_delta}, {tax_amount_delta},
                 {reconciliation_match_count_delta}, {canonical_deltas_json}, {canonical_comparison_sha256},
                 {drift_classification}, 'user', {input.actor_user_id}, {correlation_id}
             )"
        )
        .insert()
        .await?;
        for exception in &computation.exceptions {
            let exception_id = insert_parallel_exception(
                input.workspace_id,
                delta.id,
                exception,
                input.actor_user_id,
                correlation_id,
            )
            .await?;
            let link_id = str::uuid();
            db::query!(
                "INSERT INTO migration_parallel_comparison_exceptions (
                     id, workspace_id, comparison_id, migration_exception_id
                 ) VALUES ({link_id}, {input.workspace_id}, {comparison_id}, {exception_id})"
            )
            .insert()
            .await?;
        }
        db::query!(
            "UPDATE workspace_migration_states
             SET last_parallel_comparison_id = {comparison_id}, version = version + 1,
                 actor_type = 'user', actor_user_id = {input.actor_user_id}, correlation_id = {correlation_id}, updated_at = now()
             WHERE workspace_id = {input.workspace_id} AND id = {state.id}"
        )
        .statement()
        .await?;
        let result_json = json!({
            "comparison_id": comparison_id,
            "canonical_comparison_sha256": canonical_comparison_sha256,
            "drift_classification": computation.drift_classification,
        });
        let result_sha256 = dependency_input_sha256(&result_json);
        transition_operation(
            input.workspace_id,
            delta.id,
            operation_id,
            "running",
            "succeeded",
            1,
            1,
            Some(result_sha256.as_str()),
            None,
            input.actor_user_id,
        )
        .await?;

        load_comparison_result_by_id(input.workspace_id, comparison_id, operation_id, delta.id, false).await
    }
}

#[derive(db::FromRow)]
struct WorkspaceStateRow {
    id: Uuid,
    current_authoritative_system: String,
    migration_interaction_mode: String,
    parallel_run_write_policy: Option<String>,
    active_cutover_candidate_batch_id: Option<Uuid>,
    comparison_epoch: i64,
}

async fn load_state_for_update(workspace_id: Uuid) -> laravel::Result<WorkspaceStateRow> {
    db::query!(
        "SELECT id, current_authoritative_system, migration_interaction_mode, parallel_run_write_policy,
                active_cutover_candidate_batch_id, comparison_epoch
         FROM workspace_migration_states WHERE workspace_id = {workspace_id} FOR NO KEY UPDATE"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("workspace migration state missing"))
}

fn validate_parallel_authority(state: &WorkspaceStateRow, root_batch_id: Uuid) -> laravel::Result<()> {
    if state.current_authoritative_system != "quickbooks_online"
        || state.migration_interaction_mode != "quickbooks_authoritative_shadow"
        || state.parallel_run_write_policy.as_deref() != Some("hard_read_only")
        || state.active_cutover_candidate_batch_id != Some(root_batch_id)
    {
        return Err(conflict(
            "workspace is not in the exact QuickBooks-authoritative hard-read-only shadow epoch for this root migration",
        ));
    }
    Ok(())
}

#[derive(db::FromRow)]
struct EpochEventRow {
    id: Uuid,
}

async fn load_epoch_opening_event(workspace_id: Uuid, epoch: i64, policy: &str) -> laravel::Result<EpochEventRow> {
    db::query!(
        "SELECT id FROM workspace_migration_state_events
         WHERE workspace_id = {workspace_id}
           AND comparison_epoch = {epoch}
           AND next_write_policy = {policy}
           AND event_type IN ('authority_transition', 'write_policy_change', 'read_only_enforcement_changed')
         ORDER BY created_at ASC, id ASC LIMIT 1"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("exact parallel-run epoch-opening authority event is missing"))
}

async fn validate_batch_actor(workspace_id: Uuid, actor_user_id: i64, action: &str) -> laravel::Result<()> {
    let role: Option<String> = db::query!(
        "SELECT role FROM workspace_members WHERE workspace_id = {workspace_id} AND user_id = {actor_user_id}"
    )
    .scalar()
    .await?;
    if !matches!(role.as_deref(), Some("owner" | "admin" | "accountant")) {
        return Err(laravel::abort_with(
            StatusCode::FORBIDDEN,
            format!("only owner, admin, or accountant workspace members may {action}"),
        ));
    }
    Ok(())
}

async fn validate_owner_or_accountant(workspace_id: Uuid, actor_user_id: i64, action: &str) -> laravel::Result<()> {
    let role: Option<String> = db::query!(
        "SELECT role FROM workspace_members WHERE workspace_id = {workspace_id} AND user_id = {actor_user_id}"
    )
    .scalar()
    .await?;
    if !matches!(role.as_deref(), Some("owner" | "accountant")) {
        return Err(laravel::abort_with(
            StatusCode::FORBIDDEN,
            format!("only owner or accountant workspace members may {action}"),
        ));
    }
    Ok(())
}

fn validate_delta_input(input: &DeltaRefreshImportInput) -> laravel::Result<()> {
    if input.bytes.is_empty() || input.bytes.len() > MAX_QBO_UPLOAD_BYTES {
        return Err(unprocessable(format!(
            "delta import payload must be non-empty and at most {MAX_QBO_UPLOAD_BYTES} bytes"
        )));
    }
    if input.operation_window_end < input.operation_window_start {
        return Err(unprocessable("delta operation window end cannot precede its start"));
    }
    if input.idempotency_key.trim().is_empty()
        || input.idempotency_key.len() > 256
        || input.idempotency_key.chars().any(char::is_control)
    {
        return Err(unprocessable(
            "idempotency_key is required, bounded, and cannot contain control characters",
        ));
    }
    if input.filename.trim().is_empty() || input.filename.len() > 1024 || input.filename.chars().any(char::is_control) {
        return Err(unprocessable(
            "filename is required, bounded, and cannot contain control characters",
        ));
    }
    if input
        .content_type
        .as_deref()
        .is_some_and(|content_type| content_type.len() > 256 || content_type.chars().any(char::is_control))
    {
        return Err(unprocessable(
            "content_type must be bounded and cannot contain control characters",
        ));
    }
    Ok(())
}

fn validate_scope_key(scope_key: &str) -> laravel::Result<()> {
    let valid = !scope_key.is_empty()
        && scope_key.len() <= 256
        && scope_key
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
        && scope_key
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '_' | '.' | ':' | '-'));
    if !valid {
        return Err(unprocessable(
            "operation_scope_key must be a bounded lowercase migration scope key",
        ));
    }
    Ok(())
}

#[derive(db::FromRow)]
struct ExistingBatchRow {
    id: Uuid,
    batch_config_sha256: String,
}

async fn find_batch_by_idempotency(workspace_id: Uuid, key: &str) -> laravel::Result<Option<ExistingBatchRow>> {
    db::query!(
        "SELECT id, batch_config_sha256 FROM migration_batches WHERE workspace_id = {workspace_id} AND idempotency_key = {key}"
    )
    .select_one_as()
    .await
}

async fn enforce_delta_watermark(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    scope_key: &str,
    window_start: Date,
    window_end: Date,
) -> laravel::Result<()> {
    let latest_end: Option<Date> = db::query!(
        "SELECT max(operation_window_end) FROM migration_batches
         WHERE workspace_id = {workspace_id}
           AND root_batch_id = {root_batch_id}
           AND batch_kind = 'delta_refresh'
           AND operation_scope_type = 'parallel_comparison_period'
           AND operation_scope_key = {scope_key}
           AND status NOT IN ('failed', 'quarantined', 'cancelled')"
    )
    .scalar()
    .await?
    .flatten();
    if let Some(latest_end) = latest_end {
        let expected_start = latest_end
            .tomorrow()
            .map_err(|_| laravel::Error::msg("parallel delta watermark date overflow"))?;
        if window_start <= latest_end {
            return Err(conflict(format!(
                "parallel delta watermark regression or overlap: scope {scope_key} already covers evidence through {latest_end}; overlapping hash-only file rows would make missing/new evidence ambiguous within one comparison series; use a distinct operation_scope_key for an independent overlapping monthly/weekly series"
            )));
        }
        if window_start != expected_start {
            return Err(conflict(format!(
                "parallel delta watermark coverage gap: scope {scope_key} already covers evidence through {latest_end}, so the next contiguous window must start on {expected_start}; gapped hash-only file evidence cannot support a no-drift comparison classification"
            )));
        }
    }
    if window_end < window_start {
        return Err(unprocessable("delta operation window end cannot precede its start"));
    }
    Ok(())
}

#[derive(db::FromRow)]
struct DeltaWindowRow {
    id: Uuid,
    operation_window_start: Option<Date>,
    operation_window_end: Option<Date>,
}

async fn load_watermark_coverage(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    scope_key: &str,
    current_batch_id: Uuid,
) -> laravel::Result<Value> {
    let windows: Vec<DeltaWindowRow> = db::query!(
        "SELECT id, operation_window_start, operation_window_end
         FROM migration_batches
         WHERE workspace_id = {workspace_id}
           AND root_batch_id = {root_batch_id}
           AND batch_kind = 'delta_refresh'
           AND operation_scope_type = 'parallel_comparison_period'
           AND operation_scope_key = {scope_key}
           AND status NOT IN ('failed', 'quarantined', 'cancelled')
         ORDER BY operation_window_start ASC, created_at ASC, id ASC"
    )
    .select_as()
    .await?;
    let mut gaps = Vec::new();
    let mut overlaps = Vec::new();
    for pair in windows.windows(2) {
        let prior = &pair[0];
        let next = &pair[1];
        let (Some(prior_end), Some(next_start)) = (prior.operation_window_end, next.operation_window_start) else {
            gaps.push(json!({
                "prior_delta_batch_id": prior.id,
                "next_delta_batch_id": next.id,
                "reason": "missing_window_boundary",
            }));
            continue;
        };
        let expected_start = prior_end
            .tomorrow()
            .map_err(|_| laravel::Error::msg("parallel watermark coverage date overflow"))?;
        if next_start <= prior_end {
            overlaps.push(json!({
                "prior_delta_batch_id": prior.id,
                "next_delta_batch_id": next.id,
                "prior_window_end": prior_end.to_string(),
                "next_window_start": next_start.to_string(),
            }));
        } else if next_start != expected_start {
            gaps.push(json!({
                "prior_delta_batch_id": prior.id,
                "next_delta_batch_id": next.id,
                "prior_window_end": prior_end.to_string(),
                "expected_next_window_start": expected_start.to_string(),
                "actual_next_window_start": next_start.to_string(),
            }));
        }
    }
    let window_entries = windows
        .iter()
        .take(64)
        .map(|window| {
            json!({
                "delta_batch_id": window.id,
                "start": window.operation_window_start.map(|date| date.to_string()),
                "end": window.operation_window_end.map(|date| date.to_string()),
                "current": window.id == current_batch_id,
            })
        })
        .collect::<Vec<_>>();
    let first = windows.first();
    let latest_window_end = windows.iter().filter_map(|window| window.operation_window_end).max();
    let complete = gaps.is_empty() && overlaps.is_empty() && !windows.is_empty();
    Ok(json!({
        "policy": "contiguous_inclusive_date_windows_per_operation_scope",
        "operation_scope_key": scope_key,
        "complete": complete,
        "window_count": windows.len(),
        "first_window_start": first.and_then(|window| window.operation_window_start).map(|date| date.to_string()),
        "latest_window_end": latest_window_end.map(|date| date.to_string()),
        "gap_count": gaps.len(),
        "overlap_count": overlaps.len(),
        "gaps": gaps,
        "overlaps": overlaps,
        "windows": window_entries,
        "windows_truncated": windows.len() > 64,
    }))
}

async fn root_timezone(workspace_id: Uuid, root_batch_id: Uuid) -> laravel::Result<String> {
    db::query!("SELECT timezone FROM migration_batches WHERE workspace_id = {workspace_id} AND id = {root_batch_id}")
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("root migration timezone missing"))
}

#[allow(clippy::too_many_arguments)]
async fn insert_uploaded_artifact(
    workspace_id: Uuid,
    batch_id: Uuid,
    artifact_kind: &str,
    filename: &str,
    content_type: Option<&str>,
    bytes: &[u8],
    payload_sha256: &str,
    metadata: Value,
    actor_user_id: i64,
    parser_version: &str,
) -> laravel::Result<Uuid> {
    let artifact_id = str::uuid();
    let correlation_id = str::uuid();
    let byte_size = bytes.len() as i64;
    let data = bytes.to_vec();
    let filename = filename.to_string();
    let content_type = content_type.map(str::to_string);
    db::query!(
        "INSERT INTO migration_source_artifacts (
             id, workspace_id, batch_id, artifact_kind, filename, content_type, byte_size,
             content_sha256, payload_sha256, data, parser_version, encryption_state,
             redaction_state, retention_class, metadata, actor_type, actor_user_id, correlation_id
         ) VALUES (
             {artifact_id}, {workspace_id}, {batch_id}, {artifact_kind}, {filename}, {content_type}, {byte_size},
             {payload_sha256}, {payload_sha256}, {data}, {parser_version}, 'plaintext_bounded',
             'none', 'migration_evidence', {metadata}, 'user', {actor_user_id}, {correlation_id}
         )"
    )
    .insert()
    .await?;
    Ok(artifact_id)
}

async fn insert_hash_only_object_version(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    batch_id: Uuid,
    artifact_id: Uuid,
    object: &ParsedObject,
    actor_user_id: i64,
) -> laravel::Result<()> {
    let identity_id = str::uuid();
    let object_type = object.object_type.as_str();
    let identity_key = dependency_input_sha256(&json!({
        "batch_id": batch_id,
        "hash_only_file_identity_key": object.identity_key,
    }));
    let identity_key = identity_key.as_str();
    db::query!(
        "INSERT INTO migration_object_identities (
             id, workspace_id, root_batch_id, introduced_batch_id, source_object_type,
             source_object_identity_key, identity_basis
         ) VALUES (
             {identity_id}, {workspace_id}, {root_batch_id}, {batch_id}, {object_type},
             {identity_key}, 'hash_only_file_row'
         )"
    )
    .insert()
    .await?;

    let object_id = str::uuid();
    let correlation_id = str::uuid();
    let payload = object.canonical_payload_json.clone();
    let payload_hash = object.payload_sha256.as_str();
    let dedupe_hash = object.dedupe_sha256.as_str();
    let parse_status = object.parse_status.as_str();
    let normalization_status = object.normalization_status.as_str();
    db::query!(
        "INSERT INTO migration_objects (
             id, workspace_id, batch_id, object_identity_id, object_version_number,
             supersedes_migration_object_id, presence_state, source_object_type, source_object_id,
             source_object_version, source_deleted_state, canonical_payload_json, payload_sha256,
             raw_artifact_id, parse_status, normalization_status, object_dedupe_sha256,
             actor_type, actor_user_id, correlation_id
         ) VALUES (
             {object_id}, {workspace_id}, {batch_id}, {identity_id}, 1,
             NULL, 'present', {object_type}, NULL,
             NULL, 'unknown', {payload}, {payload_hash},
             {artifact_id}, {parse_status}, {normalization_status}, {dedupe_hash},
             'user', {actor_user_id}, {correlation_id}
         )"
    )
    .insert()
    .await?;
    let state_id = str::uuid();
    db::query!(
        "INSERT INTO migration_object_states (
             id, workspace_id, object_identity_id, current_migration_object_id, disposition,
             version, actor_type, actor_user_id, correlation_id
         ) VALUES (
             {state_id}, {workspace_id}, {identity_id}, {object_id}, 'pending',
             1, 'user', {actor_user_id}, {correlation_id}
         )"
    )
    .insert()
    .await?;
    if object.disposition != "pending" {
        let disposition = object.disposition.as_str();
        let reason = object.disposition_reason.clone();
        let disposition_event_id = str::uuid();
        let disposition_metadata = json!({"reason_code": object.disposition_reason});
        db::query!(
            "INSERT INTO migration_object_events (
                 id, workspace_id, object_identity_id, migration_object_id, batch_id, event_type,
                 previous_disposition, next_disposition, reason, metadata, actor_type, actor_user_id, correlation_id
             ) VALUES (
                 {disposition_event_id}, {workspace_id}, {identity_id}, {object_id}, {batch_id}, 'disposition_change',
                 'pending', {disposition}, {reason}, {disposition_metadata}, 'user', {actor_user_id}, {correlation_id}
             )"
        )
        .insert()
        .await?;
        db::query!(
            "UPDATE migration_object_states
             SET disposition = {disposition}, exception_reason_code = {reason}, version = version + 1, updated_at = now()
             WHERE workspace_id = {workspace_id} AND object_identity_id = {identity_id}"
        )
        .statement()
        .await?;
    }
    let event_metadata = json!({
        "identity_basis": "hash_only_file_row",
        "identity_key_scope": "artifact fingerprint plus delta batch id; never a QuickBooks object id",
        "normalization_status": object.normalization_status,
        "parse_status": object.parse_status,
        "parser_version": QBO_FILE_PARSER_VERSION,
        "normalizer_version": QBO_FILE_NORMALIZER_VERSION,
    });
    let event_id = str::uuid();
    db::query!(
        "INSERT INTO migration_object_events (
             id, workspace_id, object_identity_id, migration_object_id, batch_id, event_type,
             metadata, actor_type, actor_user_id, correlation_id
         ) VALUES (
             {event_id}, {workspace_id}, {identity_id}, {object_id}, {batch_id}, 'normalization',
             {event_metadata}, 'user', {actor_user_id}, {correlation_id}
         )"
    )
    .insert()
    .await?;
    Ok(())
}

async fn load_delta_import_result(
    workspace_id: Uuid,
    batch_id: Uuid,
    replay: bool,
) -> laravel::Result<DeltaRefreshImportResult> {
    #[derive(db::FromRow)]
    struct Row {
        root_batch_id: Uuid,
        status: String,
        operation_scope_key: String,
        operation_window_start: Date,
        operation_window_end: Date,
        source_snapshot_sha256: Option<String>,
    }
    let row: Row = db::query!(
        "SELECT root_batch_id, status, operation_scope_key, operation_window_start, operation_window_end, source_snapshot_sha256
         FROM migration_batches WHERE workspace_id = {workspace_id} AND id = {batch_id}"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("delta batch missing"))?;
    let artifact_id: Uuid = db::query!(
        "SELECT id FROM migration_source_artifacts WHERE workspace_id = {workspace_id} AND batch_id = {batch_id} AND artifact_kind <> 'json' ORDER BY created_at ASC, id ASC LIMIT 1"
    )
    .scalar()
    .await?
    .ok_or_else(|| laravel::Error::msg("delta artifact missing"))?;
    let operation_id: Uuid = db::query!(
        "SELECT id FROM migration_operations WHERE workspace_id = {workspace_id} AND batch_id = {batch_id} AND operation_key = 'refresh-delta'"
    )
    .scalar()
    .await?
    .ok_or_else(|| laravel::Error::msg("delta refresh operation missing"))?;
    let payload_sha256: String = db::query!(
        "SELECT payload_sha256 FROM migration_source_artifacts WHERE workspace_id = {workspace_id} AND id = {artifact_id}"
    )
    .scalar()
    .await?
    .ok_or_else(|| laravel::Error::msg("delta artifact hash missing"))?;
    let object_count: i64 = db::query!(
        "SELECT COUNT(*) FROM migration_objects WHERE workspace_id = {workspace_id} AND batch_id = {batch_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    let quarantined_count: i64 = db::query!(
        "SELECT COUNT(*) FROM migration_object_states states
         JOIN migration_objects objects ON objects.workspace_id = states.workspace_id AND objects.id = states.current_migration_object_id
         WHERE states.workspace_id = {workspace_id} AND objects.batch_id = {batch_id} AND states.disposition = 'quarantined'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    Ok(DeltaRefreshImportResult {
        batch_id,
        root_batch_id: row.root_batch_id,
        artifact_id,
        operation_id,
        status: row.status,
        operation_scope_key: row.operation_scope_key,
        operation_window_start: row.operation_window_start.to_string(),
        operation_window_end: row.operation_window_end.to_string(),
        idempotent_replay: replay,
        object_count,
        quarantined_count,
        payload_sha256,
        canonical_snapshot_sha256: row.source_snapshot_sha256.unwrap_or_default(),
        identity_basis: "hash_only_file_row".to_string(),
    })
}

#[derive(db::FromRow)]
struct OperationRow {
    id: Uuid,
    status: String,
    request_sha256: String,
    attempt_count: i32,
}

async fn load_operation(workspace_id: Uuid, batch_id: Uuid, key: &str) -> laravel::Result<Option<OperationRow>> {
    db::query!(
        "SELECT id, status, request_sha256, attempt_count FROM migration_operations
         WHERE workspace_id = {workspace_id} AND batch_id = {batch_id} AND operation_key = {key}"
    )
    .select_one_as()
    .await
}

#[derive(db::FromRow)]
struct UploadedArtifactRow {
    id: Uuid,
    payload_sha256: String,
    metadata: Value,
}

async fn load_delta_upload_artifact(workspace_id: Uuid, batch_id: Uuid) -> laravel::Result<UploadedArtifactRow> {
    db::query!(
        "SELECT id, payload_sha256, metadata FROM migration_source_artifacts
         WHERE workspace_id = {workspace_id} AND batch_id = {batch_id} AND artifact_kind <> 'json'
         ORDER BY created_at ASC, id ASC LIMIT 1"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| unprocessable("delta-refresh batch has no immutable QuickBooks upload artifact"))
}

struct ParallelExceptionSpec {
    severity: &'static str,
    reason_code: &'static str,
    owner_explanation: String,
}

struct ParallelComputation {
    canonical_deltas_json: Value,
    books_snapshot_json: Value,
    books_snapshot_sha256: String,
    balance_delta: Option<Decimal>,
    journal_count_delta: Option<i64>,
    bank_transaction_count_delta: Option<i64>,
    tax_amount_delta: Option<Decimal>,
    reconciliation_match_count_delta: Option<i64>,
    drift_classification: String,
    exceptions: Vec<ParallelExceptionSpec>,
}

fn schema_string_array<'a>(schema: &'a serde_json::Map<String, Value>, key: &str) -> Option<Vec<&'a str>> {
    let values = schema.get(key)?.as_array()?;
    if values.iter().all(Value::is_string) {
        Some(
            values
                .iter()
                .map(|value| value.as_str().expect("validated string array item"))
                .collect(),
        )
    } else {
        None
    }
}

fn member_schema_evidence_semantically_valid(schema: &serde_json::Map<String, Value>) -> bool {
    let Some(status) = schema["status"].as_str() else {
        return false;
    };
    let Some(object_type) = schema["inferred_object_type"].as_str() else {
        return false;
    };
    let Some(object_type_basis) = schema["object_type_basis"].as_str() else {
        return false;
    };
    let Some(required) = schema_string_array(schema, "required_families") else {
        return false;
    };
    let Some(matched) = schema_string_array(schema, "matched_required_families") else {
        return false;
    };
    let Some(missing) = schema_string_array(schema, "missing_required_families") else {
        return false;
    };
    let Some(preview) = schema_string_array(schema, "canonical_headers_preview") else {
        return false;
    };
    let Some(header_count) = schema["canonical_header_count"].as_u64() else {
        return false;
    };
    if object_type.is_empty()
        || schema["validation_detail"].as_str().is_none_or(str::is_empty)
        || schema["schema_version"].as_str() != Some(QBO_MEMBER_SCHEMA_VERSION)
        || !matches!(
            object_type_basis,
            "member_context" | "canonical_headers" | "no_supported_object_type"
        )
        || preview.len() > 4
        || preview.iter().any(|header| header.chars().count() > 48)
    {
        return false;
    }
    let hash_valid = schema["canonical_headers_sha256"]
        .as_str()
        .is_some_and(|hash| hash.len() == 64);
    let core_transaction = matches!(object_type, "bank_transaction" | "journal_entry");
    if core_transaction {
        let expected = core_transaction_schema_families(object_type);
        let mut accounted = matched.clone();
        accounted.extend(missing.iter().copied());
        accounted.sort_unstable();
        let mut expected_sorted = expected.clone();
        expected_sorted.sort_unstable();
        if required != expected || accounted != expected_sorted {
            return false;
        }
        match status {
            "valid" => missing.is_empty() && matched == required && hash_valid && header_count > 0,
            "invalid" => true,
            _ => false,
        }
    } else {
        let arrays_empty = required.is_empty() && matched.is_empty() && missing.is_empty();
        arrays_empty
            && match status {
                "not_required" => hash_valid && header_count > 0,
                "unavailable" => !hash_valid && header_count == 0,
                _ => false,
            }
    }
}

#[allow(clippy::too_many_arguments)]
async fn compute_parallel_comparison(
    workspace_id: Uuid,
    root: &BatchRow,
    delta: &BatchRow,
    period_start: Date,
    period_end: Date,
    currency_code: &str,
    financial_account_id: Option<Uuid>,
    state: &WorkspaceStateRow,
    event: &EpochEventRow,
    artifact: &UploadedArtifactRow,
) -> laravel::Result<ParallelComputation> {
    let oracle_batch = root.clone();
    let oracle = load_verification_oracle(workspace_id, &oracle_batch).await?;
    let delta_rows = load_source_objects(workspace_id, delta.id).await?;
    let baseline_rows = load_root_chain_source_objects(workspace_id, root.id).await?;
    let mut evidence_object_types = delta_rows
        .iter()
        .map(|row| row.source_object_type.clone())
        .collect::<BTreeSet<_>>();
    let mut source_member_coverage = Vec::new();
    let source_members = artifact.metadata["members"].as_array();
    let member_metadata_present = source_members.is_some();
    let declared_member_count = artifact.metadata["member_count"].as_u64();
    let member_metadata_entries_valid = source_members.is_some_and(|members| {
        members.iter().all(|member| {
            let schema = member["schema_validation"].as_object();
            member["member_name"].as_str().is_some_and(|name| !name.is_empty())
                && member["content_sha256"].as_str().is_some_and(|hash| hash.len() == 64)
                && member["row_count"].as_u64().is_some()
                && (member["sheet_name"].is_null() || member["sheet_name"].as_str().is_some())
                && schema.is_some_and(|schema| {
                    schema["status"].as_str().is_some()
                        && schema["inferred_object_type"].as_str().is_some()
                        && schema["object_type_basis"].as_str().is_some()
                        && schema["schema_version"].as_str().is_some()
                        && schema["canonical_header_count"].as_u64().is_some()
                        && schema["canonical_headers_preview"].as_array().is_some()
                        && schema["required_families"].as_array().is_some()
                        && schema["matched_required_families"].as_array().is_some()
                        && schema["missing_required_families"].as_array().is_some()
                        && (schema["canonical_headers_sha256"].is_null()
                            || schema["canonical_headers_sha256"]
                                .as_str()
                                .is_some_and(|hash| hash.len() == 64))
                        && member_schema_evidence_semantically_valid(schema)
                })
        })
    });
    let member_metadata_structurally_complete = member_metadata_present
        && member_metadata_entries_valid
        && declared_member_count == source_members.map(|members| members.len() as u64);
    let mut invalid_core_schema_members = Vec::new();
    if let Some(members) = source_members {
        for member in members {
            let schema = &member["schema_validation"];
            let object_type = schema["inferred_object_type"].as_str().unwrap_or("unsupported");
            let core_transaction = matches!(object_type, "bank_transaction" | "journal_entry");
            let schema_valid = schema["status"].as_str() == Some("valid");
            let recognized = if core_transaction {
                schema_valid
            } else {
                object_type != "unsupported"
            };
            if core_transaction && !schema_valid {
                invalid_core_schema_members.push(json!({
                    "member_name": member["member_name"],
                    "sheet_name": member["sheet_name"],
                    "inferred_object_type": object_type,
                    "schema_status": schema["status"],
                    "validation_detail": schema["validation_detail"],
                    "missing_required_families": schema["missing_required_families"],
                }));
            }
            if recognized {
                evidence_object_types.insert(object_type.to_string());
            }
            source_member_coverage.push(json!({
                "member_name": member["member_name"],
                "sheet_name": member["sheet_name"],
                "row_count": member["row_count"],
                "content_sha256": member["content_sha256"],
                "inferred_object_type": object_type,
                "recognized": recognized,
                "schema_validation": schema,
            }));
        }
    }
    let delta_object_types = evidence_object_types;
    let required_transaction_object_types = ["bank_transaction", "journal_entry"];
    let missing_transaction_object_types = required_transaction_object_types
        .iter()
        .filter(|object_type| !delta_object_types.contains(**object_type))
        .map(|object_type| object_type.to_string())
        .collect::<Vec<_>>();
    let invalid_core_schema_count = invalid_core_schema_members.len();
    let core_schema_coverage_valid = invalid_core_schema_members.is_empty();
    let member_metadata_complete = member_metadata_structurally_complete && core_schema_coverage_valid;
    let object_family_coverage = json!({
        "policy": "core_transaction_members_must_be_recognizable_even_when_empty; absence_of_a_member_is_not_evidence_of_absence",
        "required_transaction_object_types": required_transaction_object_types,
        "recognized_object_types": delta_object_types.iter().collect::<Vec<_>>(),
        "missing_transaction_object_types": missing_transaction_object_types,
        "source_members": source_member_coverage,
        "member_metadata_present": member_metadata_present,
        "declared_member_count": declared_member_count,
        "member_metadata_entries_valid": member_metadata_entries_valid,
        "member_metadata_structurally_complete": member_metadata_structurally_complete,
        "member_metadata_complete": member_metadata_complete,
        "invalid_core_schema_member_count": invalid_core_schema_count,
        "invalid_core_schema_members": invalid_core_schema_members,
        "complete": missing_transaction_object_types.is_empty() && member_metadata_complete && core_schema_coverage_valid,
    });
    let period_delta_rows = delta_rows
        .iter()
        .filter(|row| row_in_evidence_scope(row, period_start, period_end))
        .cloned()
        .collect::<Vec<_>>();
    let period_baseline_rows = baseline_rows
        .iter()
        .filter(|row| {
            row_in_evidence_scope(row, period_start, period_end) && delta_object_types.contains(&row.source_object_type)
        })
        .cloned()
        .collect::<Vec<_>>();
    let journal_rows = delta_rows
        .iter()
        .filter(|row| matches!(row.source_object_type.as_str(), "journal_entry" | "opening_balance"))
        .cloned()
        .collect::<Vec<_>>();
    let baseline_journal_rows = baseline_rows
        .iter()
        .filter(|row| matches!(row.source_object_type.as_str(), "journal_entry" | "opening_balance"))
        .cloned()
        .collect::<Vec<_>>();

    let mut evidence_problems = oracle.problems.clone();
    let missing_transaction_object_type_count = object_family_coverage["missing_transaction_object_types"]
        .as_array()
        .map(Vec::len)
        .unwrap_or(0);
    if invalid_core_schema_count > 0 {
        let member_details = object_family_coverage["invalid_core_schema_members"]
            .as_array()
            .map(|members| {
                members
                    .iter()
                    .map(|member| {
                        format!(
                            "{}:{} missing {}",
                            member["member_name"].as_str().unwrap_or("unknown-member"),
                            member["inferred_object_type"].as_str().unwrap_or("unknown-type"),
                            member["missing_required_families"]
                                .as_array()
                                .map(|families| families.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(","))
                                .unwrap_or_default()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; ")
            })
            .unwrap_or_default();
        evidence_problems.push(format!(
            "delta artifact contains wrong or unproven core transaction schema evidence; malformed or schema-invalid empty members cannot count as coverage ({member_details})"
        ));
    }
    if missing_transaction_object_type_count > 0 {
        evidence_problems.push(format!(
            "delta extract omits recognizable core transaction member coverage for {}; omission is not evidence that QuickBooks had no rows",
            object_family_coverage["missing_transaction_object_types"]
                .as_array()
                .map(|items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(","))
                .unwrap_or_default()
        ));
    }
    if !member_metadata_complete {
        evidence_problems.push(
            "delta artifact member coverage metadata is absent, malformed, inconsistent with its declared member count, or core-schema-invalid; empty-member coverage cannot be proven complete".to_string(),
        );
    }
    if delta_rows.is_empty() && delta_object_types.is_empty() {
        evidence_problems.push(
            "delta extract contains no typed source rows or recognizable source members; comparison input evidence is incomplete".to_string(),
        );
    }
    let unusable_delta_rows = delta_rows.iter().filter(|row| !row.usable()).collect::<Vec<_>>();
    if !unusable_delta_rows.is_empty() {
        evidence_problems.push(format!(
            "delta extract contains {} unusable, malformed, unresolved, or quarantined source rows; comparison input evidence is incomplete",
            unusable_delta_rows.len()
        ));
    }
    let expected_journals = match build_expected_journals(workspace_id, &oracle_batch, &journal_rows, &oracle).await {
        Ok(journals) => journals
            .into_iter()
            .filter(|journal| journal.entry_date >= period_start && journal.entry_date <= period_end)
            .collect::<Vec<_>>(),
        Err(error) => {
            evidence_problems.push(format!(
                "QuickBooks journal evidence cannot be recomputed through the immutable migration oracle: {error}"
            ));
            Vec::new()
        }
    };
    let mut target_effect_problems = Vec::new();
    match build_expected_journals(workspace_id, &oracle_batch, &baseline_journal_rows, &oracle).await {
        Ok(shadow_expected_journals) => {
            match validate_committed_journal_effects(workspace_id, root.id, &shadow_expected_journals).await {
                Ok(problems) => target_effect_problems.extend(problems),
                Err(error) => target_effect_problems.push(
                    format!(
                        "committed journal effects could not be compared against the immutable shadow oracle: {error}"
                    )
                    .into(),
                ),
            }
        }
        Err(error) => evidence_problems.push(format!(
            "root-chain shadow journal evidence cannot be recomputed through the immutable migration oracle: {error}"
        )),
    }
    let (remediation_artifacts, remediation_problems) =
        inspect_remediation_journal_artifacts(workspace_id, root.id).await?;
    evidence_problems.extend(remediation_problems);
    let actual_ledger = load_actual_ledger(workspace_id, root.id, &remediation_artifacts).await?;
    let actual_period_lines = actual_ledger
        .lines
        .iter()
        .filter(|line| line.entry_date >= period_start && line.entry_date <= period_end)
        .cloned()
        .collect::<Vec<_>>();

    let mut journal_control = compare_journal_period(&expected_journals, &actual_period_lines, currency_code);
    if financial_account_id.is_some()
        && let Some(object) = journal_control.as_object_mut()
    {
        object.insert(
            "financial_account_scope_applicability".to_string(),
            json!("not_scoped_in_v1_whole_period_values; the nullable financial-account scope is applied only to bank-transaction controls because hash-only file evidence cannot truthfully partition journal object counts by financial account"),
        );
    }
    let (mut expected_bank, _usage, bank_expected_problems) = expected_bank_amounts(root, &period_delta_rows, &oracle)?;
    evidence_problems.extend(
        bank_expected_problems
            .into_iter()
            .map(|problem| problem.owner_explanation),
    );
    evidence_problems.extend(
        inspect_remediation_bank_artifacts(workspace_id, root.id)
            .await?
            .into_iter()
            .map(|problem| problem.owner_explanation),
    );
    match validate_bank_object_item_lineage(workspace_id, root, &baseline_rows, &oracle).await {
        Ok(problems) => target_effect_problems.extend(problems),
        Err(error) => target_effect_problems.push(
            format!(
                "committed bank staging effects could not be compared against the immutable shadow oracle: {error}"
            )
            .into(),
        ),
    }
    let (_actual_bank_all, actual_bank_rows, bank_actual_problems) = actual_bank_amounts(workspace_id, root.id).await?;
    evidence_problems.extend(
        bank_actual_problems
            .into_iter()
            .map(|problem| problem.owner_explanation),
    );
    let actual_period_bank_rows = actual_bank_rows
        .iter()
        .filter(|row| row.transaction_date >= period_start && row.transaction_date <= period_end)
        .cloned()
        .collect::<Vec<_>>();
    let mut actual_bank = aggregate_bank_rows(&actual_period_bank_rows);
    if let Some(scope) = financial_account_id {
        expected_bank.retain(|account, _| *account == scope);
        actual_bank.retain(|account, _| *account == scope);
    }
    let bank_account_ids = expected_bank
        .keys()
        .chain(actual_bank.keys())
        .copied()
        .collect::<BTreeSet<_>>();
    #[derive(db::FromRow)]
    struct FinancialAccountCurrencyRow {
        id: Uuid,
        currency_code: String,
    }
    let financial_account_currencies: Vec<FinancialAccountCurrencyRow> =
        db::query!("SELECT id, currency_code FROM financial_accounts WHERE workspace_id = {workspace_id}")
            .select_as()
            .await?;
    let bank_account_currencies = financial_account_currencies
        .into_iter()
        .filter(|row| bank_account_ids.contains(&row.id))
        .map(|row| (row.id, row.currency_code))
        .collect::<BTreeMap<_, _>>();
    for (account_id, account_currency) in &bank_account_currencies {
        if account_currency != currency_code {
            evidence_problems.push(format!(
                "bank comparison for financial account {account_id} is in native currency {account_currency}, not comparison currency {currency_code}; hash-only file parallel-run v1 does not convert bank control totals across currencies"
            ));
        }
    }
    for account_id in bank_account_ids
        .iter()
        .filter(|account_id| !bank_account_currencies.contains_key(*account_id))
    {
        evidence_problems.push(format!(
            "bank comparison financial account {account_id} is missing current currency evidence"
        ));
    }
    let bank_control = compare_bank_period(&expected_bank, &actual_bank, &bank_account_currencies);
    let mut tax_control = compare_tax_period(&expected_journals, &actual_period_lines);
    if financial_account_id.is_some()
        && let Some(object) = tax_control.as_object_mut()
    {
        object.insert(
            "financial_account_scope_applicability".to_string(),
            json!("not_scoped_in_v1_whole_period_values"),
        );
    }
    let row_hash_evidence = compare_row_hash_evidence(&period_baseline_rows, &period_delta_rows);
    let prior_delta_batch =
        load_prior_delta_batch(workspace_id, root.id, &delta.operation_scope_key, period_start).await?;
    let prior_extract_row_hash_evidence = if let Some(prior_batch) = prior_delta_batch {
        let prior_rows = load_source_objects(workspace_id, prior_batch.id).await?;
        let scoped_prior_rows = prior_rows
            .iter()
            .filter(|row| {
                row_in_evidence_scope(row, period_start, period_end)
                    && delta_object_types.contains(&row.source_object_type)
            })
            .cloned()
            .collect::<Vec<_>>();
        let mut evidence = compare_row_hash_evidence(&scoped_prior_rows, &period_delta_rows);
        if let Some(object) = evidence.as_object_mut() {
            object.insert("prior_delta_batch_id".to_string(), json!(prior_batch.id));
            object.insert(
                "prior_delta_operation_window".to_string(),
                json!({
                    "start": prior_batch.operation_window_start.map(|date| date.to_string()),
                    "end": prior_batch.operation_window_end.map(|date| date.to_string()),
                }),
            );
        }
        evidence
    } else {
        json!({
            "prior_delta_batch_id": null,
            "basis": "first delta extract in this operation scope; root-chain migration evidence is the shadow baseline",
        })
    };

    let watermark_coverage =
        load_watermark_coverage(workspace_id, root.id, &delta.operation_scope_key, delta.id).await?;
    if !watermark_coverage["complete"].as_bool().unwrap_or(false) {
        evidence_problems.push(
            "same-scope watermark coverage is not contiguous; an uncovered evidence interval cannot support a no-drift classification".to_string(),
        );
    }
    let operational_write_evidence = load_operational_write_evidence(workspace_id, root.id).await?;
    let operational_write_detected = operational_write_evidence["total_count"].as_i64().unwrap_or(0) > 0
        || actual_ledger.nonmigration_header_count > 0;
    let correction_activity = load_corrective_activity(workspace_id, root.id, period_start, period_end).await?;
    let control_difference = journal_control["difference_detected"].as_bool().unwrap_or(false)
        || bank_control["difference_detected"].as_bool().unwrap_or(false)
        || tax_control["difference_detected"].as_bool().unwrap_or(false);
    let row_difference = row_hash_evidence["missing_count"].as_i64().unwrap_or(0)
        + row_hash_evidence["new_count"].as_i64().unwrap_or(0)
        > 0;
    let unresolved = !evidence_problems.is_empty();
    let migration_target_effect_mismatch = !target_effect_problems.is_empty()
        || (control_difference && !row_difference && !correction_activity && evidence_problems.is_empty());
    let drift_classification = if operational_write_detected || migration_target_effect_mismatch {
        "operational_write_drift"
    } else if unresolved {
        "unresolved"
    } else if row_difference {
        "source_change"
    } else if control_difference && correction_activity {
        "target_correction"
    } else {
        "none"
    };

    let mut exceptions = Vec::new();
    if operational_write_detected || migration_target_effect_mismatch {
        exceptions.push(ParallelExceptionSpec {
            severity: "critical",
            reason_code: "parallel_operational_write_drift",
            owner_explanation: if migration_target_effect_mismatch {
                "Books migration-linked effects differ from unchanged QuickBooks row-hash evidence without corrective-remediation provenance; this is unauthorized target mutation or bypass incident evidence, not source drift.".to_string()
            } else {
                "Operational Books writes outside migration lineage were detected during a hard-read-only shadow epoch; this is an incident, not ordinary drift.".to_string()
            },
        });
    }
    if row_hash_evidence["missing_count"].as_i64().unwrap_or(0) > 0 {
        exceptions.push(ParallelExceptionSpec {
            severity: "warning",
            reason_code: "parallel_hash_rows_missing",
            owner_explanation: "Rows present in prior immutable evidence are absent from this file extract. Hash-only file evidence cannot prove deletion, edit, omission, or filter change; no source row was tombstoned.".to_string(),
        });
    }
    if row_hash_evidence["new_count"].as_i64().unwrap_or(0) > 0 {
        exceptions.push(ParallelExceptionSpec {
            severity: "warning",
            reason_code: "parallel_hash_rows_new",
            owner_explanation: "Rows in this file extract have no exact row-hash counterpart in prior immutable evidence. They may be new rows or one side of an edit; they are not exact QuickBooks object lineage.".to_string(),
        });
    }
    if row_hash_evidence["ordering_instability"].as_bool().unwrap_or(false) {
        exceptions.push(ParallelExceptionSpec {
            severity: "warning",
            reason_code: "parallel_hash_ordering_instability",
            owner_explanation: "Indistinguishable canonical rows changed export ordering. Hash-only file evidence cannot assign stable duplicate ordinals across extracts, so this is data-quality evidence rather than exact object drift.".to_string(),
        });
    }
    if unresolved {
        exceptions.push(ParallelExceptionSpec {
            severity: "critical",
            reason_code: "parallel_comparison_unresolved",
            owner_explanation: "The comparison oracle or immutable input evidence is incomplete, so the affected control surface is unresolved rather than silently absorbed.".to_string(),
        });
    } else if control_difference && drift_classification == "target_correction" {
        exceptions.push(ParallelExceptionSpec {
            severity: "warning",
            reason_code: "parallel_target_correction_drift",
            owner_explanation: "Control differences are associated with explicit corrective-remediation evidence in the migration root chain.".to_string(),
        });
    } else if control_difference && !migration_target_effect_mismatch {
        exceptions.push(ParallelExceptionSpec {
            severity: "warning",
            reason_code: "parallel_control_total_drift",
            owner_explanation: "QuickBooks-authoritative period control totals differ from the Books shadow state under zero tolerance.".to_string(),
        });
    }

    let journal_count_delta = journal_control["count_delta"].as_i64();
    let bank_transaction_count_delta = bank_control["count_delta"].as_i64();
    let tax_amount_delta = tax_control["amount_delta"]
        .as_str()
        .and_then(|raw| raw.parse::<Decimal>().ok());
    let exception_aging = load_exception_aging(workspace_id, root.id).await?;
    let mut prior_comparison = load_prior_comparison_summary(
        workspace_id,
        root.id,
        period_end,
        &delta.operation_scope_key,
        currency_code,
        financial_account_id,
        state.comparison_epoch,
    )
    .await?;
    if let Some(object) = prior_comparison.as_object_mut() {
        let current_journal = journal_count_delta;
        let current_bank = bank_transaction_count_delta;
        let prior_journal = object.get("prior_journal_count_delta").and_then(Value::as_i64);
        let prior_bank = object.get("prior_bank_transaction_count_delta").and_then(Value::as_i64);
        object.insert("current_drift_classification".to_string(), json!(drift_classification));
        object.insert("current_journal_count_delta".to_string(), json!(current_journal));
        object.insert("current_bank_transaction_count_delta".to_string(), json!(current_bank));
        object.insert(
            "journal_count_delta_change_since_prior".to_string(),
            prior_journal.map_or(Value::Null, |prior| json!(current_journal.unwrap_or(0) - prior)),
        );
        object.insert(
            "bank_transaction_count_delta_change_since_prior".to_string(),
            prior_bank.map_or(Value::Null, |prior| json!(current_bank.unwrap_or(0) - prior)),
        );
        object.insert(
            "measurement_basis".to_string(),
            json!("same operation scope key, currency, and nullable financial-account scope; overlapping independent monthly/weekly series do not contaminate each other"),
        );
    }
    let quickbooks_rows_json = period_delta_rows.iter().map(row_evidence_json).collect::<Vec<_>>();
    let baseline_rows_json = period_baseline_rows.iter().map(row_evidence_json).collect::<Vec<_>>();
    let oracle_evidence = oracle_evidence_json(&oracle);
    let books_snapshot_json = json!({
        "schema_version": BOOKS_SNAPSHOT_GENERATOR_VERSION,
        "authority": {
            "authoritative_system": state.current_authoritative_system,
            "books_system_role": "shadow",
            "comparison_epoch": state.comparison_epoch,
            "epoch_opening_event_id": event.id,
            "migration_interaction_mode": state.migration_interaction_mode,
            "parallel_run_write_policy": "hard_read_only",
            "write_back": "none",
        },
        "scope": comparison_scope_json(period_start, period_end, currency_code, financial_account_id),
        "root_batch_id": root.id,
        "root_migration_mode": root.migration_mode.as_str(),
        "operation_scope_key": delta.operation_scope_key.as_str(),
        "delta_batch_id": delta.id,
        "quickbooks_snapshot_artifact_id": artifact.id,
        "quickbooks_snapshot_sha256": artifact.payload_sha256,
        "quickbooks_canonical_snapshot_sha256": delta.source_snapshot_sha256.as_deref(),
        "oracle_evidence": oracle_evidence,
        "coverage_completeness": {
            "object_families": object_family_coverage,
            "watermark": watermark_coverage,
        },
        "quickbooks_period_source_rows": quickbooks_rows_json,
        "baseline_period_source_rows": baseline_rows_json,
        "books_period_journal_lines": actual_period_lines.iter().map(actual_journal_line_json).collect::<Vec<_>>(),
        "books_period_bank_rows": actual_period_bank_rows.iter().map(actual_bank_row_json).collect::<Vec<_>>(),
        "remediated_journal_header_ids": remediation_artifacts.header_ids.iter().collect::<Vec<_>>(),
        "operational_write_evidence": operational_write_evidence,
        "identity_semantics": {
            "identity_basis": "hash_only_file_row",
            "copy": HASH_ONLY_COPY,
        },
    });
    let books_snapshot_bytes = serde_json::to_vec(&books_snapshot_json)
        .map_err(|error| laravel::Error::msg(format!("books snapshot canonical serialization failed: {error}")))?;
    let books_snapshot_sha256 = hex::encode(Sha256::digest(&books_snapshot_bytes));

    let canonical_deltas_json = json!({
        "version": PARALLEL_COMPARISON_VERSION,
        "verification_oracle": {
            "verifier_version": VERIFIER_VERSION,
            "rule_version": RULE_VERSION,
        },
        "books_snapshot_generator_version": BOOKS_SNAPSHOT_GENERATOR_VERSION,
        "authoritative_system": "quickbooks_online",
        "books_system_role": "shadow",
        "quickbooks_authoritative_copy": "QuickBooks remains authoritative until cutoff/signoff; Books is a read-only shadow and no write-back or bidirectional synchronization exists.",
        "write_back": "none",
        "identity_semantics": {
            "identity_basis": "hash_only_file_row",
            "copy": HASH_ONLY_COPY,
            "exact_per_object_lineage_claim": false,
        },
        "scope": comparison_scope_json(period_start, period_end, currency_code, financial_account_id),
        "root_migration_mode": root.migration_mode.as_str(),
        "operation_scope_key": delta.operation_scope_key.as_str(),
        "comparison_epoch": state.comparison_epoch,
        "parallel_run_write_policy": "hard_read_only",
        "authority_transition_event_id": event.id,
        "snapshots": {
            "quickbooks_artifact_id": artifact.id,
            "quickbooks_sha256": artifact.payload_sha256,
            "quickbooks_canonical_snapshot_sha256": delta.source_snapshot_sha256.as_deref(),
            "books_sha256": books_snapshot_sha256,
        },
        "controls": {
            "journal": journal_control,
            "bank": bank_control,
            "tax": tax_control,
            "cash_bank_closing_balance": {
                "result": "not_evaluable_from_hash_only_periodic_file_exports",
                "balance_delta": null,
                "reason": "The PR20a evidence does not prove complete repeatable cumulative extracts or stable object identity, so this lane does not claim exact closing balances from overlapping periodic file windows.",
            },
            "reconciliation": {
                "result": "not_applicable",
                "reason": "QuickBooks file evidence in PR20a does not provide authoritative reconciliation-match state for this lane.",
            },
        },
        "coverage_completeness": {
            "object_families": object_family_coverage,
            "watermark": watermark_coverage,
        },
        "bounded_input_set": {
            "quickbooks_period_source_row_count": quickbooks_rows_json.len(),
            "baseline_period_source_row_count": baseline_rows_json.len(),
            "books_period_journal_line_count": actual_period_lines.len(),
            "books_period_bank_row_count": actual_period_bank_rows.len(),
            "completeness_basis": "the immutable QuickBooks artifact and Books snapshot artifact named by this report contain the complete bounded row sets used for this comparison",
        },
        "row_hash_evidence": row_hash_evidence,
        "row_hash_drift_since_prior_extract": prior_extract_row_hash_evidence,
        "drift": {
            "classification": drift_classification,
            "control_difference_detected": control_difference,
            "row_hash_difference_detected": row_difference,
            "operational_write_detected": operational_write_detected || migration_target_effect_mismatch,
            "migration_target_effect_mismatch_without_corrective_evidence": migration_target_effect_mismatch,
            "target_effect_problem_count": target_effect_problems.len(),
            "target_effect_problem_examples": target_effect_problems
                .iter()
                .take(20)
                .map(|problem| problem.owner_explanation.as_str())
                .collect::<Vec<_>>(),
            "target_effect_problem_truncated": target_effect_problems.len() > 20,
            "target_effect_validation_scope": "full root-chain generated journal and bank effects; exact oracle/lineage tampering is an integrity incident even when aggregate period controls still match",
            "corrective_remediation_activity_detected": correction_activity,
            "oracle_or_evidence_problems": evidence_problems,
        },
        "drift_since_prior_period": prior_comparison,
        "unresolved_exception_aging": exception_aging,
        "zero_tolerance_policy": {"policy": "exact_scale8_zero_tolerance", "scale": MONEY_SCALE},
    });

    Ok(ParallelComputation {
        canonical_deltas_json,
        books_snapshot_json,
        books_snapshot_sha256,
        balance_delta: None,
        journal_count_delta,
        bank_transaction_count_delta,
        tax_amount_delta,
        reconciliation_match_count_delta: None,
        drift_classification: drift_classification.to_string(),
        exceptions,
    })
}

fn comparison_scope_json(start: Date, end: Date, currency: &str, financial_account_id: Option<Uuid>) -> Value {
    json!({
        "period_start": start.to_string(),
        "period_end": end.to_string(),
        "currency_code": currency,
        "financial_account_id": financial_account_id,
    })
}

fn row_in_evidence_scope(row: &SourceObjectRow, start: Date, end: Date) -> bool {
    if !matches!(
        row.source_object_type.as_str(),
        "journal_entry" | "opening_balance" | "bank_transaction"
    ) {
        return true;
    }
    let Some(raw) = payload_text(
        &row.canonical_payload_json,
        &["date", "transaction_date", "txn_date", "posting_date"],
    ) else {
        return false;
    };
    parse_migration_date(&raw).is_ok_and(|date| date >= start && date <= end)
}

fn row_evidence_json(row: &SourceObjectRow) -> Value {
    json!({
        "object_identity_id": row.object_identity_id,
        "migration_object_id": row.migration_object_id,
        "source_object_type": row.source_object_type,
        "object_dedupe_sha256": row.object_dedupe_sha256,
        "disposition": row.disposition,
        "usable": row.usable(),
        "canonical_payload_json": row.canonical_payload_json,
    })
}

fn actual_journal_line_json(line: &ActualJournalLineRow) -> Value {
    json!({
        "journal_header_id": line.journal_header_id,
        "status": line.status,
        "entry_date": line.entry_date.to_string(),
        "account_id": line.account_id,
        "debit": line.debit.round(MONEY_SCALE).normalized().to_string(),
        "credit": line.credit.round(MONEY_SCALE).normalized().to_string(),
        "currency_code": line.currency_code,
        "foreign_debit": line.foreign_debit.round(MONEY_SCALE).normalized().to_string(),
        "foreign_credit": line.foreign_credit.round(MONEY_SCALE).normalized().to_string(),
        "tax_code_id": line.tax_code_id,
    })
}

fn actual_bank_row_json(row: &ActualBankRow) -> Value {
    json!({
        "object_identity_id": row.object_identity_id,
        "financial_account_id": row.financial_account_id,
        "transaction_date": row.transaction_date.to_string(),
        "amount": row.amount.round(MONEY_SCALE).normalized().to_string(),
        "direction": row.direction,
    })
}

fn oracle_evidence_json(oracle: &crate::migration::verification::VerificationOracle) -> Value {
    let targets = oracle
        .targets
        .iter()
        .map(|((object_identity_id, subject_type), target)| {
            json!({
                "object_identity_id": object_identity_id,
                "subject_type": subject_type,
                "target_id": target.target_id,
                "mapping_version": target.mapping_version,
                "decision_id": target.decision_id,
                "decision_type": target.decision_type,
                "decision_sha256": target.decision_sha256,
                "decision_dependency_input_sha256": target.decision_dependency_input_sha256,
            })
        })
        .collect::<Vec<_>>();
    json!({
        "verifier_version": VERIFIER_VERSION,
        "rule_version": RULE_VERSION,
        "targets": targets,
        "financial_candidates": oracle.financial_candidates.iter().map(|candidate| json!({
            "financial_account_id": candidate.financial_account_id,
            "ledger_account_id": candidate.ledger_account_id,
            "currency_code": candidate.currency_code,
            "keys": candidate.keys.iter().collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

fn decimal_json(value: &Decimal) -> Value {
    json!(value.round(MONEY_SCALE).normalized().to_string())
}

fn compare_decimal_control(expected: Decimal, actual: Decimal) -> (Value, bool) {
    let delta = (&actual - &expected).round(MONEY_SCALE);
    let different = delta != Decimal::from(0_i64);
    (
        json!({
            "expected": expected.round(MONEY_SCALE).normalized().to_string(),
            "actual": actual.round(MONEY_SCALE).normalized().to_string(),
            "delta": delta.normalized().to_string(),
            "result": if different { "documented_difference" } else { "matched" },
        }),
        different,
    )
}

fn compare_journal_period(
    expected_journals: &[crate::migration::verification::ExpectedJournal],
    actual_lines: &[ActualJournalLineRow],
    currency_code: &str,
) -> Value {
    let expected_count = expected_journals.len() as i64;
    let mut actual_headers = BTreeSet::new();
    let zero = Decimal::from(0_i64);
    let mut expected_debit = zero.clone();
    let mut expected_credit = zero.clone();
    let mut expected_by_account = BTreeMap::<Uuid, Amounts>::new();
    for journal in expected_journals {
        for line in &journal.lines {
            expected_debit = (&expected_debit + &line.debit).round(MONEY_SCALE);
            expected_credit = (&expected_credit + &line.credit).round(MONEY_SCALE);
            if !matches!(journal.state, crate::migration::journal_history::PlannedState::Voided) {
                expected_by_account
                    .entry(line.account_id)
                    .or_insert_with(Amounts::zero)
                    .add(&line.debit, &line.credit);
            }
        }
    }
    let mut actual_debit = zero.clone();
    let mut actual_credit = zero;
    let mut actual_by_account = BTreeMap::<Uuid, Amounts>::new();
    for line in actual_lines {
        actual_headers.insert(line.journal_header_id);
        actual_debit = (&actual_debit + &line.debit).round(MONEY_SCALE);
        actual_credit = (&actual_credit + &line.credit).round(MONEY_SCALE);
        if line.status == "posted" {
            actual_by_account
                .entry(line.account_id)
                .or_insert_with(Amounts::zero)
                .add(&line.debit, &line.credit);
        }
    }
    let actual_count = actual_headers.len() as i64;
    let count_delta = actual_count - expected_count;
    let (debit_control, debit_diff) = compare_decimal_control(expected_debit, actual_debit);
    let (credit_control, credit_diff) = compare_decimal_control(expected_credit, actual_credit);
    let account_ids = expected_by_account
        .keys()
        .chain(actual_by_account.keys())
        .copied()
        .collect::<BTreeSet<_>>();
    let mut account_controls = Vec::new();
    let mut account_diff = false;
    for account_id in account_ids {
        let expected = expected_by_account
            .get(&account_id)
            .cloned()
            .unwrap_or_else(Amounts::zero);
        let actual = actual_by_account
            .get(&account_id)
            .cloned()
            .unwrap_or_else(Amounts::zero);
        let (control, different) = compare_decimal_control(expected.net_debit(), actual.net_debit());
        account_diff |= different;
        account_controls.push(json!({
            "account_id": account_id,
            "measure": "period_net_debit_movement",
            "control": control,
        }));
    }
    json!({
        "comparison": "exact scale-8 QuickBooks-authoritative versus Books-shadow journal period activity; not a closing-balance claim",
        "currency_code": currency_code,
        "expected_count": expected_count,
        "actual_count": actual_count,
        "count_delta": count_delta,
        "count_result": if count_delta == 0 { "matched" } else { "documented_difference" },
        "debit_total": debit_control,
        "credit_total": credit_control,
        "account_movements": account_controls,
        "difference_detected": count_delta != 0 || debit_diff || credit_diff || account_diff,
    })
}

fn aggregate_bank_rows(rows: &[ActualBankRow]) -> BTreeMap<Uuid, BankAmounts> {
    let mut actual = BTreeMap::<Uuid, BankAmounts>::new();
    for row in rows {
        actual
            .entry(row.financial_account_id)
            .or_insert_with(BankAmounts::zero)
            .add(&row.amount, &row.direction);
    }
    actual
}

fn compare_bank_period(
    expected: &BTreeMap<Uuid, BankAmounts>,
    actual: &BTreeMap<Uuid, BankAmounts>,
    account_currencies: &BTreeMap<Uuid, String>,
) -> Value {
    let account_ids = expected.keys().chain(actual.keys()).copied().collect::<BTreeSet<_>>();
    let mut controls = Vec::new();
    let mut expected_count = 0_i64;
    let mut actual_count = 0_i64;
    let mut difference = false;
    for account_id in account_ids {
        let expected_amounts = expected.get(&account_id).cloned().unwrap_or_else(BankAmounts::zero);
        let actual_amounts = actual.get(&account_id).cloned().unwrap_or_else(BankAmounts::zero);
        expected_count += expected_amounts.count;
        actual_count += actual_amounts.count;
        let count_delta = actual_amounts.count - expected_amounts.count;
        let (inflow_control, inflow_diff) = compare_decimal_control(expected_amounts.inflow, actual_amounts.inflow);
        let (outflow_control, outflow_diff) = compare_decimal_control(expected_amounts.outflow, actual_amounts.outflow);
        difference |= count_delta != 0 || inflow_diff || outflow_diff;
        controls.push(json!({
            "financial_account_id": account_id,
            "currency_code": account_currencies.get(&account_id),
            "expected_count": expected_amounts.count,
            "actual_count": actual_amounts.count,
            "count_delta": count_delta,
            "inflow_total": inflow_control,
            "outflow_total": outflow_control,
        }));
    }
    let count_delta = actual_count - expected_count;
    json!({
        "comparison": "exact scale-8 bank transaction count and inflow/outflow movement by financial account for the comparison period; amounts are native financial-account currency and are never converted by this lane",
        "currency_semantics": "native_financial_account_currency_no_conversion",
        "expected_count": expected_count,
        "actual_count": actual_count,
        "count_delta": count_delta,
        "accounts": controls,
        "difference_detected": difference,
    })
}

fn compare_tax_period(
    expected_journals: &[crate::migration::verification::ExpectedJournal],
    actual_lines: &[ActualJournalLineRow],
) -> Value {
    let mut expected = BTreeMap::<(Uuid, Uuid), Amounts>::new();
    let zero = Decimal::from(0_i64);
    let mut expected_total = zero.clone();
    for journal in expected_journals {
        if matches!(journal.state, crate::migration::journal_history::PlannedState::Voided) {
            continue;
        }
        for line in &journal.lines {
            if let Some(tax_code_id) = line.tax_code_id {
                expected
                    .entry((tax_code_id, line.account_id))
                    .or_insert_with(Amounts::zero)
                    .add(&line.debit, &line.credit);
                expected_total = (&expected_total + &line.debit + &line.credit).round(MONEY_SCALE);
            }
        }
    }
    let mut actual = BTreeMap::<(Uuid, Uuid), Amounts>::new();
    let mut actual_total = zero;
    for line in actual_lines {
        if line.status == "posted"
            && let Some(tax_code_id) = line.tax_code_id
        {
            actual
                .entry((tax_code_id, line.account_id))
                .or_insert_with(Amounts::zero)
                .add(&line.debit, &line.credit);
            actual_total = (&actual_total + &line.debit + &line.credit).round(MONEY_SCALE);
        }
    }
    let keys = expected.keys().chain(actual.keys()).copied().collect::<BTreeSet<_>>();
    let mut rows = Vec::new();
    let mut detail_difference = false;
    for (tax_code_id, account_id) in keys {
        let expected_amounts = expected
            .get(&(tax_code_id, account_id))
            .cloned()
            .unwrap_or_else(Amounts::zero);
        let actual_amounts = actual
            .get(&(tax_code_id, account_id))
            .cloned()
            .unwrap_or_else(Amounts::zero);
        let (control, different) = compare_decimal_control(expected_amounts.net_debit(), actual_amounts.net_debit());
        detail_difference |= different;
        rows.push(json!({
            "tax_code_id": tax_code_id,
            "account_id": account_id,
            "net_debit": control,
        }));
    }
    let delta = (&actual_total - &expected_total).round(MONEY_SCALE);
    json!({
        "comparison": "exact scale-8 tax-coded journal movement by tax code and account for the comparison period",
        "expected_total_movement": decimal_json(&expected_total),
        "actual_total_movement": decimal_json(&actual_total),
        "amount_delta": delta.normalized().to_string(),
        "details": rows,
        "difference_detected": detail_difference || delta != Decimal::from(0_i64),
    })
}

fn row_evidence_key(row: &SourceObjectRow) -> String {
    let source = &row.canonical_payload_json["source"];
    dependency_input_sha256(&json!({
        "source_object_type": row.source_object_type,
        "object_dedupe_sha256": row.object_dedupe_sha256,
        "member_name": source["member_name"].as_str().unwrap_or_default(),
        "sheet_name": source["sheet_name"].as_str().unwrap_or_default(),
    }))
}

fn hash_row_evidence_refs(rows: &[SourceObjectRow], object_type: &str, dedupe_hash: &str) -> Value {
    let matching = rows
        .iter()
        .filter(|row| row.source_object_type == object_type && row_evidence_key(row) == dedupe_hash)
        .collect::<Vec<_>>();
    json!({
        "count": matching.len(),
        "rows": matching.iter().take(5).map(|row| json!({
            "object_identity_id": row.object_identity_id,
            "migration_object_id": row.migration_object_id,
        })).collect::<Vec<_>>(),
        "truncated": matching.len() > 5,
    })
}

fn compare_row_hash_evidence(baseline_rows: &[SourceObjectRow], delta_rows: &[SourceObjectRow]) -> Value {
    let baseline_counts = row_hash_counts(baseline_rows);
    let delta_counts = row_hash_counts(delta_rows);
    let keys = baseline_counts
        .keys()
        .chain(delta_counts.keys())
        .cloned()
        .collect::<BTreeSet<_>>();
    let mut unchanged_count = 0_i64;
    let mut missing = Vec::new();
    let mut new = Vec::new();
    let mut missing_count = 0_i64;
    let mut new_count = 0_i64;
    for key in keys {
        let before = baseline_counts.get(&key).copied().unwrap_or(0);
        let after = delta_counts.get(&key).copied().unwrap_or(0);
        let overlap = before.min(after);
        unchanged_count += overlap as i64;
        if before > after {
            missing_count += (before - after) as i64;
            missing.push(json!({
                "source_object_type": key.0,
                "object_dedupe_sha256": key.1,
                "row_evidence_key": key.2,
                "evidence_key_basis": "row content hash plus object type, member, and sheet context; never a QuickBooks object id",
                "missing_hash_instances": before - after,
                "baseline_rows": hash_row_evidence_refs(baseline_rows, &key.0, &key.2),
                "semantic": "absence is not a tombstone; possible deletion, edit, export omission, or filter change",
            }));
        }
        if after > before {
            new_count += (after - before) as i64;
            new.push(json!({
                "source_object_type": key.0,
                "object_dedupe_sha256": key.1,
                "row_evidence_key": key.2,
                "evidence_key_basis": "row content hash plus object type, member, and sheet context; never a QuickBooks object id",
                "new_hash_instances": after - before,
                "delta_rows": hash_row_evidence_refs(delta_rows, &key.0, &key.2),
                "semantic": "new hash-only row evidence; may be a new row or the edited counterpart of a missing row",
            }));
        }
    }
    let missing_groups_truncated = missing.len() > 100;
    let new_groups_truncated = new.len() > 100;
    missing.truncate(100);
    new.truncate(100);
    let ordering_instability = missing_count == 0
        && new_count == 0
        && row_ordering_sequences(baseline_rows) != row_ordering_sequences(delta_rows);
    json!({
        "comparison": "deterministic row-content multiset comparison evidence only; no exact QuickBooks object identity or lineage is claimed",
        "unchanged_hash_instances": unchanged_count,
        "missing_count": missing_count,
        "new_count": new_count,
        "ordering_instability": ordering_instability,
        "ordering_instability_basis": "canonical row_number order within object type, member, and sheet; ordering changes are data-quality evidence, not object identity",
        "missing_in_current_quickbooks_extract": missing,
        "new_in_current_quickbooks_extract": new,
        "missing_groups_truncated": missing_groups_truncated,
        "new_groups_truncated": new_groups_truncated,
        "missing_rows_auto_removed": false,
        "changed_objects_semantics": "edits are represented only as missing-plus-new hash candidates",
        "evidence_scope_policy": "dated journal/opening/bank rows are evaluated inside the declared comparison window; undated reference rows are evaluated only when their object type is present in the delta extract, object types are evaluated when rows or their source members are present in the immutable delta artifact",
    })
}

fn row_ordering_sequences(rows: &[SourceObjectRow]) -> BTreeMap<(String, String, String), Vec<String>> {
    let mut grouped = BTreeMap::<(String, String, String), Vec<(usize, String)>>::new();
    for row in rows.iter().filter(|row| row.usable()) {
        let source = &row.canonical_payload_json["source"];
        let member = source["member_name"].as_str().unwrap_or_default().to_string();
        let sheet = source["sheet_name"].as_str().unwrap_or_default().to_string();
        let row_number = source["row_number"].as_u64().unwrap_or(u64::MAX) as usize;
        grouped
            .entry((row.source_object_type.clone(), member, sheet))
            .or_default()
            .push((row_number, row.object_dedupe_sha256.clone()));
    }
    grouped
        .into_iter()
        .map(|(key, mut rows)| {
            rows.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
            (key, rows.into_iter().map(|(_, hash)| hash).collect())
        })
        .collect()
}

fn row_hash_counts(rows: &[SourceObjectRow]) -> BTreeMap<(String, String, String), usize> {
    let mut counts = BTreeMap::<(String, String, String), usize>::new();
    for row in rows.iter().filter(|row| row.usable()) {
        *counts
            .entry((
                row.source_object_type.clone(),
                row.object_dedupe_sha256.clone(),
                row_evidence_key(row),
            ))
            .or_default() += 1;
    }
    counts
}

async fn load_operational_write_evidence(workspace_id: Uuid, root_batch_id: Uuid) -> laravel::Result<Value> {
    let nonmigration_journal_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM journal_headers headers
         WHERE headers.workspace_id = {workspace_id}
           AND NOT EXISTS (
               SELECT 1 FROM migration_target_links links
               JOIN migration_object_identities identities
                 ON identities.workspace_id = links.workspace_id AND identities.id = links.object_identity_id
               WHERE links.workspace_id = headers.workspace_id
                 AND identities.root_batch_id = {root_batch_id}
                 AND links.target_type = 'journal_header'
                 AND links.assertion_state = 'linked'
                 AND links.journal_header_id = headers.id
           )"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    let unlinked_ingestion_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM ingestion_items items
         WHERE items.workspace_id = {workspace_id}
           AND NOT EXISTS (
               SELECT 1 FROM migration_target_links links
               JOIN migration_object_identities identities
                 ON identities.workspace_id = links.workspace_id AND identities.id = links.object_identity_id
               WHERE links.workspace_id = items.workspace_id
                 AND identities.root_batch_id = {root_batch_id}
                 AND links.target_type = 'ingestion_item'
                 AND links.assertion_state = 'linked'
                 AND links.ingestion_item_id = items.id
           )"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    let reconciliation_count: i64 =
        db::query!("SELECT COUNT(*)::bigint FROM reconciliations WHERE workspace_id = {workspace_id}")
            .scalar()
            .await?
            .unwrap_or(0);
    let statement_line_count: i64 =
        db::query!("SELECT COUNT(*)::bigint FROM statement_lines WHERE workspace_id = {workspace_id}")
            .scalar()
            .await?
            .unwrap_or(0);
    let total = nonmigration_journal_count + unlinked_ingestion_count + reconciliation_count + statement_line_count;
    Ok(json!({
        "nonmigration_journal_count": nonmigration_journal_count,
        "unlinked_ingestion_item_count": unlinked_ingestion_count,
        "reconciliation_count": reconciliation_count,
        "statement_line_count": statement_line_count,
        "total_count": total,
        "hard_read_only_enforcement": "any nonzero count is operational-write-drift incident evidence during this epoch",
    }))
}

#[derive(db::FromRow)]
struct PriorDeltaBatchRow {
    id: Uuid,
    operation_window_start: Option<Date>,
    operation_window_end: Option<Date>,
}

async fn load_prior_delta_batch(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    operation_scope_key: &str,
    period_start: Date,
) -> laravel::Result<Option<PriorDeltaBatchRow>> {
    db::query!(
        "SELECT id, operation_window_start, operation_window_end
         FROM migration_batches
         WHERE workspace_id = {workspace_id}
           AND root_batch_id = {root_batch_id}
           AND batch_kind = 'delta_refresh'
           AND operation_scope_type = 'parallel_comparison_period'
           AND operation_scope_key = {operation_scope_key}
           AND operation_window_end < {period_start}
           AND status NOT IN ('failed', 'quarantined', 'cancelled')
         ORDER BY operation_window_end DESC, created_at DESC, id DESC
         LIMIT 1"
    )
    .select_one_as()
    .await
}

async fn load_corrective_activity(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    period_start: Date,
    period_end: Date,
) -> laravel::Result<bool> {
    let exists: bool = db::query!(
        "SELECT EXISTS (
             SELECT 1
             FROM migration_target_links links
             JOIN migration_object_identities identities
               ON identities.workspace_id = links.workspace_id
              AND identities.id = links.object_identity_id
             JOIN migration_operations operations
               ON operations.workspace_id = links.workspace_id
              AND operations.id = links.operation_id
             JOIN migration_batches batches
               ON batches.workspace_id = operations.workspace_id
              AND batches.id = operations.batch_id
             LEFT JOIN journal_headers headers
               ON headers.workspace_id = links.workspace_id
              AND headers.id = links.journal_header_id
             LEFT JOIN ingestion_items items
               ON items.workspace_id = links.workspace_id
              AND items.id = links.ingestion_item_id
             WHERE links.workspace_id = {workspace_id}
               AND identities.root_batch_id = {root_batch_id}
               AND batches.root_batch_id = {root_batch_id}
               AND batches.batch_kind = 'corrective_remediation'
               AND operations.operation_type IN ('reverse_committed_journal', 'remediate_committed_staging')
               AND operations.status = 'succeeded'
               AND links.assertion_state = 'linked'
               AND (
                    (headers.entry_date IS NOT NULL AND headers.entry_date >= {period_start} AND headers.entry_date <= {period_end})
                    OR (items.transaction_date IS NOT NULL AND items.transaction_date >= {period_start} AND items.transaction_date <= {period_end})
               )
         )"
    )
    .scalar()
    .await?
    .unwrap_or(false);
    Ok(exists)
}

async fn load_exception_aging(workspace_id: Uuid, root_batch_id: Uuid) -> laravel::Result<Value> {
    #[derive(db::FromRow)]
    struct Row {
        count: i64,
        oldest_created_at: Option<laravel::time::Timestamp>,
    }
    let row: Option<Row> = db::query!(
        "SELECT COUNT(*)::bigint AS count, min(exceptions.created_at) AS oldest_created_at
         FROM migration_exceptions exceptions
         JOIN migration_batches batches ON batches.workspace_id = exceptions.workspace_id AND batches.id = exceptions.batch_id
         WHERE exceptions.workspace_id = {workspace_id}
           AND batches.root_batch_id = {root_batch_id}
           AND exceptions.status IN ('open', 'acknowledged')"
    )
    .select_one_as()
    .await?;
    let (count, oldest) = row.map(|row| (row.count, row.oldest_created_at)).unwrap_or((0, None));
    Ok(json!({
        "open_or_acknowledged_count": count,
        "oldest_created_at": oldest.map(|value| value.to_string()),
        "aging_basis": "exceptions remain owner-visible until resolved; this comparison does not silently absorb them",
    }))
}

async fn load_prior_comparison_summary(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    period_end: Date,
    operation_scope_key: &str,
    currency_code: &str,
    financial_account_id: Option<Uuid>,
    comparison_epoch: i64,
) -> laravel::Result<Value> {
    #[derive(db::FromRow)]
    struct Row {
        id: Uuid,
        comparison_period_end: Date,
        drift_classification: String,
        journal_count_delta: Option<i64>,
        bank_transaction_count_delta: Option<i64>,
    }
    let row: Option<Row> = db::query!(
        "SELECT comparisons.id, comparisons.comparison_period_end, comparisons.drift_classification,
                comparisons.journal_count_delta, comparisons.bank_transaction_count_delta
         FROM migration_parallel_run_comparisons comparisons
         JOIN migration_source_artifacts quickbooks_artifacts
           ON quickbooks_artifacts.workspace_id = comparisons.workspace_id
          AND quickbooks_artifacts.id = comparisons.quickbooks_snapshot_artifact_id
         JOIN migration_batches delta_batches
           ON delta_batches.workspace_id = comparisons.workspace_id
          AND delta_batches.id = quickbooks_artifacts.batch_id
         WHERE comparisons.workspace_id = {workspace_id}
           AND comparisons.root_batch_id = {root_batch_id}
           AND comparisons.comparison_period_end < {period_end}
           AND comparisons.currency_code = {currency_code}
           AND comparisons.financial_account_id IS NOT DISTINCT FROM {financial_account_id}
           AND comparisons.comparison_epoch = {comparison_epoch}
           AND delta_batches.operation_scope_key = {operation_scope_key}
         ORDER BY comparisons.comparison_period_end DESC, comparisons.created_at DESC, comparisons.id DESC LIMIT 1"
    )
    .select_one_as()
    .await?;
    Ok(match row {
        Some(row) => json!({
            "prior_comparison_id": row.id,
            "prior_period_end": row.comparison_period_end.to_string(),
            "prior_drift_classification": row.drift_classification,
            "prior_journal_count_delta": row.journal_count_delta,
            "prior_bank_transaction_count_delta": row.bank_transaction_count_delta,
        }),
        None => {
            json!({"prior_comparison_id": null, "basis": "first recorded comparison period in this root chain, scope, and authority epoch"})
        }
    })
}

async fn insert_books_snapshot_artifact(
    workspace_id: Uuid,
    batch_id: Uuid,
    snapshot: &Value,
    actor_user_id: i64,
) -> laravel::Result<Uuid> {
    let bytes = serde_json::to_vec(snapshot)
        .map_err(|error| laravel::Error::msg(format!("books snapshot serialization failed: {error}")))?;
    if bytes.len() > MAX_QBO_UPLOAD_BYTES {
        return Err(unprocessable(
            "canonical Books comparison snapshot exceeds the bounded artifact payload cap",
        ));
    }
    let sha256 = hex::encode(Sha256::digest(&bytes));
    insert_uploaded_artifact(
        workspace_id,
        batch_id,
        "json",
        "books-shadow-snapshot.json",
        Some("application/json"),
        &bytes,
        &sha256,
        json!({"generator_version": BOOKS_SNAPSHOT_GENERATOR_VERSION, "snapshot_role": "books_shadow_comparison_input"}),
        actor_user_id,
        BOOKS_SNAPSHOT_GENERATOR_VERSION,
    )
    .await
}

async fn insert_parallel_exception(
    workspace_id: Uuid,
    batch_id: Uuid,
    exception: &ParallelExceptionSpec,
    actor_user_id: i64,
    correlation_id: Uuid,
) -> laravel::Result<Uuid> {
    let exception_id = str::uuid();
    db::query!(
        "INSERT INTO migration_exceptions (
             id, workspace_id, batch_id, severity, reason_code, status, owner_explanation,
             actor_type, actor_user_id, correlation_id
         ) VALUES (
             {exception_id}, {workspace_id}, {batch_id}, {exception.severity}, {exception.reason_code}, 'open',
             {exception.owner_explanation}, 'user', {actor_user_id}, {correlation_id}
         )"
    )
    .insert()
    .await?;
    Ok(exception_id)
}

#[allow(clippy::too_many_arguments)]
async fn load_comparison_result(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    delta_batch_id: Uuid,
    period_start: Date,
    period_end: Date,
    currency_code: &str,
    financial_account_id: Option<Uuid>,
    epoch: i64,
    quickbooks_artifact_id: Uuid,
    operation_id: Uuid,
    replay: bool,
) -> laravel::Result<ParallelComparisonResult> {
    let comparison_id: Option<Uuid> = db::query!(
        "SELECT id FROM migration_parallel_run_comparisons
         WHERE workspace_id = {workspace_id}
           AND root_batch_id = {root_batch_id}
           AND comparison_period_start = {period_start}
           AND comparison_period_end = {period_end}
           AND currency_code = {currency_code}
           AND financial_account_id IS NOT DISTINCT FROM {financial_account_id}
           AND comparison_epoch = {epoch}
           AND quickbooks_snapshot_artifact_id = {quickbooks_artifact_id}
         ORDER BY created_at DESC, id DESC LIMIT 1"
    )
    .scalar()
    .await?;
    let Some(comparison_id) = comparison_id else {
        return Err(laravel::Error::msg(
            "succeeded parallel comparison operation is missing its immutable report",
        ));
    };
    load_comparison_result_by_id(workspace_id, comparison_id, operation_id, delta_batch_id, replay).await
}

async fn load_comparison_result_by_id(
    workspace_id: Uuid,
    comparison_id: Uuid,
    operation_id: Uuid,
    delta_batch_id: Uuid,
    replay: bool,
) -> laravel::Result<ParallelComparisonResult> {
    #[derive(db::FromRow)]
    struct Row {
        root_batch_id: Uuid,
        comparison_period_start: Date,
        comparison_period_end: Date,
        currency_code: String,
        financial_account_id: Option<Uuid>,
        comparison_epoch: i64,
        parallel_run_write_policy: String,
        drift_classification: String,
        balance_delta: Option<Decimal>,
        journal_count_delta: Option<i64>,
        bank_transaction_count_delta: Option<i64>,
        tax_amount_delta: Option<Decimal>,
        reconciliation_match_count_delta: Option<i64>,
        canonical_deltas_json: Value,
        canonical_comparison_sha256: String,
    }
    let row: Row = db::query!(
        "SELECT root_batch_id, comparison_period_start, comparison_period_end, currency_code, financial_account_id,
                comparison_epoch, parallel_run_write_policy, drift_classification, balance_delta, journal_count_delta,
                bank_transaction_count_delta, tax_amount_delta, reconciliation_match_count_delta,
                canonical_deltas_json, canonical_comparison_sha256
         FROM migration_parallel_run_comparisons WHERE workspace_id = {workspace_id} AND id = {comparison_id}"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::abort_with(StatusCode::NOT_FOUND, "parallel comparison not found"))?;
    let operation_scope_key: String = db::query!(
        "SELECT operation_scope_key FROM migration_batches WHERE workspace_id = {workspace_id} AND id = {delta_batch_id}"
    )
    .scalar()
    .await?
    .ok_or_else(|| laravel::Error::msg("parallel comparison delta batch scope missing"))?;
    Ok(ParallelComparisonResult {
        comparison_id,
        operation_id,
        root_batch_id: row.root_batch_id,
        delta_batch_id,
        operation_scope_key,
        comparison_period_start: row.comparison_period_start.to_string(),
        comparison_period_end: row.comparison_period_end.to_string(),
        currency_code: row.currency_code,
        financial_account_id: row.financial_account_id,
        comparison_epoch: row.comparison_epoch,
        parallel_run_write_policy: row.parallel_run_write_policy,
        authoritative_system: "quickbooks_online".to_string(),
        books_system_role: "shadow".to_string(),
        drift_classification: row.drift_classification,
        balance_delta: row.balance_delta,
        journal_count_delta: row.journal_count_delta,
        bank_transaction_count_delta: row.bank_transaction_count_delta,
        tax_amount_delta: row.tax_amount_delta,
        reconciliation_match_count_delta: row.reconciliation_match_count_delta,
        canonical_deltas_json: row.canonical_deltas_json,
        canonical_comparison_sha256: row.canonical_comparison_sha256,
        idempotent_replay: replay,
    })
}

async fn transition_batch(
    workspace_id: Uuid,
    batch_id: Uuid,
    previous_status: &str,
    next_status: &str,
    actor_user_id: i64,
) -> laravel::Result<()> {
    let event_id = str::uuid();
    let correlation_id = str::uuid();
    db::query!(
        "INSERT INTO migration_batch_events (
             id, workspace_id, batch_id, event_type, previous_status, next_status,
             batch_version, actor_type, actor_user_id, correlation_id
         ) VALUES (
             {event_id}, {workspace_id}, {batch_id}, 'status_transition', {previous_status}, {next_status},
             (SELECT version + 1 FROM migration_batches WHERE workspace_id = {workspace_id} AND id = {batch_id}),
             'user', {actor_user_id}, {correlation_id}
         )"
    )
    .insert()
    .await?;
    let transitioned: Option<Uuid> = db::query!(
        "UPDATE migration_batches
         SET status = {next_status}, version = version + 1, updated_at = now()
         WHERE workspace_id = {workspace_id} AND id = {batch_id} AND status = {previous_status}
         RETURNING id"
    )
    .scalar()
    .await?;
    if transitioned.is_none() {
        return Err(laravel::Error::msg(format!(
            "migration batch {batch_id} was not in expected status {previous_status}"
        )));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn transition_operation(
    workspace_id: Uuid,
    batch_id: Uuid,
    operation_id: Uuid,
    previous_status: &str,
    next_status: &str,
    previous_attempt_count: i32,
    next_attempt_count: i32,
    result_sha256: Option<&str>,
    failure_reason: Option<&str>,
    actor_user_id: i64,
) -> laravel::Result<()> {
    let event_id = str::uuid();
    let correlation_id = str::uuid();
    db::query!(
        "INSERT INTO migration_operation_events (
             id, workspace_id, batch_id, operation_id, event_type, previous_status, next_status,
             previous_attempt_count, next_attempt_count, result_sha256, failure_reason,
             operation_version, actor_type, actor_user_id, correlation_id
         ) VALUES (
             {event_id}, {workspace_id}, {batch_id}, {operation_id}, 'status_transition', {previous_status}, {next_status},
             {previous_attempt_count}, {next_attempt_count}, {result_sha256}, {failure_reason},
             (SELECT version + 1 FROM migration_operations WHERE workspace_id = {workspace_id} AND id = {operation_id}),
             'user', {actor_user_id}, {correlation_id}
         )"
    )
    .insert()
    .await?;
    let transitioned: Option<Uuid> = db::query!(
        "UPDATE migration_operations
         SET status = {next_status}, attempt_count = {next_attempt_count},
             result_sha256 = COALESCE({result_sha256}, result_sha256),
             failure_reason = {failure_reason}, version = version + 1, updated_at = now()
         WHERE workspace_id = {workspace_id} AND id = {operation_id} AND status = {previous_status}
         RETURNING id"
    )
    .scalar()
    .await?;
    if transitioned.is_none() {
        return Err(laravel::Error::msg(format!(
            "migration operation {operation_id} was not in expected status {previous_status}"
        )));
    }
    Ok(())
}

fn conflict(message: impl Into<String>) -> laravel::Error {
    laravel::abort_with(StatusCode::CONFLICT, message.into())
}

fn unprocessable(message: impl Into<String>) -> laravel::Error {
    laravel::abort_with(StatusCode::UNPROCESSABLE_ENTITY, message.into())
}
