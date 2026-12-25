use std::collections::BTreeSet;

use laravel::db;
use laravel::http::StatusCode;
use laravel::str::{self, Uuid};
use laravel::time::civil::Date;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::migration::bank_staging::in_opening_balance;
use crate::migration::dependency_input_sha256;
use crate::migration::file_import::{
    MAX_QBO_UPLOAD_BYTES, QBO_FILE_NORMALIZER_VERSION, QBO_FILE_PARSER_VERSION, parse_qbo_export,
};
use crate::migration::journal_history::journal_date;
use crate::migration::verification::VerificationRunResult;

const FINAL_CUTOVER_VERIFIER_VERSION: &str = "migration-cutover-verification-v2";
const FINAL_CUTOVER_RULE_VERSION: &str = "quickbooks-final-cutover-v1";
const FINAL_CUTOVER_SCHEMA_VERSION: &str = "migration-cutover-schema-v1";
const VERIFY_OPERATION_KEY: &str = "verify-final-cutover";
const ARCHIVE_OPERATION_KEY: &str = "archive-final-export";
const CUTOVER_OPERATION_KEY: &str = "cutover-authority-flip";
const OBJECT_CHAIN_HEADS_VERSION: &str = "books.migration.object-chain-heads.v1";
const OBJECT_CHAIN_HEADS_ROWS_PER_PART: usize = 20_000;

#[derive(Debug, Clone)]
pub struct StartCutoverInput {
    pub workspace_id: Uuid,
    pub root_batch_id: Uuid,
    pub actor_user_id: i64,
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct StartCutoverResult {
    pub cutover_batch_id: Uuid,
    pub root_batch_id: Uuid,
    pub authority_transition_event_id: Uuid,
    pub batch_status: String,
    pub authoritative_system: String,
    pub migration_interaction_mode: String,
    pub parallel_run_write_policy: String,
    pub comparison_epoch: i64,
    pub idempotent_replay: bool,
}

#[derive(Debug, Clone)]
pub struct FinalArchiveImportInput {
    pub workspace_id: Uuid,
    pub root_batch_id: Uuid,
    pub actor_user_id: i64,
    pub filename: String,
    pub content_type: Option<String>,
    pub bytes: Vec<u8>,
    pub idempotency_key: String,
    pub supersedes_final_archive_batch_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct FinalArchiveImportResult {
    pub batch_id: Uuid,
    pub root_batch_id: Uuid,
    pub artifact_id: Uuid,
    pub operation_id: Uuid,
    pub status: String,
    pub idempotent_replay: bool,
    pub artifact_kind: String,
    pub member_count: i64,
    pub object_count: i64,
    pub quarantined_count: i64,
    pub payload_sha256: String,
    pub canonical_snapshot_sha256: String,
    pub parser_version: String,
    pub normalization_version: String,
    pub supersession_id: Option<Uuid>,
    pub superseded_final_archive_batch_id: Option<Uuid>,
    pub supersession_event_id: Option<Uuid>,
}

#[derive(Debug, Clone)]
pub struct CutoverAttestationInput {
    pub workspace_id: Uuid,
    pub batch_id: Uuid,
    pub actor_user_id: i64,
    pub attestation_type: String,
    pub statement: String,
    pub evidence_json: Value,
    pub idempotency_key: String,
    pub bound_artifact_id: Option<Uuid>,
    pub bound_verification_report_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct CutoverAttestationResult {
    pub attestation_id: Uuid,
    pub batch_id: Uuid,
    pub attestation_type: String,
    pub exact_evidence_sha256: String,
    pub signer_capability: String,
    pub idempotent_replay: bool,
}

#[derive(Debug, Clone)]
pub struct ExceptionResolutionInput {
    pub workspace_id: Uuid,
    pub migration_exception_id: Uuid,
    pub actor_user_id: i64,
    pub action: String,
    pub exact_exception_version: i64,
    pub reason: String,
    pub evidence_json: Value,
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct ExceptionResolutionResult {
    pub resolution_id: Uuid,
    pub migration_exception_id: Uuid,
    pub batch_id: Uuid,
    pub previous_status: String,
    pub next_status: String,
    pub exact_exception_version: i64,
    pub idempotent_replay: bool,
}

#[derive(Debug, Clone)]
pub struct CommitCutoverInput {
    pub workspace_id: Uuid,
    pub cutover_batch_id: Uuid,
    pub actor_user_id: i64,
    pub nonce: String,
    pub final_verification_report_id: Uuid,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct CommitCutoverResult {
    pub cutover_batch_id: Uuid,
    pub operation_id: Uuid,
    pub authority_transition_event_id: Uuid,
    pub archive_completed_event_id: Uuid,
    pub final_archive_batch_id: Uuid,
    pub final_verification_report_id: Uuid,
    pub batch_status: String,
    pub authoritative_system: String,
    pub migration_interaction_mode: String,
    pub parallel_run_write_policy: Option<String>,
    pub comparison_epoch: i64,
    pub idempotent_replay: bool,
}

pub struct MigrationCutoverService;

impl MigrationCutoverService {
    /// Must run inside `with_workspace_context`; batch creation and freeze authority evidence are atomic.
    pub async fn start_cutover(input: StartCutoverInput) -> laravel::Result<StartCutoverResult> {
        validate_idempotency_key(&input.idempotency_key)?;
        validate_owner_or_accountant(input.workspace_id, input.actor_user_id, "start final cutover").await?;
        let lock_key = format!("migration-cutover-start:{}:{}", input.workspace_id, input.root_batch_id);
        db::query!("SELECT pg_advisory_xact_lock(hashtextextended({lock_key}, 0))")
            .statement()
            .await?;

        let batch_config = json!({
            "cutover_lane": "PR31",
            "idempotency_key": input.idempotency_key,
            "root_batch_id": input.root_batch_id,
            "terminal_write_back": "none",
        });
        let batch_config_sha256 = dependency_input_sha256(&batch_config);
        if let Some(existing) = find_batch_by_idempotency(input.workspace_id, &input.idempotency_key).await? {
            if existing.batch_config_sha256 != batch_config_sha256 {
                return Err(conflict(
                    "migration_cutover_idempotency_conflict: idempotency key was already used with different immutable cutover input",
                ));
            }
            let event = find_cutover_freeze_event(input.workspace_id, existing.id)
                .await?
                .ok_or_else(|| {
                    conflict("cutover idempotent replay is missing its immutable authority-transition evidence")
                })?;
            return Ok(StartCutoverResult {
                cutover_batch_id: existing.id,
                root_batch_id: input.root_batch_id,
                authority_transition_event_id: event.id,
                batch_status: "validating".to_string(),
                authoritative_system: event.next_authoritative_system,
                migration_interaction_mode: event.next_interaction_mode,
                parallel_run_write_policy: event.next_write_policy.unwrap_or_default(),
                comparison_epoch: event.comparison_epoch,
                idempotent_replay: true,
            });
        }

        let state = load_state_for_update(input.workspace_id).await?;
        if state.current_authoritative_system != "quickbooks_online"
            || state.migration_interaction_mode != "quickbooks_authoritative_shadow"
            || state.parallel_run_write_policy.as_deref() != Some("hard_read_only")
            || state.active_cutover_candidate_batch_id != Some(input.root_batch_id)
            || state.cutover_batch_id.is_some()
        {
            return Err(conflict(
                "cutover freeze requires exactly one active hard-read-only shadow candidate and no existing cutover batch",
            ));
        }
        let root = load_cutover_batch(input.workspace_id, input.root_batch_id).await?;
        if root.batch_kind != "initial_migration" || root.root_batch_id != root.id || root.status != "parallel_running"
        {
            return Err(conflict(
                "cutover freeze requires the active root initial migration to remain parallel_running",
            ));
        }
        let q4_preflight =
            evaluate_q4_preflight_shape(input.workspace_id, input.root_batch_id, state.comparison_epoch).await?;
        if !q4_preflight.passed {
            return Err(conflict(
                "cutover freeze requires complete Q4 comparison coverage and closable latest evidence before freezing because missing or unresolved proof cannot be created during cutover_frozen",
            ));
        }
        validate_prefreeze_critical_exceptions_recoverable(input.workspace_id, input.root_batch_id).await?;
        let later_rows = count_later_rows_not_in_books(input.workspace_id, input.root_batch_id).await?;
        if later_rows > 0 {
            return Err(conflict(later_rows_explanation(later_rows)));
        }

        let cutover_batch_id = str::uuid();
        let correlation_id = str::uuid();
        let actor_user_id = input.actor_user_id;
        let scope_key = "cutover";
        db::query!(
            "INSERT INTO migration_batches (
                 id, workspace_id, batch_kind, parent_batch_id, root_batch_id, source_system,
                 source_product_region, import_lane, migration_mode, cutoff_date,
                 operation_scope_type, operation_scope_key, functional_currency, timezone, status,
                 source_snapshot_sha256, batch_config_json, batch_config_sha256, idempotency_key,
                 correlation_id, actor_type, actor_user_id
             ) VALUES (
                 {cutover_batch_id}, {input.workspace_id}, 'cutover', {input.root_batch_id}, {input.root_batch_id}, 'quickbooks_online',
                 {root.source_product_region}, 'file_export', {root.migration_mode}, {root.cutoff_date},
                 'cutover', {scope_key}, {root.functional_currency}, {root.timezone}, 'validating',
                 NULL, {batch_config}, {batch_config_sha256}, {input.idempotency_key},
                 {correlation_id}, 'user', {actor_user_id}
             )"
        )
        .insert()
        .await?;

        let event_id = str::uuid();
        let event_correlation_id = str::uuid();
        let metadata = json!({
            "cutover_batch_id": cutover_batch_id,
            "decision": "Q8 archive-and-restore runbook; no QuickBooks write-back or automated reverse sync",
            "freeze": "terminal archive/cutover freeze begins with hard_read_only still enforced",
        });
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
             ) VALUES (
                 {event_id}, {input.workspace_id}, {state.id}, 'authority_transition',
                 {state.current_authoritative_system}, 'quickbooks_online',
                 {state.migration_interaction_mode}, 'cutover_frozen',
                 {state.parallel_run_write_policy}, 'hard_read_only', {state.comparison_epoch},
                 {state.active_cutover_candidate_batch_id}, {input.root_batch_id},
                 {state.final_archive_batch_id}, {state.final_archive_batch_id},
                 {state.cutover_batch_id}, {cutover_batch_id},
                 {state.last_verification_report_id}, {state.last_verification_report_id},
                 'start final cutover freeze', {metadata}, 'user', {input.actor_user_id}, {event_correlation_id}
             )"
        )
        .insert()
        .await?;
        db::query!(
            "UPDATE workspace_migration_states
             SET migration_interaction_mode = 'cutover_frozen',
                 parallel_run_write_policy = 'hard_read_only',
                 cutover_batch_id = {cutover_batch_id},
                 version = version + 1,
                 actor_type = 'user', actor_user_id = {input.actor_user_id},
                 correlation_id = {event_correlation_id}, updated_at = now()
             WHERE workspace_id = {input.workspace_id} AND id = {state.id}"
        )
        .statement()
        .await?;

        Ok(StartCutoverResult {
            cutover_batch_id,
            root_batch_id: input.root_batch_id,
            authority_transition_event_id: event_id,
            batch_status: "validating".to_string(),
            authoritative_system: "quickbooks_online".to_string(),
            migration_interaction_mode: "cutover_frozen".to_string(),
            parallel_run_write_policy: "hard_read_only".to_string(),
            comparison_epoch: state.comparison_epoch,
            idempotent_replay: false,
        })
    }

    /// Must run inside `with_workspace_context`; terminal archive evidence is one immutable import transaction.
    pub async fn import_final_archive(input: FinalArchiveImportInput) -> laravel::Result<FinalArchiveImportResult> {
        validate_archive_input(&input)?;
        let supersession_actor_capability = if input.supersedes_final_archive_batch_id.is_some() {
            Some(
                validate_owner_or_accountant(
                    input.workspace_id,
                    input.actor_user_id,
                    "supersede failed terminal QuickBooks archive evidence",
                )
                .await?,
            )
        } else {
            validate_batch_actor(
                input.workspace_id,
                input.actor_user_id,
                "import the terminal QuickBooks archive",
            )
            .await?;
            None
        };
        let payload_sha256 = hex::encode(Sha256::digest(&input.bytes));
        let idempotency_lock_key = format!(
            "migration-final-archive-idempotency:{}:{}",
            input.workspace_id, input.idempotency_key
        );
        let root_lock_key = format!(
            "migration-final-archive-root:{}:{}",
            input.workspace_id, input.root_batch_id
        );
        db::query!("SELECT pg_advisory_xact_lock(hashtextextended({idempotency_lock_key}, 0))")
            .statement()
            .await?;
        db::query!("SELECT pg_advisory_xact_lock(hashtextextended({root_lock_key}, 0))")
            .statement()
            .await?;
        let mut batch_config = json!({
            "archive_scope": "terminal_quickbooks_export",
            "content_type": input.content_type,
            "external_totality": "not_claimed_hash_only_file_export",
            "filename": input.filename,
            "payload_sha256": payload_sha256,
            "root_batch_id": input.root_batch_id,
        });
        if let Some(superseded_batch_id) = input.supersedes_final_archive_batch_id {
            batch_config["superseded_final_archive_batch_id"] = json!(superseded_batch_id);
            batch_config["terminal_archive_recovery"] = json!("supersession");
        }
        let batch_config_sha256 = dependency_input_sha256(&batch_config);
        if let Some(existing) = find_batch_by_idempotency(input.workspace_id, &input.idempotency_key).await? {
            if existing.batch_config_sha256 != batch_config_sha256 {
                return Err(conflict(
                    "migration_final_archive_idempotency_conflict: idempotency key was already used with different immutable archive input",
                ));
            }
            return load_archive_import_result(input.workspace_id, existing.id, true).await;
        }

        let state = load_state_for_update(input.workspace_id).await?;
        if state.current_authoritative_system != "quickbooks_online"
            || state.migration_interaction_mode != "cutover_frozen"
            || state.parallel_run_write_policy.as_deref() != Some("hard_read_only")
            || state.active_cutover_candidate_batch_id != Some(input.root_batch_id)
        {
            return Err(conflict(
                "terminal archive import requires the workspace to be in the exact pre-commit cutover freeze state for its active candidate",
            ));
        }
        let superseded_evidence = if let Some(superseded_batch_id) = input.supersedes_final_archive_batch_id {
            if state.final_archive_batch_id != Some(superseded_batch_id) {
                return Err(conflict(
                    "terminal archive supersession requires the exact current failed pre-commit archive batch",
                ));
            }
            Some(load_superseded_archive_evidence(input.workspace_id, input.root_batch_id, superseded_batch_id).await?)
        } else {
            if state.final_archive_batch_id.is_some() {
                return Err(conflict(
                    "terminal archive import requires no prior terminal archive unless using exact supersession recovery",
                ));
            }
            None
        };
        let root = load_cutover_batch(input.workspace_id, input.root_batch_id).await?;
        if root.batch_kind != "initial_migration" || root.status != "parallel_running" {
            return Err(conflict(
                "terminal archive import requires the root migration to remain parallel_running",
            ));
        }
        let parsed = parse_qbo_export(&input.filename, input.content_type.as_deref(), &input.bytes)
            .map_err(|message| laravel::abort_with(StatusCode::UNPROCESSABLE_ENTITY, message))?;

        let batch_id = str::uuid();
        let batch_correlation_id = str::uuid();
        let canonical_snapshot_sha256 = parsed.canonical_snapshot_sha256.clone();
        let actor_user_id = input.actor_user_id;
        db::query!(
            "INSERT INTO migration_batches (
                 id, workspace_id, batch_kind, parent_batch_id, root_batch_id, source_system,
                 source_product_region, import_lane, migration_mode, cutoff_date,
                 operation_scope_type, operation_scope_key, functional_currency, timezone, status,
                 source_snapshot_sha256, batch_config_json, batch_config_sha256, idempotency_key,
                 correlation_id, actor_type, actor_user_id
             ) VALUES (
                 {batch_id}, {input.workspace_id}, 'final_archive', {input.root_batch_id}, {input.root_batch_id}, 'quickbooks_online',
                 {root.source_product_region}, 'file_export', {root.migration_mode}, {root.cutoff_date},
                 'archive_retention', 'terminal-archive', {root.functional_currency}, {root.timezone}, 'received',
                 {canonical_snapshot_sha256}, {batch_config}, {batch_config_sha256}, {input.idempotency_key},
                 {batch_correlation_id}, 'user', {actor_user_id}
             )"
        )
        .insert()
        .await?;

        let artifact_id = insert_archive_artifact(
            input.workspace_id,
            batch_id,
            &parsed.artifact_kind,
            &input.filename,
            input.content_type.as_deref(),
            &input.bytes,
            &payload_sha256,
            json!({
                "canonical_snapshot_sha256": canonical_snapshot_sha256,
                "external_totality": "not_claimed_hash_only_file_export",
                "member_count": parsed.member_count,
                "members": parsed.members,
                "normalizer_version": QBO_FILE_NORMALIZER_VERSION,
                "object_count": parsed.object_count,
                "quarantined_count": parsed.quarantined_count,
                "terminal_archive": true,
            }),
            actor_user_id,
        )
        .await?;

        transition_batch(
            input.workspace_id,
            batch_id,
            "received",
            "normalizing",
            actor_user_id,
            None,
        )
        .await?;
        let operation_id = str::uuid();
        let operation_correlation_id = str::uuid();
        let request_sha256 = dependency_input_sha256(&json!({
            "artifact_id": artifact_id,
            "batch_id": batch_id,
            "operation_type": "archive_final_export",
            "payload_sha256": payload_sha256,
        }));
        db::query!(
            "INSERT INTO migration_operations (
                 id, workspace_id, batch_id, operation_key, operation_type, ordering_index,
                 request_sha256, correlation_id, actor_type, actor_user_id
             ) VALUES (
                 {operation_id}, {input.workspace_id}, {batch_id}, {ARCHIVE_OPERATION_KEY}, 'archive_final_export', 0,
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

        for (index, member) in parsed.members.iter().enumerate() {
            let member_id = str::uuid();
            let ordinal = (index + 1) as i32;
            let row_count = member.row_count as i64;
            let byte_size = member.byte_size as i64;
            let schema_status = member.schema_validation.status.as_str();
            let inferred_object_type = member.schema_validation.inferred_object_type.as_str();
            let object_type_basis = member.schema_validation.object_type_basis.as_str();
            let canonical_headers_sha256 = member.schema_validation.canonical_headers_sha256.clone();
            let evidence = json!({
                "schema_validation": member.schema_validation,
                "parser_version": QBO_FILE_PARSER_VERSION,
                "normalizer_version": QBO_FILE_NORMALIZER_VERSION,
            });
            db::query!(
                "INSERT INTO migration_final_archive_members (
                     id, workspace_id, final_archive_batch_id, artifact_id, member_ordinal,
                     member_name, sheet_name, byte_size, content_sha256, row_count,
                     canonical_headers_sha256, schema_status, inferred_object_type, object_type_basis,
                     evidence_json
                 ) VALUES (
                     {member_id}, {input.workspace_id}, {batch_id}, {artifact_id}, {ordinal},
                     {member.member_name}, {member.sheet_name}, {byte_size}, {member.content_sha256}, {row_count},
                     {canonical_headers_sha256}, {schema_status}, {inferred_object_type}, {object_type_basis},
                     {evidence}
                 )"
            )
            .insert()
            .await?;
        }

        let result_json = json!({
            "artifact_id": artifact_id,
            "batch_id": batch_id,
            "canonical_snapshot_sha256": canonical_snapshot_sha256,
            "member_count": parsed.member_count,
            "object_count": parsed.object_count,
            "quarantined_count": parsed.quarantined_count,
            "archive_only_evidence": true,
            "ordinary_migration_objects_written": 0,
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
            "verifying",
            actor_user_id,
            None,
        )
        .await?;
        let archive_reference_event_id = str::uuid();
        let archive_reference_correlation_id = str::uuid();
        let supersession_id = superseded_evidence.as_ref().map(|_| str::uuid());
        let event_type = if supersession_id.is_some() {
            "terminal_archive_superseded"
        } else {
            "authority_transition"
        };
        let event_reason = if supersession_id.is_some() {
            "failed terminal final archive evidence superseded by exact replacement"
        } else {
            "terminal final archive evidence imported"
        };
        let mut archive_reference_metadata = json!({
            "external_totality": "not_claimed_hash_only_file_export",
            "final_archive_batch_id": batch_id,
            "terminal_archive": true,
        });
        if let (Some(supersession_id), Some(evidence)) = (supersession_id, superseded_evidence.as_ref()) {
            let actor_capability = supersession_actor_capability
                .as_deref()
                .expect("supersession actor capability");
            archive_reference_metadata["supersession_id"] = json!(supersession_id);
            archive_reference_metadata["actor_capability"] = json!(actor_capability);
            archive_reference_metadata["superseded_final_archive_batch_id"] = json!(evidence.batch_id);
            archive_reference_metadata["superseded_artifact_id"] = json!(evidence.artifact_id);
            archive_reference_metadata["superseded_payload_sha256"] = json!(evidence.payload_sha256);
            archive_reference_metadata["superseded_canonical_snapshot_sha256"] =
                json!(evidence.canonical_snapshot_sha256);
            archive_reference_metadata["failure_verification_report_id"] = json!(evidence.verification_report_id);
            archive_reference_metadata["failure_verification_report_sha256"] =
                json!(evidence.verification_report_sha256);
            archive_reference_metadata["replacement_final_archive_batch_id"] = json!(batch_id);
            archive_reference_metadata["replacement_artifact_id"] = json!(artifact_id);
            archive_reference_metadata["replacement_payload_sha256"] = json!(payload_sha256);
            archive_reference_metadata["replacement_canonical_snapshot_sha256"] = json!(canonical_snapshot_sha256);
        }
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
             ) VALUES (
                 {archive_reference_event_id}, {input.workspace_id}, {state.id}, {event_type},
                 {state.current_authoritative_system}, {state.current_authoritative_system},
                 {state.migration_interaction_mode}, {state.migration_interaction_mode},
                 {state.parallel_run_write_policy}, {state.parallel_run_write_policy}, {state.comparison_epoch},
                 {state.active_cutover_candidate_batch_id}, {state.active_cutover_candidate_batch_id},
                 {state.final_archive_batch_id}, {batch_id},
                 {state.cutover_batch_id}, {state.cutover_batch_id},
                 {state.last_verification_report_id}, {state.last_verification_report_id},
                 {event_reason}, {archive_reference_metadata},
                 'user', {actor_user_id}, {archive_reference_correlation_id}
             )"
        )
        .insert()
        .await?;
        if let (Some(supersession_id), Some(evidence)) = (supersession_id, superseded_evidence.as_ref()) {
            let actor_capability = supersession_actor_capability
                .as_deref()
                .expect("supersession actor capability");
            let request_sha256 = dependency_input_sha256(&json!({
                "batch_config_sha256": batch_config_sha256,
                "operation_type": "supersede_final_archive",
                "replacement_final_archive_batch_id": batch_id,
                "superseded_final_archive_batch_id": evidence.batch_id,
            }));
            db::query!(
                "INSERT INTO migration_final_archive_supersessions (
                     id, workspace_id, root_batch_id,
                     superseded_final_archive_batch_id, replacement_final_archive_batch_id,
                     superseded_artifact_id, replacement_artifact_id,
                     superseded_payload_sha256, replacement_payload_sha256,
                     superseded_canonical_snapshot_sha256, replacement_canonical_snapshot_sha256,
                     failure_verification_report_id, failure_verification_report_sha256,
                     workspace_state_event_id, idempotency_key, request_sha256,
                     actor_type, actor_user_id, actor_capability, correlation_id
                 ) VALUES (
                     {supersession_id}, {input.workspace_id}, {input.root_batch_id},
                     {evidence.batch_id}, {batch_id},
                     {evidence.artifact_id}, {artifact_id},
                     {evidence.payload_sha256}, {payload_sha256},
                     {evidence.canonical_snapshot_sha256}, {canonical_snapshot_sha256},
                     {evidence.verification_report_id}, {evidence.verification_report_sha256},
                     {archive_reference_event_id}, {input.idempotency_key}, {request_sha256},
                     'user', {actor_user_id}, {actor_capability}, {archive_reference_correlation_id}
                 )"
            )
            .insert()
            .await?;
            close_superseded_terminal_archive_exceptions(TerminalArchiveSupersessionClosureInput {
                workspace_id: input.workspace_id,
                supersession_id,
                evidence,
                replacement_batch_id: batch_id,
                replacement_artifact_id: artifact_id,
                replacement_payload_sha256: &payload_sha256,
                replacement_canonical_snapshot_sha256: &canonical_snapshot_sha256,
                workspace_state_event_id: archive_reference_event_id,
                actor_user_id,
                actor_capability,
                correlation_id: archive_reference_correlation_id,
            })
            .await?;
        }
        db::query!(
            "UPDATE workspace_migration_states
             SET final_archive_batch_id = {batch_id}, version = version + 1,
                 actor_type = 'user', actor_user_id = {actor_user_id},
                 correlation_id = {archive_reference_correlation_id}, updated_at = now()
             WHERE workspace_id = {input.workspace_id} AND id = {state.id}"
        )
        .statement()
        .await?;
        load_archive_import_result(input.workspace_id, batch_id, false).await
    }

    /// Must run inside `with_workspace_context`; attestations are immutable signer evidence.
    pub async fn attest(input: CutoverAttestationInput) -> laravel::Result<CutoverAttestationResult> {
        validate_idempotency_key(&input.idempotency_key)?;
        if input.statement.trim().is_empty() || input.statement.len() > 4096 {
            return Err(unprocessable(
                "attestation statement must be non-empty and at most 4096 bytes",
            ));
        }
        if !input.evidence_json.is_object() {
            return Err(unprocessable("attestation evidence_json must be an object"));
        }
        let signer_capability =
            validate_owner_or_accountant(input.workspace_id, input.actor_user_id, "sign cutover evidence").await?;
        let batch = load_cutover_batch(input.workspace_id, input.batch_id).await?;
        let archive_scoped = matches!(
            input.attestation_type.as_str(),
            "terminal_inventory_owner" | "archive_restore_runbook"
        );
        let cutover_scoped = matches!(
            input.attestation_type.as_str(),
            "cutoff_no_quickbooks_writes" | "tax_bir_currency_signoff" | "bank_reconciliation_report_only_signoff"
        );
        if (!archive_scoped && !cutover_scoped)
            || (archive_scoped && batch.batch_kind != "final_archive")
            || (cutover_scoped && batch.batch_kind != "cutover")
        {
            return Err(unprocessable("unsupported or wrongly scoped cutover attestation type"));
        }
        if matches!(
            input.attestation_type.as_str(),
            "terminal_inventory_owner" | "cutoff_no_quickbooks_writes"
        ) && signer_capability != "owner"
        {
            return Err(laravel::abort_with(
                StatusCode::FORBIDDEN,
                "terminal inventory and cutoff attestations require the workspace owner",
            ));
        }
        if input.attestation_type == "archive_restore_runbook" {
            validate_runbook_evidence(&input.evidence_json)?;
        }
        let request_hash = dependency_input_sha256(&json!({
            "attestation_type": input.attestation_type,
            "batch_id": input.batch_id,
            "bound_artifact_id": input.bound_artifact_id,
            "bound_verification_report_id": input.bound_verification_report_id,
            "evidence_json": input.evidence_json,
            "statement": input.statement,
        }));
        let lock_key = format!(
            "migration-cutover-attestation:{}:{}",
            input.workspace_id, input.idempotency_key
        );
        db::query!("SELECT pg_advisory_xact_lock(hashtextextended({lock_key}, 0))")
            .statement()
            .await?;
        if let Some(existing) = load_attestation_by_key(input.workspace_id, &input.idempotency_key).await? {
            if existing.request_sha256 != request_hash {
                return Err(conflict(
                    "migration_cutover_attestation_idempotency_conflict: idempotency key was already used with different attestation input",
                ));
            }
            return Ok(CutoverAttestationResult {
                attestation_id: existing.id,
                batch_id: existing.batch_id,
                attestation_type: existing.attestation_type,
                exact_evidence_sha256: existing.exact_evidence_sha256,
                signer_capability: existing.signer_capability,
                idempotent_replay: true,
            });
        }

        if archive_scoped && input.bound_artifact_id.is_none() {
            return Err(unprocessable(
                "terminal inventory and restore-runbook attestations must bind the exact final-archive artifact",
            ));
        }
        if cutover_scoped && (input.bound_artifact_id.is_none() || input.bound_verification_report_id.is_none()) {
            return Err(unprocessable(
                "cutover signoffs must bind the exact current final-archive artifact and passed verification report",
            ));
        }
        if let Some(bound_artifact_id) = input.bound_artifact_id {
            validate_attestation_artifact_scope(input.workspace_id, &batch, bound_artifact_id, archive_scoped).await?;
        }
        if archive_scoped {
            let artifact_hash = load_artifact_payload_hash(input.workspace_id, input.bound_artifact_id)
                .await?
                .ok_or_else(|| unprocessable("bound final-archive artifact does not exist"))?;
            if input
                .evidence_json
                .get("archive_payload_sha256")
                .and_then(Value::as_str)
                != Some(artifact_hash.as_str())
            {
                return Err(unprocessable(
                    "archive-scoped attestation evidence must include the exact bound archive_payload_sha256",
                ));
            }
        }
        let signoff_archive_binding = if cutover_scoped {
            Some(
                validate_cutover_signoff_archive_binding(
                    input.workspace_id,
                    &batch,
                    input.bound_artifact_id.expect("checked cutover artifact binding"),
                    input
                        .bound_verification_report_id
                        .expect("checked cutover report binding"),
                    &input.evidence_json,
                )
                .await?,
            )
        } else {
            None
        };
        if input.attestation_type == "cutoff_no_quickbooks_writes"
            && input.evidence_json.get("cutoff_at").and_then(Value::as_str).is_none()
            && input.evidence_json.get("cutoff_date").and_then(Value::as_str).is_none()
        {
            return Err(unprocessable(
                "cutoff acknowledgment evidence must include cutoff_at or cutoff_date",
            ));
        }

        let evidence_archive_batch_id = signoff_archive_binding
            .as_ref()
            .map(|binding| binding.final_archive_batch_id)
            .unwrap_or(input.batch_id);
        let bound_member_content_sha256 =
            load_archive_member_hashes(input.workspace_id, evidence_archive_batch_id, input.bound_artifact_id).await?;
        let bound_artifact_payload_sha256 = if let Some(binding) = signoff_archive_binding.as_ref() {
            Some(binding.artifact_payload_sha256.clone())
        } else {
            load_artifact_payload_hash(input.workspace_id, input.bound_artifact_id).await?
        };
        let bound_verification_report_sha256 = if let Some(binding) = signoff_archive_binding.as_ref() {
            Some(binding.verification_report_sha256.clone())
        } else {
            load_report_hash(input.workspace_id, input.bound_verification_report_id).await?
        };
        let evidence_hash_input = json!({
            "attestation_type": input.attestation_type,
            "batch_id": input.batch_id,
            "batch_root_batch_id": batch.root_batch_id,
            "bound_artifact_id": input.bound_artifact_id,
            "bound_artifact_payload_sha256": bound_artifact_payload_sha256,
            "bound_member_content_sha256": bound_member_content_sha256,
            "bound_verification_report_id": input.bound_verification_report_id,
            "bound_verification_report_sha256": bound_verification_report_sha256,
            "evidence_json": input.evidence_json,
            "statement": input.statement,
        });
        let exact_evidence_sha256 = dependency_input_sha256(&evidence_hash_input);
        let attestation_id = str::uuid();
        let correlation_id = str::uuid();
        db::query!(
            "INSERT INTO migration_cutover_attestations (
                 id, workspace_id, batch_id, attestation_type, bound_artifact_id, bound_verification_report_id,
                 exact_evidence_sha256, statement, evidence_json, idempotency_key, request_sha256,
                 signer_user_id, signer_capability, correlation_id
             ) VALUES (
                 {attestation_id}, {input.workspace_id}, {input.batch_id}, {input.attestation_type}, {input.bound_artifact_id}, {input.bound_verification_report_id},
                 {exact_evidence_sha256}, {input.statement}, {input.evidence_json}, {input.idempotency_key}, {request_hash},
                 {input.actor_user_id}, {signer_capability}, {correlation_id}
             )"
        )
        .insert()
        .await?;
        Ok(CutoverAttestationResult {
            attestation_id,
            batch_id: input.batch_id,
            attestation_type: input.attestation_type,
            exact_evidence_sha256,
            signer_capability,
            idempotent_replay: false,
        })
    }

    /// Must run inside `with_workspace_context`; exact replay is keyed before mutable exception state is rechecked.
    pub async fn resolve_exception(input: ExceptionResolutionInput) -> laravel::Result<ExceptionResolutionResult> {
        validate_idempotency_key(&input.idempotency_key)?;
        if !matches!(input.action.as_str(), "acknowledged" | "resolved" | "accepted") {
            return Err(unprocessable(
                "exception resolution action must be acknowledged, resolved, or accepted",
            ));
        }
        if input.exact_exception_version < 1 {
            return Err(unprocessable("exact_exception_version must be at least 1"));
        }
        if input.reason.trim().is_empty() || input.reason.len() > 4096 {
            return Err(unprocessable(
                "exception resolution reason must be non-empty and at most 4096 bytes",
            ));
        }
        if !input.evidence_json.is_object() {
            return Err(unprocessable("exception resolution evidence_json must be an object"));
        }
        let signer_capability =
            validate_owner_or_accountant(input.workspace_id, input.actor_user_id, "resolve migration exceptions")
                .await?;
        let request_hash = dependency_input_sha256(&json!({
            "action": input.action,
            "evidence_json": input.evidence_json,
            "exact_exception_version": input.exact_exception_version,
            "migration_exception_id": input.migration_exception_id,
            "reason": input.reason,
        }));
        let lock_key = format!(
            "migration-exception-resolution:{}:{}",
            input.workspace_id, input.idempotency_key
        );
        db::query!("SELECT pg_advisory_xact_lock(hashtextextended({lock_key}, 0))")
            .statement()
            .await?;
        if let Some(existing) = load_exception_resolution_by_key(input.workspace_id, &input.idempotency_key).await? {
            if existing.request_sha256 != request_hash {
                return Err(conflict(
                    "migration_exception_resolution_idempotency_conflict: idempotency key was already used with different resolution input",
                ));
            }
            return Ok(ExceptionResolutionResult {
                resolution_id: existing.id,
                migration_exception_id: existing.migration_exception_id,
                batch_id: existing.batch_id,
                previous_status: existing.previous_status,
                next_status: existing.next_status,
                exact_exception_version: existing.exact_exception_version,
                idempotent_replay: true,
            });
        }

        let exception = load_exception_for_update(input.workspace_id, input.migration_exception_id).await?;
        if exception.version != input.exact_exception_version {
            return Err(conflict(format!(
                "migration exception version conflict: expected exact version {}, current version is {}",
                input.exact_exception_version, exception.version
            )));
        }
        let valid = match input.action.as_str() {
            "acknowledged" => exception.status == "open",
            "resolved" | "accepted" => matches!(exception.status.as_str(), "open" | "acknowledged"),
            _ => false,
        };
        if !valid {
            return Err(conflict(format!(
                "migration exception cannot transition from {} to {}",
                exception.status, input.action
            )));
        }
        let linked_evidence = load_exception_exact_evidence(input.workspace_id, input.migration_exception_id).await?;
        let has_exact_linked_evidence = linked_evidence
            .get("parallel_comparisons")
            .and_then(Value::as_array)
            .is_some_and(|comparisons| !comparisons.is_empty())
            || linked_evidence.get("verification_report").is_some_and(Value::is_object);
        if input.action == "accepted" && !has_exact_linked_evidence {
            return Err(unprocessable(
                "accepted exception evidence must bind an exact immutable comparison or verification report",
            ));
        }
        if input.action == "accepted" && !acceptance_eligible_reason_code(&exception.reason_code) {
            return Err(unprocessable(
                "exact-evidence acceptance is limited to genuine exact drift discrepancies; oracle, coverage, mapping, load, or other proof-failure exception classes require corrected immutable evidence or the verification lifecycle",
            ));
        }
        if input.action == "accepted" {
            let linked_evidence_valid: bool = db::query!(
                "SELECT migration_exception_linked_acceptance_evidence_is_valid(
                     {input.workspace_id}, {input.migration_exception_id}, {linked_evidence}::jsonb
                 )"
            )
            .scalar()
            .await?
            .unwrap_or(false);
            if !linked_evidence_valid {
                return Err(unprocessable(
                    "accepted exception evidence must bind complete, evaluable exact immutable drift evidence",
                ));
            }
        }
        let has_parallel_evidence = linked_evidence
            .get("parallel_comparisons")
            .and_then(Value::as_array)
            .is_some_and(|comparisons| !comparisons.is_empty());
        if input.action == "resolved" && !has_parallel_evidence {
            return Err(unprocessable(
                "manual exception resolution is limited to parallel-run drift bound to exact comparison evidence; use exact-evidence acceptance or the verification lifecycle for other exceptions",
            ));
        }
        let validated_resolution_evidence = if input.action == "resolved" {
            Some(
                validate_resolution_evidence(
                    input.workspace_id,
                    exception.batch_id,
                    input.migration_exception_id,
                    &input.evidence_json,
                )
                .await?,
            )
        } else {
            None
        };
        let stored_evidence = json!({
            "actor_user_id": input.actor_user_id,
            "exact_exception_version": input.exact_exception_version,
            "linked_exact_evidence": linked_evidence,
            "validated_resolution_evidence": validated_resolution_evidence,
            "reason": input.reason,
            "user_evidence": input.evidence_json,
        });
        let resolution_id = str::uuid();
        let correlation_id = str::uuid();
        db::query!(
            "INSERT INTO migration_exception_resolutions (
                 id, workspace_id, migration_exception_id, batch_id, action, previous_status, next_status,
                 exact_exception_version, reason, evidence_json, idempotency_key, request_sha256,
                 actor_type, actor_user_id, signer_capability, correlation_id
             ) VALUES (
                 {resolution_id}, {input.workspace_id}, {input.migration_exception_id}, {exception.batch_id}, {input.action}, {exception.status}, {input.action},
                 {input.exact_exception_version}, {input.reason}, {stored_evidence}, {input.idempotency_key}, {request_hash},
                 'user', {input.actor_user_id}, {signer_capability}, {correlation_id}
             )"
        )
        .insert()
        .await?;
        db::query!(
            "UPDATE migration_exceptions
             SET status = {input.action}, resolution_evidence_json = {stored_evidence},
                 version = version + 1, actor_type = 'user', actor_user_id = {input.actor_user_id},
                 correlation_id = {correlation_id}, updated_at = now()
             WHERE workspace_id = {input.workspace_id} AND id = {input.migration_exception_id}
               AND version = {input.exact_exception_version}"
        )
        .statement()
        .await?;
        let event_id = str::uuid();
        let metadata = json!({
            "migration_exception_id": input.migration_exception_id,
            "resolution_id": resolution_id,
            "previous_exception_status": exception.status,
            "next_exception_status": input.action,
            "exact_exception_version": input.exact_exception_version,
        });
        db::query!(
            "INSERT INTO migration_batch_events (
                 id, workspace_id, batch_id, event_type, batch_version, reason, metadata,
                 actor_type, actor_user_id, correlation_id
             ) VALUES (
                 {event_id}, {input.workspace_id}, {exception.batch_id}, 'exception_state_change',
                 (SELECT version FROM migration_batches WHERE workspace_id = {input.workspace_id} AND id = {exception.batch_id}),
                 {input.reason}, {metadata}, 'user', {input.actor_user_id}, {correlation_id}
             )"
        )
        .insert()
        .await?;
        Ok(ExceptionResolutionResult {
            resolution_id,
            migration_exception_id: input.migration_exception_id,
            batch_id: exception.batch_id,
            previous_status: exception.status,
            next_status: input.action,
            exact_exception_version: input.exact_exception_version,
            idempotent_replay: false,
        })
    }

    /// Must run inside `with_workspace_context`. This fresh verifier supersedes PR27's evidence-only
    /// final-cutover path: it evaluates terminal archive/cutover gates and transitions lifecycle truthfully.
    pub async fn verify_final_cutover(
        workspace_id: Uuid,
        batch_id: Uuid,
        actor_user_id: i64,
        idempotency_key: String,
    ) -> laravel::Result<VerificationRunResult> {
        validate_idempotency_key(&idempotency_key)?;
        validate_owner_or_accountant(workspace_id, actor_user_id, "run final cutover verification").await?;
        // Lock state before batch in the same order as cutover commit to avoid authority-flip deadlocks.
        let state = load_state_for_update(workspace_id).await?;
        let batch = load_cutover_batch_for_update(workspace_id, batch_id).await?;
        if !matches!(batch.batch_kind.as_str(), "final_archive" | "cutover") {
            return Err(conflict(
                "the PR31 truthful final-cutover verifier only supports final-archive and cutover batches",
            ));
        }
        let lock_key = format!("migration-final-cutover-verification:{workspace_id}:{batch_id}");
        db::query!("SELECT pg_advisory_xact_lock(hashtextextended({lock_key}, 0))")
            .statement()
            .await?;
        let request_sha256 = dependency_input_sha256(&json!({
            "batch_id": batch_id,
            "batch_kind": batch.batch_kind,
            "idempotency_key": idempotency_key,
            "operation_type": "verify_final_cutover",
            "rule_version": FINAL_CUTOVER_RULE_VERSION,
            "schema_version": FINAL_CUTOVER_SCHEMA_VERSION,
            "verifier_version": FINAL_CUTOVER_VERIFIER_VERSION,
        }));
        let operation_key = verification_operation_key(&idempotency_key);
        let existing = load_operation(workspace_id, batch_id, &operation_key).await?;
        if let Some(operation) = existing {
            if operation.request_sha256 != request_sha256 {
                return Err(conflict(
                    "final-cutover verification operation request hash does not match the stored immutable operation",
                ));
            }
            if matches!(operation.status.as_str(), "succeeded" | "failed") {
                return load_verification_replay(workspace_id, batch_id, operation.id).await;
            }
            return Err(conflict(
                "final-cutover verification operation exists in a non-terminal state and cannot be replayed exactly",
            ));
        }
        if batch.batch_kind == "final_archive" && state.final_archive_batch_id != Some(batch_id) {
            return Err(conflict(
                "non-current or superseded terminal archive evidence cannot be newly verified; use the exact current final-archive lifecycle evidence",
            ));
        }

        if batch.batch_kind == "final_archive" {
            if batch.status != "verifying" {
                return Err(conflict(format!(
                    "final-archive verification requires archive batch status verifying, not {}",
                    batch.status
                )));
            }
        } else if batch.status == "validating" {
            transition_batch(workspace_id, batch_id, "validating", "verifying", actor_user_id, None).await?;
        } else if batch.status != "verifying" {
            return Err(conflict(format!(
                "cutover readiness verification requires batch status validating or verifying, not {}",
                batch.status
            )));
        }
        let batch = load_cutover_batch(workspace_id, batch_id).await?;

        let operation_id = str::uuid();
        let correlation_id = str::uuid();
        let ordering_index: i32 = db::query!(
            "SELECT COALESCE(max(ordering_index), 0) + 1 FROM migration_operations
             WHERE workspace_id = {workspace_id} AND batch_id = {batch_id}"
        )
        .scalar()
        .await?
        .unwrap_or(0);
        db::query!(
            "INSERT INTO migration_operations (
                 id, workspace_id, batch_id, operation_key, operation_type, ordering_index,
                 request_sha256, correlation_id, actor_type, actor_user_id
             ) VALUES (
                 {operation_id}, {workspace_id}, {batch_id}, {operation_key}, 'verify_final_cutover', {ordering_index},
                 {request_sha256}, {correlation_id}, 'user', {actor_user_id}
             )"
        )
        .insert()
        .await?;
        transition_operation(
            workspace_id,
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
        Box::pin(execute_final_verification(
            workspace_id,
            batch,
            operation_id,
            1,
            actor_user_id,
        ))
        .await
    }

    /// Must run inside `with_workspace_context`; the authority flip, batch lifecycle, and immutable evidence are atomic.
    pub async fn commit_cutover(input: CommitCutoverInput) -> laravel::Result<CommitCutoverResult> {
        validate_idempotency_key(&input.nonce)?;
        validate_owner_or_accountant(input.workspace_id, input.actor_user_id, "commit final cutover").await?;
        let lock_key = format!(
            "migration-cutover-commit:{}:{}",
            input.workspace_id, input.cutover_batch_id
        );
        db::query!("SELECT pg_advisory_xact_lock(hashtextextended({lock_key}, 0))")
            .statement()
            .await?;
        let request_sha256 = dependency_input_sha256(&json!({
            "cutover_batch_id": input.cutover_batch_id,
            "final_verification_report_id": input.final_verification_report_id,
            "nonce": input.nonce,
            "operation_type": "cutover",
        }));
        let existing = load_operation(input.workspace_id, input.cutover_batch_id, CUTOVER_OPERATION_KEY).await?;
        if let Some(operation) = existing {
            if operation.request_sha256 != request_sha256 {
                return Err(conflict(
                    "migration_cutover_commit_nonce_conflict: cutover operation was already recorded with different nonce/report input",
                ));
            }
            if operation.status == "succeeded" {
                return load_cutover_commit_replay(input.workspace_id, input.cutover_batch_id, operation.id).await;
            }
            return Err(conflict(
                "cutover operation exists in a non-terminal state and cannot be replayed exactly",
            ));
        }

        let state = load_state_for_update(input.workspace_id).await?;
        let batch = load_cutover_batch_for_update(input.workspace_id, input.cutover_batch_id).await?;
        if batch.batch_kind != "cutover" || batch.status != "cutover_ready" {
            return Err(conflict(format!(
                "cutover commit requires a cutover_ready cutover batch, not {} {}",
                batch.batch_kind, batch.status
            )));
        }
        let Some(final_archive_batch_id) = state.final_archive_batch_id else {
            return Err(conflict("cutover commit requires workspace final-archive evidence"));
        };
        if state.current_authoritative_system != "quickbooks_online"
            || state.migration_interaction_mode != "cutover_frozen"
            || state.parallel_run_write_policy.as_deref() != Some("hard_read_only")
            || state.cutover_batch_id != Some(input.cutover_batch_id)
            || state.active_cutover_candidate_batch_id != Some(batch.root_batch_id)
            || state.last_verification_report_id != Some(input.final_verification_report_id)
        {
            return Err(conflict(
                "workspace authority state is not the exact serialized pre-flip cutover freeze state",
            ));
        }
        validate_final_report_for_commit(
            input.workspace_id,
            input.cutover_batch_id,
            input.final_verification_report_id,
        )
        .await?;
        validate_current_archive_signoff_scope(
            input.workspace_id,
            batch.id,
            batch.root_batch_id,
            final_archive_batch_id,
        )
        .await?;
        validate_no_open_cutover_blockers(input.workspace_id, batch.root_batch_id).await?;
        validate_no_inflight_root_operations(input.workspace_id, batch.root_batch_id).await?;

        let operation_id = str::uuid();
        let operation_correlation_id = str::uuid();
        let ordering_index: i32 = db::query!(
            "SELECT COALESCE(max(ordering_index), 0) + 1 FROM migration_operations
             WHERE workspace_id = {input.workspace_id} AND batch_id = {input.cutover_batch_id}"
        )
        .scalar()
        .await?
        .unwrap_or(0);
        db::query!(
            "INSERT INTO migration_operations (
                 id, workspace_id, batch_id, operation_key, operation_type, ordering_index,
                 request_sha256, correlation_id, actor_type, actor_user_id
             ) VALUES (
                 {operation_id}, {input.workspace_id}, {input.cutover_batch_id}, {CUTOVER_OPERATION_KEY}, 'cutover', {ordering_index},
                 {request_sha256}, {operation_correlation_id}, 'user', {input.actor_user_id}
             )"
        )
        .insert()
        .await?;
        transition_operation(
            input.workspace_id,
            input.cutover_batch_id,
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

        let next_epoch = state.comparison_epoch + 1;
        let event_correlation_id = str::uuid();
        let authority_event_id = str::uuid();
        let metadata = json!({
            "cutover_batch_id": input.cutover_batch_id,
            "final_archive_batch_id": final_archive_batch_id,
            "final_verification_report_id": input.final_verification_report_id,
            "nonce_sha256": hex::encode(Sha256::digest(input.nonce.as_bytes())),
            "quickbooks_write_back": "none",
            "rollback": "archive_and_restore_runbook_only",
        });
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
             ) VALUES (
                 {authority_event_id}, {input.workspace_id}, {state.id}, 'authority_transition',
                 {state.current_authoritative_system}, 'books',
                 {state.migration_interaction_mode}, 'books_authoritative',
                 {state.parallel_run_write_policy}, NULL, {next_epoch},
                 {state.active_cutover_candidate_batch_id}, {state.active_cutover_candidate_batch_id},
                 {state.final_archive_batch_id}, {final_archive_batch_id},
                 {state.cutover_batch_id}, {input.cutover_batch_id},
                 {state.last_verification_report_id}, {input.final_verification_report_id},
                 'commit Books-authoritative final cutover', {metadata}, 'user', {input.actor_user_id}, {event_correlation_id}
             )"
        )
        .insert()
        .await?;
        db::query!(
            "UPDATE workspace_migration_states
             SET current_authoritative_system = 'books',
                 migration_interaction_mode = 'books_authoritative',
                 parallel_run_write_policy = NULL,
                 final_archive_batch_id = {final_archive_batch_id},
                 cutover_batch_id = {input.cutover_batch_id},
                 last_verification_report_id = {input.final_verification_report_id},
                 comparison_epoch = {next_epoch},
                 version = version + 1,
                 actor_type = 'user', actor_user_id = {input.actor_user_id},
                 correlation_id = {event_correlation_id}, updated_at = now()
             WHERE workspace_id = {input.workspace_id} AND id = {state.id}"
        )
        .statement()
        .await?;
        transition_batch(
            input.workspace_id,
            input.cutover_batch_id,
            "cutover_ready",
            "cutover_committed",
            input.actor_user_id,
            Some(input.final_verification_report_id),
        )
        .await?;
        let archive_event_id = str::uuid();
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
             ) VALUES (
                 {archive_event_id}, {input.workspace_id}, {state.id}, 'archive_completed',
                 'books', 'books', 'books_authoritative', 'books_authoritative',
                 NULL, NULL, {next_epoch},
                 {state.active_cutover_candidate_batch_id}, {state.active_cutover_candidate_batch_id},
                 {final_archive_batch_id}, {final_archive_batch_id},
                 {input.cutover_batch_id}, {input.cutover_batch_id},
                 {input.final_verification_report_id}, {input.final_verification_report_id},
                 'terminal QuickBooks archive retained for archive-and-restore runbook', {metadata},
                 'user', {input.actor_user_id}, {event_correlation_id}
             )"
        )
        .insert()
        .await?;
        let result_json = json!({
            "authority_transition_event_id": authority_event_id,
            "archive_completed_event_id": archive_event_id,
            "cutover_batch_id": input.cutover_batch_id,
            "final_archive_batch_id": final_archive_batch_id,
            "final_verification_report_id": input.final_verification_report_id,
            "operation_id": operation_id,
        });
        let result_sha256 = dependency_input_sha256(&result_json);
        transition_operation(
            input.workspace_id,
            input.cutover_batch_id,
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
        Ok(CommitCutoverResult {
            cutover_batch_id: input.cutover_batch_id,
            operation_id,
            authority_transition_event_id: authority_event_id,
            archive_completed_event_id: archive_event_id,
            final_archive_batch_id,
            final_verification_report_id: input.final_verification_report_id,
            batch_status: "cutover_committed".to_string(),
            authoritative_system: "books".to_string(),
            migration_interaction_mode: "books_authoritative".to_string(),
            parallel_run_write_policy: None,
            comparison_epoch: next_epoch,
            idempotent_replay: false,
        })
    }
}

fn verification_operation_key(idempotency_key: &str) -> String {
    let digest = hex::encode(Sha256::digest(idempotency_key.as_bytes()));
    format!("{VERIFY_OPERATION_KEY}:{}", &digest[..32])
}

struct SupersededArchiveEvidence {
    batch_id: Uuid,
    artifact_id: Uuid,
    payload_sha256: String,
    canonical_snapshot_sha256: String,
    verification_report_id: Uuid,
    verification_report_sha256: String,
}

#[derive(db::FromRow)]
struct TerminalArchiveExceptionRow {
    id: Uuid,
    batch_id: Uuid,
    verification_report_id: Option<Uuid>,
    control_total_id: Option<Uuid>,
    reason_code: String,
    status: String,
    version: i64,
}

struct TerminalArchiveSupersessionClosureInput<'a> {
    workspace_id: Uuid,
    supersession_id: Uuid,
    evidence: &'a SupersededArchiveEvidence,
    replacement_batch_id: Uuid,
    replacement_artifact_id: Uuid,
    replacement_payload_sha256: &'a str,
    replacement_canonical_snapshot_sha256: &'a str,
    workspace_state_event_id: Uuid,
    actor_user_id: i64,
    actor_capability: &'a str,
    correlation_id: Uuid,
}

async fn close_superseded_terminal_archive_exceptions(
    input: TerminalArchiveSupersessionClosureInput<'_>,
) -> laravel::Result<()> {
    let TerminalArchiveSupersessionClosureInput {
        workspace_id,
        supersession_id,
        evidence,
        replacement_batch_id,
        replacement_artifact_id,
        replacement_payload_sha256,
        replacement_canonical_snapshot_sha256,
        workspace_state_event_id,
        actor_user_id,
        actor_capability,
        correlation_id,
    } = input;
    let exceptions: Vec<TerminalArchiveExceptionRow> = db::query!(
        "SELECT exceptions.id, exceptions.batch_id, exceptions.verification_report_id,
                exceptions.control_total_id, exceptions.reason_code, exceptions.status, exceptions.version
         FROM migration_exceptions exceptions
         JOIN migration_verification_reports reports
           ON reports.workspace_id = exceptions.workspace_id
          AND reports.id = exceptions.verification_report_id
         WHERE exceptions.workspace_id = {workspace_id}
           AND exceptions.batch_id = {evidence.batch_id}
           AND exceptions.severity = 'critical'
           AND exceptions.status IN ('open', 'acknowledged')
           AND reports.verification_type = 'final_cutover_verification'
         ORDER BY reports.verification_sequence ASC, exceptions.id ASC
         FOR UPDATE OF exceptions"
    )
    .select_as()
    .await?;

    for exception in exceptions {
        let closure_reason =
            "terminal archive proof failure superseded by exact owner/accountant replacement evidence".to_string();
        let validated_evidence = json!({
            "kind": "terminal_archive_supersession",
            "lifecycle_closure": "system_terminal_archive_supersession",
            "terminal_archive_supersession_id": supersession_id,
            "workspace_state_event_id": workspace_state_event_id,
            "superseded_final_archive_batch_id": evidence.batch_id,
            "replacement_final_archive_batch_id": replacement_batch_id,
            "superseded_artifact_id": evidence.artifact_id,
            "replacement_artifact_id": replacement_artifact_id,
            "superseded_payload_sha256": evidence.payload_sha256,
            "replacement_payload_sha256": replacement_payload_sha256,
            "superseded_canonical_snapshot_sha256": evidence.canonical_snapshot_sha256,
            "replacement_canonical_snapshot_sha256": replacement_canonical_snapshot_sha256,
            "failure_verification_report_id": evidence.verification_report_id,
            "failure_verification_report_sha256": evidence.verification_report_sha256,
            "migration_exception_id": exception.id,
            "exception_verification_report_id": exception.verification_report_id,
            "exception_control_total_id": exception.control_total_id,
            "exception_reason_code": exception.reason_code,
            "terminal_archive_supersession_actor_type": "user",
            "actor_user_id": actor_user_id,
            "actor_capability": actor_capability,
            "correlation_id": correlation_id,
        });
        let stored_evidence = json!({
            "actor_user_id": actor_user_id,
            "exact_exception_version": exception.version,
            "lifecycle_closure": "system_terminal_archive_supersession",
            "reason": closure_reason,
            "terminal_archive_supersession_id": supersession_id,
            "validated_resolution_evidence": validated_evidence,
        });
        let idempotency_key = format!("terminal-archive-supersession:{}:{}", supersession_id, exception.id);
        let request_sha256 = dependency_input_sha256(&json!({
            "action": "resolved",
            "exact_exception_version": exception.version,
            "migration_exception_id": exception.id,
            "reason": closure_reason,
            "validated_resolution_evidence": validated_evidence,
        }));
        let resolution_id = str::uuid();
        db::query!(
            "INSERT INTO migration_exception_resolutions (
                 id, workspace_id, migration_exception_id, batch_id, action, previous_status, next_status,
                 exact_exception_version, reason, evidence_json, idempotency_key, request_sha256,
                 actor_type, actor_user_id, signer_capability, correlation_id
             ) VALUES (
                 {resolution_id}, {workspace_id}, {exception.id}, {exception.batch_id}, 'resolved', {exception.status}, 'resolved',
                 {exception.version}, {closure_reason}, {stored_evidence}, {idempotency_key}, {request_sha256},
                 'system', {actor_user_id}, {actor_capability}, {correlation_id}
             )"
        )
        .insert()
        .await?;
        db::query!(
            "UPDATE migration_exceptions
             SET status = 'resolved', resolution_evidence_json = {stored_evidence},
                 version = version + 1, actor_type = 'system', actor_user_id = {actor_user_id},
                 correlation_id = {correlation_id}, updated_at = now()
             WHERE workspace_id = {workspace_id} AND id = {exception.id}
               AND version = {exception.version}"
        )
        .statement()
        .await?;
        let event_id = str::uuid();
        let metadata = json!({
            "migration_exception_id": exception.id,
            "resolution_id": resolution_id,
            "terminal_archive_supersession_id": supersession_id,
            "previous_exception_status": exception.status,
            "next_exception_status": "resolved",
            "exact_exception_version": exception.version,
            "lifecycle_closure": "system_terminal_archive_supersession",
        });
        db::query!(
            "INSERT INTO migration_batch_events (
                 id, workspace_id, batch_id, event_type, batch_version, reason, metadata,
                 actor_type, actor_user_id, correlation_id
             ) VALUES (
                 {event_id}, {workspace_id}, {exception.batch_id}, 'exception_state_change',
                 (SELECT version FROM migration_batches WHERE workspace_id = {workspace_id} AND id = {exception.batch_id}),
                 {closure_reason}, {metadata}, 'system', {actor_user_id}, {correlation_id}
             )"
        )
        .insert()
        .await?;
    }
    Ok(())
}

async fn load_superseded_archive_evidence(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    batch_id: Uuid,
) -> laravel::Result<SupersededArchiveEvidence> {
    let batch = load_cutover_batch(workspace_id, batch_id).await?;
    if batch.batch_kind != "final_archive" || batch.root_batch_id != root_batch_id || batch.status != "verifying" {
        return Err(conflict(
            "terminal archive supersession requires the exact current archive to be a non-verified final-archive batch in the active root chain",
        ));
    }

    #[derive(db::FromRow)]
    struct ArtifactRow {
        id: Uuid,
        payload_sha256: String,
    }
    let artifact: ArtifactRow = db::query!(
        "SELECT id, payload_sha256 FROM migration_source_artifacts
         WHERE workspace_id = {workspace_id} AND batch_id = {batch_id}
           AND metadata ->> 'terminal_archive' = 'true'
         ORDER BY created_at ASC, id ASC LIMIT 1"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| conflict("terminal archive supersession requires immutable prior artifact evidence"))?;

    #[derive(db::FromRow)]
    struct BatchEvidenceRow {
        source_snapshot_sha256: Option<String>,
    }
    let batch_evidence: BatchEvidenceRow = db::query!(
        "SELECT source_snapshot_sha256 FROM migration_batches WHERE workspace_id = {workspace_id} AND id = {batch_id}"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| conflict("terminal archive supersession requires immutable prior batch evidence"))?;
    let canonical_snapshot_sha256 = batch_evidence
        .source_snapshot_sha256
        .ok_or_else(|| conflict("terminal archive supersession requires immutable prior canonical archive evidence"))?;

    #[derive(db::FromRow)]
    struct ReportRow {
        id: Uuid,
        report_sha256: String,
    }
    let report: ReportRow = db::query!(
        "SELECT reports.id, reports.report_sha256
         FROM migration_verification_reports reports
         WHERE reports.workspace_id = {workspace_id} AND reports.batch_id = {batch_id}
           AND reports.verification_type = 'final_cutover_verification'
           AND reports.overall_result IN ('failed', 'unresolved')
           AND EXISTS (
               SELECT 1
               FROM migration_exceptions exceptions
               WHERE exceptions.workspace_id = {workspace_id}
                 AND exceptions.batch_id = {batch_id}
                 AND exceptions.verification_report_id = reports.id
                 AND exceptions.severity = 'critical'
                 AND exceptions.status IN ('open', 'acknowledged')
           )
         ORDER BY reports.verification_sequence DESC LIMIT 1"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| {
        conflict("terminal archive supersession requires exact failed or unresolved pre-commit verification evidence")
    })?;
    let active_critical_exceptions: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND batch_id = {batch_id}
           AND severity = 'critical' AND status IN ('open', 'acknowledged')"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    if active_critical_exceptions == 0 {
        return Err(conflict(
            "terminal archive supersession requires active failed pre-commit critical exception evidence",
        ));
    }

    Ok(SupersededArchiveEvidence {
        batch_id,
        artifact_id: artifact.id,
        payload_sha256: artifact.payload_sha256,
        canonical_snapshot_sha256,
        verification_report_id: report.id,
        verification_report_sha256: report.report_sha256,
    })
}

#[derive(db::FromRow)]
struct CutoverBatchRow {
    id: Uuid,
    status: String,
    root_batch_id: Uuid,
    batch_kind: String,
    migration_mode: String,
    cutoff_date: Date,
    functional_currency: String,
    timezone: String,
    source_product_region: Option<String>,
}

async fn load_cutover_batch(workspace_id: Uuid, batch_id: Uuid) -> laravel::Result<CutoverBatchRow> {
    db::query!(
        "SELECT id, status, root_batch_id, batch_kind, migration_mode, cutoff_date, functional_currency, timezone, source_product_region
         FROM migration_batches WHERE workspace_id = {workspace_id} AND id = {batch_id}"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::abort_with(StatusCode::NOT_FOUND, "migration batch not found"))
}

async fn load_cutover_batch_for_update(workspace_id: Uuid, batch_id: Uuid) -> laravel::Result<CutoverBatchRow> {
    db::query!(
        "SELECT id, status, root_batch_id, batch_kind, migration_mode, cutoff_date, functional_currency, timezone, source_product_region
         FROM migration_batches WHERE workspace_id = {workspace_id} AND id = {batch_id} FOR UPDATE"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::abort_with(StatusCode::NOT_FOUND, "migration batch not found"))
}

#[derive(db::FromRow)]
struct WorkspaceStateRow {
    id: Uuid,
    current_authoritative_system: String,
    migration_interaction_mode: String,
    parallel_run_write_policy: Option<String>,
    active_cutover_candidate_batch_id: Option<Uuid>,
    final_archive_batch_id: Option<Uuid>,
    cutover_batch_id: Option<Uuid>,
    last_verification_report_id: Option<Uuid>,
    comparison_epoch: i64,
}

async fn load_state_for_update(workspace_id: Uuid) -> laravel::Result<WorkspaceStateRow> {
    db::query!(
        "SELECT id, current_authoritative_system, migration_interaction_mode, parallel_run_write_policy,
                active_cutover_candidate_batch_id, final_archive_batch_id, cutover_batch_id,
                last_verification_report_id, comparison_epoch
         FROM workspace_migration_states WHERE workspace_id = {workspace_id} FOR NO KEY UPDATE"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("workspace migration state missing"))
}

#[derive(db::FromRow)]
struct ExistingBatchRow {
    id: Uuid,
    batch_config_sha256: String,
}

async fn find_batch_by_idempotency(workspace_id: Uuid, key: &str) -> laravel::Result<Option<ExistingBatchRow>> {
    db::query!(
        "SELECT id, batch_config_sha256 FROM migration_batches
         WHERE workspace_id = {workspace_id} AND idempotency_key = {key}"
    )
    .select_one_as()
    .await
}

#[derive(db::FromRow)]
struct CutoverFreezeEventRow {
    id: Uuid,
    next_authoritative_system: String,
    next_interaction_mode: String,
    next_write_policy: Option<String>,
    comparison_epoch: i64,
}

async fn find_cutover_freeze_event(
    workspace_id: Uuid,
    cutover_batch_id: Uuid,
) -> laravel::Result<Option<CutoverFreezeEventRow>> {
    db::query!(
        "SELECT id, next_authoritative_system, next_interaction_mode, next_write_policy, comparison_epoch
         FROM workspace_migration_state_events
         WHERE workspace_id = {workspace_id}
           AND event_type = 'authority_transition'
           AND next_interaction_mode = 'cutover_frozen'
           AND next_cutover_batch_id = {cutover_batch_id}
         ORDER BY created_at DESC, id DESC LIMIT 1"
    )
    .select_one_as()
    .await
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

async fn validate_owner_or_accountant(workspace_id: Uuid, actor_user_id: i64, action: &str) -> laravel::Result<String> {
    let role: Option<String> = db::query!(
        "SELECT role FROM workspace_members WHERE workspace_id = {workspace_id} AND user_id = {actor_user_id}"
    )
    .scalar()
    .await?;
    let Some(role) = role.filter(|role| matches!(role.as_str(), "owner" | "accountant")) else {
        return Err(laravel::abort_with(
            StatusCode::FORBIDDEN,
            format!("only owner or accountant workspace members may {action}"),
        ));
    };
    Ok(role)
}

fn validate_idempotency_key(key: &str) -> laravel::Result<()> {
    if key.trim().is_empty() || key.len() > 256 || key.chars().any(char::is_control) {
        return Err(unprocessable(
            "idempotency key/nonce is required, must be at most 256 bytes, and cannot contain control characters",
        ));
    }
    Ok(())
}

fn validate_archive_input(input: &FinalArchiveImportInput) -> laravel::Result<()> {
    validate_idempotency_key(&input.idempotency_key)?;
    if input.bytes.is_empty() || input.bytes.len() > MAX_QBO_UPLOAD_BYTES {
        return Err(unprocessable(format!(
            "terminal archive payload must be non-empty and at most {MAX_QBO_UPLOAD_BYTES} bytes"
        )));
    }
    if input.filename.trim().is_empty() || input.filename.len() > 1024 || input.filename.chars().any(char::is_control) {
        return Err(unprocessable(
            "filename is required, must be at most 1024 bytes, and cannot contain control characters",
        ));
    }
    if input
        .content_type
        .as_deref()
        .is_some_and(|value| value.trim().is_empty() || value.len() > 256 || value.chars().any(char::is_control))
    {
        return Err(unprocessable(
            "content_type must be non-empty, at most 256 bytes, and contain no control characters when provided",
        ));
    }
    Ok(())
}

fn validate_runbook_evidence(evidence: &Value) -> laravel::Result<()> {
    let required_strings = ["restore_owner", "rollback_decision_authority"];
    for key in required_strings {
        if evidence
            .get(key)
            .and_then(Value::as_str)
            .is_none_or(|value| value.trim().is_empty())
        {
            return Err(unprocessable(format!(
                "archive restore runbook evidence requires non-empty {key}"
            )));
        }
    }
    for key in ["restore_steps", "verification_checklist"] {
        let valid = evidence.get(key).and_then(Value::as_array).is_some_and(|steps| {
            !steps.is_empty()
                && steps
                    .iter()
                    .all(|step| step.as_str().is_some_and(|step| !step.trim().is_empty()))
        });
        if !valid {
            return Err(unprocessable(format!(
                "archive restore runbook evidence requires {key} as a non-empty array of non-empty strings"
            )));
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn insert_archive_artifact(
    workspace_id: Uuid,
    batch_id: Uuid,
    artifact_kind: &str,
    filename: &str,
    content_type: Option<&str>,
    bytes: &[u8],
    payload_sha256: &str,
    metadata: Value,
    actor_user_id: i64,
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
             {payload_sha256}, {payload_sha256}, {data}, {QBO_FILE_PARSER_VERSION}, 'plaintext_bounded',
             'none', 'migration_evidence', {metadata}, 'user', {actor_user_id}, {correlation_id}
         )"
    )
    .insert()
    .await?;
    Ok(artifact_id)
}

async fn load_archive_import_result(
    workspace_id: Uuid,
    batch_id: Uuid,
    replay: bool,
) -> laravel::Result<FinalArchiveImportResult> {
    #[derive(db::FromRow)]
    struct Row {
        root_batch_id: Uuid,
        source_snapshot_sha256: Option<String>,
        batch_config_json: Value,
    }
    let batch: Row = db::query!(
        "SELECT root_batch_id, source_snapshot_sha256, batch_config_json FROM migration_batches
         WHERE workspace_id = {workspace_id} AND id = {batch_id}"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("final archive batch missing"))?;
    let artifact_id: Uuid = db::query!(
        "SELECT id FROM migration_source_artifacts WHERE workspace_id = {workspace_id} AND batch_id = {batch_id}
           AND metadata ->> 'terminal_archive' = 'true'
         ORDER BY created_at ASC, id ASC LIMIT 1"
    )
    .scalar()
    .await?
    .ok_or_else(|| laravel::Error::msg("final archive artifact missing"))?;
    let operation_id: Uuid = db::query!(
        "SELECT id FROM migration_operations WHERE workspace_id = {workspace_id} AND batch_id = {batch_id}
           AND operation_key = {ARCHIVE_OPERATION_KEY}"
    )
    .scalar()
    .await?
    .ok_or_else(|| laravel::Error::msg("final archive operation missing"))?;
    let artifact_kind: String = db::query!(
        "SELECT artifact_kind FROM migration_source_artifacts WHERE workspace_id = {workspace_id} AND id = {artifact_id}"
    )
    .scalar()
    .await?
    .ok_or_else(|| laravel::Error::msg("final archive artifact kind missing"))?;
    let payload_sha256: String = db::query!(
        "SELECT payload_sha256 FROM migration_source_artifacts WHERE workspace_id = {workspace_id} AND id = {artifact_id}"
    )
    .scalar()
    .await?
    .ok_or_else(|| laravel::Error::msg("final archive artifact hash missing"))?;
    let member_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_final_archive_members
         WHERE workspace_id = {workspace_id} AND final_archive_batch_id = {batch_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    let metadata: Value = db::query!(
        "SELECT metadata FROM migration_source_artifacts WHERE workspace_id = {workspace_id} AND id = {artifact_id}"
    )
    .scalar()
    .await?
    .ok_or_else(|| laravel::Error::msg("final archive artifact metadata missing"))?;
    #[derive(db::FromRow)]
    struct SupersessionRow {
        id: Uuid,
        superseded_final_archive_batch_id: Uuid,
        workspace_state_event_id: Uuid,
    }
    let supersession: Option<SupersessionRow> = db::query!(
        "SELECT id, superseded_final_archive_batch_id, workspace_state_event_id
         FROM migration_final_archive_supersessions
         WHERE workspace_id = {workspace_id} AND replacement_final_archive_batch_id = {batch_id}"
    )
    .select_one_as()
    .await?;
    let expected_superseded_batch_id = batch
        .batch_config_json
        .get("superseded_final_archive_batch_id")
        .and_then(Value::as_str)
        .map(str::to_string);
    let (supersession_id, superseded_final_archive_batch_id, supersession_event_id) =
        match (expected_superseded_batch_id, supersession) {
            (Some(expected), Some(row)) if row.superseded_final_archive_batch_id.to_string() == expected => (
                Some(row.id),
                Some(row.superseded_final_archive_batch_id),
                Some(row.workspace_state_event_id),
            ),
            (None, None) => (None, None, None),
            _ => {
                return Err(laravel::Error::msg(
                    "final archive immutable batch configuration and supersession evidence do not match",
                ));
            }
        };
    Ok(FinalArchiveImportResult {
        batch_id,
        root_batch_id: batch.root_batch_id,
        artifact_id,
        operation_id,
        status: "verifying".to_string(),
        idempotent_replay: replay,
        artifact_kind,
        member_count,
        object_count: metadata.get("object_count").and_then(Value::as_i64).unwrap_or(0),
        quarantined_count: metadata.get("quarantined_count").and_then(Value::as_i64).unwrap_or(0),
        payload_sha256,
        canonical_snapshot_sha256: batch.source_snapshot_sha256.unwrap_or_default(),
        parser_version: QBO_FILE_PARSER_VERSION.to_string(),
        normalization_version: QBO_FILE_NORMALIZER_VERSION.to_string(),
        supersession_id,
        superseded_final_archive_batch_id,
        supersession_event_id,
    })
}

#[derive(db::FromRow)]
struct OperationRow {
    id: Uuid,
    status: String,
    request_sha256: String,
}

async fn load_operation(workspace_id: Uuid, batch_id: Uuid, key: &str) -> laravel::Result<Option<OperationRow>> {
    db::query!(
        "SELECT id, status, request_sha256 FROM migration_operations
         WHERE workspace_id = {workspace_id} AND batch_id = {batch_id} AND operation_key = {key}"
    )
    .select_one_as()
    .await
}

#[allow(clippy::too_many_arguments)]
async fn transition_batch(
    workspace_id: Uuid,
    batch_id: Uuid,
    previous_status: &str,
    next_status: &str,
    actor_user_id: i64,
    verification_report_id: Option<Uuid>,
) -> laravel::Result<()> {
    let event_id = str::uuid();
    let correlation_id = str::uuid();
    db::query!(
        "INSERT INTO migration_batch_events (
             id, workspace_id, batch_id, event_type, previous_status, next_status,
             batch_version, verification_report_id, actor_type, actor_user_id, correlation_id
         ) VALUES (
             {event_id}, {workspace_id}, {batch_id}, 'status_transition', {previous_status}, {next_status},
             (SELECT version + 1 FROM migration_batches WHERE workspace_id = {workspace_id} AND id = {batch_id}),
             {verification_report_id}, 'user', {actor_user_id}, {correlation_id}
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

#[derive(db::FromRow)]
struct AttestationRow {
    id: Uuid,
    batch_id: Uuid,
    attestation_type: String,
    exact_evidence_sha256: String,
    request_sha256: String,
    signer_capability: String,
}

async fn load_attestation_by_key(workspace_id: Uuid, key: &str) -> laravel::Result<Option<AttestationRow>> {
    db::query!(
        "SELECT id, batch_id, attestation_type, exact_evidence_sha256, request_sha256, signer_capability
         FROM migration_cutover_attestations WHERE workspace_id = {workspace_id} AND idempotency_key = {key}"
    )
    .select_one_as()
    .await
}

async fn validate_attestation_artifact_scope(
    workspace_id: Uuid,
    batch: &CutoverBatchRow,
    artifact_id: Uuid,
    require_same_batch: bool,
) -> laravel::Result<()> {
    #[derive(db::FromRow)]
    struct ArtifactScopeRow {
        batch_id: Uuid,
        root_batch_id: Uuid,
        terminal_archive: bool,
    }
    let scope: Option<ArtifactScopeRow> = db::query!(
        "SELECT artifacts.batch_id, batches.root_batch_id,
                COALESCE((artifacts.metadata ->> 'terminal_archive') = 'true', false) AS terminal_archive
         FROM migration_source_artifacts artifacts
         JOIN migration_batches batches
           ON batches.workspace_id = artifacts.workspace_id AND batches.id = artifacts.batch_id
         WHERE artifacts.workspace_id = {workspace_id} AND artifacts.id = {artifact_id}"
    )
    .select_one_as()
    .await?;
    let Some(scope) = scope else {
        return Err(unprocessable("bound cutover attestation artifact does not exist"));
    };
    if scope.root_batch_id != batch.root_batch_id
        || (require_same_batch && scope.batch_id != batch.id)
        || !scope.terminal_archive
    {
        return Err(unprocessable(
            "cutover attestation artifact evidence must belong to the exact terminal archive artifact and migration root chain",
        ));
    }
    Ok(())
}

struct CutoverSignoffArchiveBinding {
    final_archive_batch_id: Uuid,
    artifact_payload_sha256: String,
    verification_report_sha256: String,
}

async fn validate_cutover_signoff_archive_binding(
    workspace_id: Uuid,
    batch: &CutoverBatchRow,
    artifact_id: Uuid,
    report_id: Uuid,
    evidence_json: &Value,
) -> laravel::Result<CutoverSignoffArchiveBinding> {
    let state = load_state_for_update(workspace_id).await?;
    let Some(current_archive_batch_id) = state.final_archive_batch_id else {
        return Err(unprocessable(
            "cutover signoffs require a current terminal final-archive batch",
        ));
    };

    #[derive(db::FromRow)]
    struct ArtifactBindingRow {
        batch_id: Uuid,
        payload_sha256: String,
        batch_kind: String,
        root_batch_id: Uuid,
        batch_status: String,
        terminal_archive: bool,
    }
    let artifact: Option<ArtifactBindingRow> = db::query!(
        "SELECT artifacts.batch_id, artifacts.payload_sha256, batches.batch_kind, batches.root_batch_id,
                batches.status AS batch_status,
                COALESCE((artifacts.metadata ->> 'terminal_archive') = 'true', false) AS terminal_archive
         FROM migration_source_artifacts artifacts
         JOIN migration_batches batches
           ON batches.workspace_id = artifacts.workspace_id AND batches.id = artifacts.batch_id
         WHERE artifacts.workspace_id = {workspace_id} AND artifacts.id = {artifact_id}"
    )
    .select_one_as()
    .await?;
    let Some(artifact) = artifact else {
        return Err(unprocessable("bound cutover signoff artifact does not exist"));
    };
    if artifact.batch_id != current_archive_batch_id
        || artifact.batch_kind != "final_archive"
        || artifact.root_batch_id != batch.root_batch_id
        || artifact.batch_status != "verified"
        || !artifact.terminal_archive
    {
        return Err(unprocessable(
            "cutover signoffs must bind the exact current verified terminal final-archive artifact",
        ));
    }
    if evidence_json.get("archive_payload_sha256").and_then(Value::as_str) != Some(artifact.payload_sha256.as_str()) {
        return Err(unprocessable(
            "cutover signoff evidence must include the exact current archive_payload_sha256",
        ));
    }

    #[derive(db::FromRow)]
    struct ReportBindingRow {
        batch_id: Uuid,
        verification_type: String,
        overall_result: String,
        report_sha256: String,
    }
    let report: Option<ReportBindingRow> = db::query!(
        "SELECT batch_id, verification_type, overall_result, report_sha256
         FROM migration_verification_reports
         WHERE workspace_id = {workspace_id} AND id = {report_id}"
    )
    .select_one_as()
    .await?;
    let Some(report) = report else {
        return Err(unprocessable(
            "bound cutover signoff verification report does not exist",
        ));
    };
    if report.batch_id != current_archive_batch_id
        || report.verification_type != "final_cutover_verification"
        || report.overall_result != "passed"
    {
        return Err(unprocessable(
            "cutover signoffs must bind the exact passed final-cutover verification report for the current terminal archive",
        ));
    }
    let report_acceptable: Option<bool> =
        db::query!("SELECT migration_verification_report_row_is_acceptable({workspace_id}, {report_id})")
            .scalar()
            .await?;
    if report_acceptable != Some(true) {
        return Err(unprocessable(
            "cutover signoffs must bind an exact acceptable final-cutover verification report",
        ));
    }

    Ok(CutoverSignoffArchiveBinding {
        final_archive_batch_id: current_archive_batch_id,
        artifact_payload_sha256: artifact.payload_sha256,
        verification_report_sha256: report.report_sha256,
    })
}

async fn load_archive_member_hashes(
    workspace_id: Uuid,
    batch_id: Uuid,
    artifact_id: Option<Uuid>,
) -> laravel::Result<Vec<String>> {
    let Some(artifact_id) = artifact_id else {
        return Ok(Vec::new());
    };
    let mut hashes: Vec<String> = db::query!(
        "SELECT content_sha256 FROM migration_final_archive_members
         WHERE workspace_id = {workspace_id} AND final_archive_batch_id = {batch_id} AND artifact_id = {artifact_id}
         ORDER BY content_sha256 ASC"
    )
    .select_as()
    .await?;
    hashes.sort();
    Ok(hashes)
}

async fn load_artifact_payload_hash(workspace_id: Uuid, artifact_id: Option<Uuid>) -> laravel::Result<Option<String>> {
    let Some(artifact_id) = artifact_id else {
        return Ok(None);
    };
    db::query!(
        "SELECT payload_sha256 FROM migration_source_artifacts WHERE workspace_id = {workspace_id} AND id = {artifact_id}"
    )
    .scalar()
    .await
}

async fn load_report_hash(workspace_id: Uuid, report_id: Option<Uuid>) -> laravel::Result<Option<String>> {
    let Some(report_id) = report_id else {
        return Ok(None);
    };
    db::query!(
        "SELECT report_sha256 FROM migration_verification_reports WHERE workspace_id = {workspace_id} AND id = {report_id}"
    )
    .scalar()
    .await
}

fn acceptance_eligible_reason_code(reason_code: &str) -> bool {
    matches!(
        reason_code,
        "parallel_hash_rows_missing"
            | "parallel_hash_rows_new"
            | "parallel_target_correction_drift"
            | "parallel_control_total_drift"
            | "journal_count_mismatch"
            | "journal_sum_mismatch"
            | "journal_exchange_rate_mismatch"
            | "trial_balance_account_mismatch"
            | "trial_balance_account_currency_mismatch"
            | "statement_total_mismatch"
            | "bank_transaction_count_mismatch"
            | "bank_transaction_amount_mismatch"
            | "cash_bank_closing_balance_mismatch"
            | "cash_bank_opening_balance_mismatch"
            | "tax_summary_mismatch"
            | "final_archive_hash_set_mismatch"
    )
}

#[derive(db::FromRow)]
struct ExceptionRow {
    batch_id: Uuid,
    status: String,
    version: i64,
    reason_code: String,
}

async fn load_exception_for_update(workspace_id: Uuid, exception_id: Uuid) -> laravel::Result<ExceptionRow> {
    db::query!(
        "SELECT batch_id, status, version, reason_code FROM migration_exceptions
         WHERE workspace_id = {workspace_id} AND id = {exception_id} FOR UPDATE"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::abort_with(StatusCode::NOT_FOUND, "migration exception not found"))
}

#[derive(db::FromRow)]
struct ExceptionResolutionRow {
    id: Uuid,
    migration_exception_id: Uuid,
    batch_id: Uuid,
    previous_status: String,
    next_status: String,
    exact_exception_version: i64,
    request_sha256: String,
}

async fn load_exception_resolution_by_key(
    workspace_id: Uuid,
    key: &str,
) -> laravel::Result<Option<ExceptionResolutionRow>> {
    db::query!(
        "SELECT id, migration_exception_id, batch_id, previous_status, next_status, exact_exception_version, request_sha256
         FROM migration_exception_resolutions WHERE workspace_id = {workspace_id} AND idempotency_key = {key}"
    )
    .select_one_as()
    .await
}

async fn load_exception_exact_evidence(workspace_id: Uuid, exception_id: Uuid) -> laravel::Result<Value> {
    let comparisons: Vec<(Uuid, String)> = db::query!(
        "SELECT comparisons.id, comparisons.canonical_comparison_sha256
         FROM migration_parallel_comparison_exceptions links
         JOIN migration_parallel_run_comparisons comparisons
           ON comparisons.workspace_id = links.workspace_id AND comparisons.id = links.comparison_id
         WHERE links.workspace_id = {workspace_id} AND links.migration_exception_id = {exception_id}
         ORDER BY comparisons.created_at ASC, comparisons.id ASC"
    )
    .select_as()
    .await?;
    let report: Option<(Uuid, String)> = db::query!(
        "SELECT reports.id, reports.report_sha256
         FROM migration_exceptions exceptions
         JOIN migration_verification_reports reports
           ON reports.workspace_id = exceptions.workspace_id AND reports.id = exceptions.verification_report_id
         WHERE exceptions.workspace_id = {workspace_id} AND exceptions.id = {exception_id}"
    )
    .select_one_as()
    .await?;
    Ok(json!({
        "parallel_comparisons": comparisons.into_iter().map(|(id, sha256)| json!({
            "comparison_id": id,
            "canonical_comparison_sha256": sha256,
        })).collect::<Vec<_>>(),
        "verification_report": report.map(|(id, sha256)| json!({
            "verification_report_id": id,
            "report_sha256": sha256,
        })),
    }))
}

async fn validate_resolution_evidence(
    workspace_id: Uuid,
    exception_batch_id: Uuid,
    exception_id: Uuid,
    evidence: &Value,
) -> laravel::Result<Value> {
    let resolution_evidence = evidence
        .get("resolution_evidence")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            unprocessable("resolved exception evidence must include a resolution_evidence object binding exact immutable parallel-comparison evidence")
        })?;
    let root_batch_id: Option<Uuid> = db::query!(
        "SELECT root_batch_id FROM migration_batches WHERE workspace_id = {workspace_id} AND id = {exception_batch_id}"
    )
    .scalar()
    .await?;
    let Some(root_batch_id) = root_batch_id else {
        return Err(unprocessable(
            "migration exception batch is missing its root-chain evidence",
        ));
    };

    if let Some(comparison_id_text) = resolution_evidence
        .get("parallel_comparison_id")
        .and_then(Value::as_str)
    {
        let comparison_id = Uuid::parse_str(comparison_id_text)
            .map_err(|_| unprocessable("resolution_evidence.parallel_comparison_id must be a UUID"))?;
        let expected_hash = resolution_evidence
            .get("canonical_comparison_sha256")
            .and_then(Value::as_str)
            .ok_or_else(|| unprocessable("resolution comparison evidence must include canonical_comparison_sha256"))?;
        let row: Option<(Uuid, String, i64)> = db::query!(
            "SELECT id, canonical_comparison_sha256, comparison_sequence
             FROM migration_parallel_run_comparisons
             WHERE workspace_id = {workspace_id} AND id = {comparison_id} AND root_batch_id = {root_batch_id}"
        )
        .select_one_as()
        .await?;
        let Some((id, actual_hash, resolution_sequence)) = row else {
            return Err(unprocessable(
                "resolution comparison evidence must exist in the same migration root chain",
            ));
        };
        if actual_hash != expected_hash {
            return Err(unprocessable(
                "resolution comparison hash does not match the exact immutable comparison evidence",
            ));
        }
        let originally_linked: Option<Uuid> = db::query!(
            "SELECT comparison_id FROM migration_parallel_comparison_exceptions
             WHERE workspace_id = {workspace_id} AND migration_exception_id = {exception_id} AND comparison_id = {comparison_id}"
        )
        .scalar()
        .await?;
        if originally_linked.is_some() {
            return Err(unprocessable(
                "the original drift comparison cannot prove its own resolution",
            ));
        }
        let original_window: Option<(laravel::time::civil::Date, laravel::time::civil::Date, String, Option<Uuid>)> = db::query!(
            "SELECT comparisons.comparison_period_start, comparisons.comparison_period_end, comparisons.currency_code, comparisons.financial_account_id
             FROM migration_parallel_comparison_exceptions links
             JOIN migration_parallel_run_comparisons comparisons
               ON comparisons.workspace_id = links.workspace_id AND comparisons.id = links.comparison_id
             WHERE links.workspace_id = {workspace_id} AND links.migration_exception_id = {exception_id}
             ORDER BY comparisons.created_at ASC, comparisons.id ASC LIMIT 1"
        )
        .select_one_as()
        .await?;
        let resolution_window: Option<(
            laravel::time::civil::Date,
            laravel::time::civil::Date,
            String,
            Option<Uuid>,
        )> = db::query!(
            "SELECT comparison_period_start, comparison_period_end, currency_code, financial_account_id
             FROM migration_parallel_run_comparisons
             WHERE workspace_id = {workspace_id} AND id = {comparison_id}"
        )
        .select_one_as()
        .await?;
        if original_window.is_some() && original_window != resolution_window {
            return Err(unprocessable(
                "resolution comparison evidence must cover the exact original drift window, currency, and financial-account scope",
            ));
        }
        let original_sequence: i64 = db::query!(
            "SELECT COALESCE(max(comparisons.comparison_sequence), 0)::bigint
             FROM migration_parallel_comparison_exceptions links
             JOIN migration_parallel_run_comparisons comparisons
               ON comparisons.workspace_id = links.workspace_id AND comparisons.id = links.comparison_id
             WHERE links.workspace_id = {workspace_id} AND links.migration_exception_id = {exception_id}"
        )
        .scalar()
        .await?
        .unwrap_or(0);
        if original_sequence == 0 || resolution_sequence <= original_sequence {
            return Err(unprocessable(
                "resolution comparison evidence must deterministically postdate the original drift comparison evidence",
            ));
        }
        let evidence_valid: bool = db::query!(
            "SELECT migration_parallel_resolution_evidence_is_valid({workspace_id}, {exception_id}, {comparison_id}, {expected_hash})"
        )
        .scalar()
        .await?
        .unwrap_or(false);
        if !evidence_valid {
            return Err(unprocessable(
                "resolution comparison evidence must be exact-scope, complete, evaluable, and deterministically postdate the original evidence",
            ));
        }
        return Ok(json!({
            "kind": "parallel_comparison",
            "parallel_comparison_id": id,
            "canonical_comparison_sha256": actual_hash,
            "comparison_sequence": resolution_sequence,
            "superseded_drift_comparison_sequence": original_sequence,
            "ordering_semantics": "database-allocated comparison sequence under the serialized workspace migration-state lock; resolution evidence must be strictly later than all linked original drift comparisons",
        }));
    }

    Err(unprocessable(
        "resolved parallel-drift evidence must bind parallel_comparison_id",
    ))
}

fn conflict(message: impl Into<String>) -> laravel::Error {
    laravel::abort_with(StatusCode::CONFLICT, message.into())
}

fn unprocessable(message: impl Into<String>) -> laravel::Error {
    laravel::abort_with(StatusCode::UNPROCESSABLE_ENTITY, message.into())
}

#[derive(Clone)]
struct FinalCriterion {
    key: &'static str,
    label: &'static str,
    passed: bool,
    failure_class: Option<&'static str>,
    detail: Value,
    exception_reason: Option<&'static str>,
    owner_explanation: Option<String>,
}

impl FinalCriterion {
    fn pass(key: &'static str, label: &'static str, detail: Value) -> Self {
        Self {
            key,
            label,
            passed: true,
            failure_class: None,
            detail,
            exception_reason: None,
            owner_explanation: None,
        }
    }

    fn fail(
        key: &'static str,
        label: &'static str,
        failure_class: &'static str,
        detail: Value,
        exception_reason: &'static str,
        owner_explanation: impl Into<String>,
    ) -> Self {
        Self {
            key,
            label,
            passed: false,
            failure_class: Some(failure_class),
            detail,
            exception_reason: Some(exception_reason),
            owner_explanation: Some(owner_explanation.into()),
        }
    }
}

struct FinalEvaluation {
    criteria: Vec<FinalCriterion>,
    artifact_references: Value,
    evidence: Value,
}

async fn execute_final_verification(
    workspace_id: Uuid,
    batch: CutoverBatchRow,
    operation_id: Uuid,
    attempt_count: i32,
    actor_user_id: i64,
) -> laravel::Result<VerificationRunResult> {
    let evaluation = if batch.batch_kind == "final_archive" {
        evaluate_final_archive(workspace_id, &batch).await?
    } else {
        evaluate_cutover_readiness(workspace_id, &batch, operation_id).await?
    };
    write_final_verification_report(
        workspace_id,
        batch,
        operation_id,
        attempt_count,
        actor_user_id,
        evaluation,
    )
    .await
}

#[derive(db::FromRow)]
struct ArchiveArtifactRow {
    id: Uuid,
    filename: Option<String>,
    content_type: Option<String>,
    payload_sha256: String,
    metadata: Value,
    data: Option<Vec<u8>>,
}

#[derive(db::FromRow)]
struct ArchiveMemberRow {
    member_name: String,
    sheet_name: Option<String>,
    content_sha256: String,
    schema_status: String,
    inferred_object_type: String,
}

async fn load_root_source_artifact_references(workspace_id: Uuid, root_batch_id: Uuid) -> laravel::Result<Vec<Value>> {
    #[derive(db::FromRow)]
    struct Row {
        batch_id: Uuid,
        batch_kind: String,
        artifact_id: Uuid,
        payload_sha256: String,
    }
    let rows: Vec<Row> = db::query!(
        "SELECT batches.id AS batch_id, batches.batch_kind, artifacts.id AS artifact_id, artifacts.payload_sha256
         FROM migration_source_artifacts artifacts
         JOIN migration_batches batches
           ON batches.workspace_id = artifacts.workspace_id AND batches.id = artifacts.batch_id
         WHERE artifacts.workspace_id = {workspace_id}
           AND batches.root_batch_id = {root_batch_id}
           AND batches.batch_kind IN ('initial_migration', 'delta_refresh')
         ORDER BY artifacts.created_at ASC, artifacts.id ASC"
    )
    .select_as()
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            json!({
                "batch_id": row.batch_id,
                "batch_kind": row.batch_kind,
                "artifact_id": row.artifact_id,
                "payload_sha256": row.payload_sha256,
            })
        })
        .collect())
}

async fn load_acceptable_postcommit_report_reference(
    workspace_id: Uuid,
    root_batch_id: Uuid,
) -> laravel::Result<Option<Value>> {
    #[derive(db::FromRow)]
    struct Row {
        id: Uuid,
        report_sha256: String,
    }
    let rows: Vec<Row> = db::query!(
        "SELECT id, report_sha256
         FROM migration_verification_reports
         WHERE workspace_id = {workspace_id} AND batch_id = {root_batch_id} AND verification_type = 'post_commit_verification'
         ORDER BY created_at DESC, id DESC"
    )
    .select_as()
    .await?;
    for row in rows {
        let acceptable: bool =
            db::query!("SELECT migration_verification_report_row_is_acceptable({workspace_id}, {row.id})")
                .scalar()
                .await?
                .unwrap_or(false);
        if acceptable {
            return Ok(Some(json!({
                "verification_report_id": row.id,
                "report_sha256": row.report_sha256,
                "verification_type": "post_commit_verification",
            })));
        }
    }
    Ok(None)
}

async fn evaluate_final_archive(workspace_id: Uuid, batch: &CutoverBatchRow) -> laravel::Result<FinalEvaluation> {
    let mut criteria = Vec::new();
    let artifact: Option<ArchiveArtifactRow> = db::query!(
        "SELECT id, filename, content_type, payload_sha256, metadata, data
         FROM migration_source_artifacts
         WHERE workspace_id = {workspace_id} AND batch_id = {batch.id}
           AND metadata ->> 'terminal_archive' = 'true'
         ORDER BY created_at ASC, id ASC LIMIT 1"
    )
    .select_one_as()
    .await?;
    let Some(artifact) = artifact else {
        criteria.push(FinalCriterion::fail(
            "terminal_archive_artifact",
            "terminal archive artifact presence",
            "unresolved",
            json!({"artifact_present": false}),
            "final_archive_artifact_missing",
            "terminal final archive batch has no immutable source artifact",
        ));
        return Ok(FinalEvaluation {
            criteria,
            artifact_references: json!([]),
            evidence: json!({"archive_artifact": null}),
        });
    };
    let members: Vec<ArchiveMemberRow> = db::query!(
        "SELECT member_name, sheet_name, content_sha256, schema_status, inferred_object_type
         FROM migration_final_archive_members
         WHERE workspace_id = {workspace_id} AND final_archive_batch_id = {batch.id} AND artifact_id = {artifact.id}
         ORDER BY member_ordinal ASC"
    )
    .select_as()
    .await?;
    let metadata_members = artifact
        .metadata
        .get("members")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut metadata_hashes = metadata_members
        .iter()
        .filter_map(|member| member.get("content_sha256").and_then(Value::as_str))
        .collect::<Vec<_>>();
    metadata_hashes.sort_unstable();
    let mut row_hashes = members
        .iter()
        .map(|member| member.content_sha256.as_str())
        .collect::<Vec<_>>();
    row_hashes.sort_unstable();
    let inventory_exact = artifact.metadata.get("member_count").and_then(Value::as_i64) == Some(members.len() as i64)
        && metadata_hashes.len() == members.len()
        && metadata_hashes == row_hashes
        && artifact
            .metadata
            .get("canonical_snapshot_sha256")
            .and_then(Value::as_str)
            == batch_source_snapshot(workspace_id, batch.id).await?.as_deref();
    let inventory_detail = json!({
        "artifact_id": artifact.id,
        "artifact_payload_sha256": artifact.payload_sha256,
        "metadata_member_count": artifact.metadata.get("member_count").and_then(Value::as_i64),
        "member_row_count": members.len(),
        "member_hashes_exact": metadata_hashes == row_hashes,
        "external_totality": "not_claimed_hash_only_file_export",
    });
    if inventory_exact {
        criteria.push(FinalCriterion::pass(
            "archive_member_inventory_exact",
            "archive-internal member/hash completeness",
            inventory_detail,
        ));
    } else {
        criteria.push(FinalCriterion::fail(
            "archive_member_inventory_exact",
            "archive-internal member/hash completeness",
            "failed",
            inventory_detail,
            "final_archive_member_inventory_mismatch",
            "terminal archive member rows do not exactly reproduce the immutable artifact member manifest and content hashes",
        ));
    }

    let invalid_core = members
        .iter()
        .filter(|member| {
            matches!(
                member.inferred_object_type.as_str(),
                "bank_transaction" | "journal_entry"
            ) && member.schema_status != "valid"
        })
        .map(|member| {
            json!({
                "member_name": member.member_name,
                "sheet_name": member.sheet_name,
                "schema_status": member.schema_status,
                "inferred_object_type": member.inferred_object_type,
            })
        })
        .collect::<Vec<_>>();
    let covered_types = members
        .iter()
        .filter(|member| member.schema_status == "valid")
        .map(|member| member.inferred_object_type.as_str())
        .collect::<BTreeSet<_>>();
    let missing_core = ["bank_transaction", "journal_entry"]
        .into_iter()
        .filter(|object_type| !covered_types.contains(object_type))
        .collect::<Vec<_>>();
    let schema_detail = json!({
        "invalid_core_members": invalid_core,
        "missing_core_transaction_object_types": missing_core,
        "empty_member_rule": "empty members count only when their correct core schema header is validated",
    });
    if invalid_core.is_empty() && missing_core.is_empty() {
        criteria.push(FinalCriterion::pass(
            "core_member_schema_coverage",
            "core transaction member schema coverage",
            schema_detail,
        ));
    } else {
        criteria.push(FinalCriterion::fail(
            "core_member_schema_coverage",
            "core transaction member schema coverage",
            "unresolved",
            schema_detail,
            "final_archive_core_schema_unproven",
            "terminal archive lacks valid recognizable core transaction member coverage or contains malformed core schema evidence",
        ));
    }

    let Some(data) = artifact.data.clone() else {
        criteria.push(FinalCriterion::fail(
            "terminal_archive_payload",
            "terminal archive immutable payload availability",
            "unresolved",
            json!({"artifact_id": artifact.id}),
            "final_archive_payload_missing",
            "terminal archive artifact payload bytes are unavailable for deterministic verification replay",
        ));
        return Ok(FinalEvaluation {
            criteria,
            artifact_references: json!([{"artifact_id": artifact.id, "payload_sha256": artifact.payload_sha256}]),
            evidence: json!({"archive_artifact": artifact.id}),
        });
    };
    let filename = artifact
        .filename
        .clone()
        .unwrap_or_else(|| "terminal-archive".to_string());
    let parsed = match parse_qbo_export(&filename, artifact.content_type.as_deref(), &data) {
        Ok(parsed) => parsed,
        Err(error) => {
            criteria.push(FinalCriterion::fail(
                "terminal_archive_payload",
                "terminal archive deterministic parser replay",
                "failed",
                json!({"artifact_id": artifact.id, "parser_error": error}),
                "final_archive_parser_replay_failed",
                "terminal archive payload cannot be deterministically reparsed by the immutable parser evidence path",
            ));
            return Ok(FinalEvaluation {
                criteria,
                artifact_references: json!([{"artifact_id": artifact.id, "payload_sha256": artifact.payload_sha256}]),
                evidence: json!({"archive_artifact": artifact.id}),
            });
        }
    };
    let payload_hash_exact = hex::encode(Sha256::digest(&data)) == artifact.payload_sha256;
    let canonical_replay_exact = parsed.canonical_snapshot_sha256
        == artifact
            .metadata
            .get("canonical_snapshot_sha256")
            .and_then(Value::as_str)
            .unwrap_or_default();
    let payload_detail = json!({
        "artifact_id": artifact.id,
        "artifact_payload_sha256": artifact.payload_sha256,
        "payload_hash_exact": payload_hash_exact,
        "canonical_replay_exact": canonical_replay_exact,
        "canonical_snapshot_sha256": parsed.canonical_snapshot_sha256,
    });
    if payload_hash_exact && canonical_replay_exact {
        criteria.push(FinalCriterion::pass(
            "terminal_archive_payload_replay_exact",
            "terminal archive payload/canonical replay exactness",
            payload_detail,
        ));
    } else {
        criteria.push(FinalCriterion::fail(
            "terminal_archive_payload_replay_exact",
            "terminal archive payload/canonical replay exactness",
            "failed",
            payload_detail,
            "final_archive_payload_replay_mismatch",
            "terminal archive payload bytes or canonical parser replay do not reproduce the immutable artifact hashes",
        ));
    }

    if parsed.quarantined_count == 0 {
        criteria.push(FinalCriterion::pass(
            "archive_rows_not_quarantined",
            "terminal archive row parse completeness",
            json!({"quarantined_count": 0, "object_count": parsed.object_count}),
        ));
    } else {
        criteria.push(FinalCriterion::fail(
            "archive_rows_not_quarantined",
            "terminal archive row parse completeness",
            "unresolved",
            json!({"quarantined_count": parsed.quarantined_count, "object_count": parsed.object_count}),
            "final_archive_rows_quarantined",
            format!(
                "terminal archive contains {} quarantined rows/members, so archive-internal completeness cannot be proven",
                parsed.quarantined_count
            ),
        ));
    }

    let archive_keys = parsed
        .objects
        .iter()
        .map(|object| (object.object_type.clone(), object.payload_sha256.clone()))
        .collect::<BTreeSet<_>>();
    let source_keys = load_source_hash_keys(workspace_id, batch.root_batch_id).await?;
    let source_artifact_references = load_root_source_artifact_references(workspace_id, batch.root_batch_id).await?;
    let added_exact = archive_keys.difference(&source_keys).collect::<Vec<_>>();
    let missing_exact = source_keys.difference(&archive_keys).collect::<Vec<_>>();
    let added = added_exact.iter().take(20).collect::<Vec<_>>();
    let missing = missing_exact.iter().take(20).collect::<Vec<_>>();
    let added_count = added_exact.len();
    let missing_count = missing_exact.len();
    let mismatch = added_count != 0 || missing_count != 0;
    let mismatch_fingerprint = dependency_input_sha256(&json!({
        "archive_object_hashes": archive_keys,
        "migration_evidence_object_hashes": source_keys,
        "added_in_terminal_archive": added_exact,
        "missing_from_terminal_archive": missing_exact,
        "semantics": "degraded_hash_only_object_payload_set_v1",
    }));
    let open_mismatch_exceptions: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_exceptions
         WHERE workspace_id = {workspace_id}
           AND batch_id = {batch.id}
           AND reason_code = 'final_archive_hash_set_mismatch'
           AND severity = 'critical'
           AND status IN ('open', 'acknowledged')"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    let exact_closed_mismatch_exceptions: i64 = db::query!(
        "SELECT COUNT(*)::bigint
         FROM migration_exceptions exceptions
         JOIN migration_control_totals controls
           ON controls.workspace_id = exceptions.workspace_id AND controls.id = exceptions.control_total_id
         WHERE exceptions.workspace_id = {workspace_id}
           AND exceptions.batch_id = {batch.id}
           AND exceptions.reason_code = 'final_archive_hash_set_mismatch'
           AND exceptions.severity = 'critical'
           AND exceptions.status IN ('resolved', 'accepted')
           AND controls.tolerance_policy_json #>> '{{detail,exact_mismatch_fingerprint}}' = {mismatch_fingerprint}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    let hash_detail = json!({
        "comparison_semantics": "degraded hash-only object payload set comparison; absence is not a tombstone and identical rows are indistinguishable",
        "archive_object_hash_count": archive_keys.len(),
        "migration_evidence_object_hash_count": source_keys.len(),
        "added_in_terminal_archive_count": added_count,
        "missing_from_terminal_archive_count": missing_count,
        "added_examples": added,
        "missing_examples": missing,
        "exact_mismatch_fingerprint": mismatch_fingerprint,
        "open_mismatch_exception_count": open_mismatch_exceptions,
        "exact_closed_mismatch_exception_count": exact_closed_mismatch_exceptions,
    });
    if !mismatch {
        criteria.push(FinalCriterion::pass(
            "terminal_archive_hash_comparison",
            "terminal archive hash-only object comparison",
            hash_detail,
        ));
    } else if open_mismatch_exceptions == 0 && exact_closed_mismatch_exceptions > 0 {
        criteria.push(FinalCriterion::pass(
            "terminal_archive_hash_comparison",
            "terminal archive hash-only object comparison with exact accepted/resolved differences",
            hash_detail,
        ));
    } else {
        criteria.push(FinalCriterion::fail(
            "terminal_archive_hash_comparison",
            "terminal archive hash-only object comparison",
            "failed",
            hash_detail,
            "final_archive_hash_set_mismatch",
            format!(
                "terminal archive object payload hash set differs from immutable migration evidence ({added_count} added, {missing_count} missing under degraded hash-only semantics)"
            ),
        ));
    }

    Ok(FinalEvaluation {
        criteria,
        artifact_references: json!([{
            "artifact_id": artifact.id,
            "payload_sha256": artifact.payload_sha256,
            "terminal_archive": true,
        }, {
            "migration_source_artifacts": source_artifact_references,
        }]),
        evidence: json!({
            "archive_artifact_id": artifact.id,
            "archive_payload_sha256": artifact.payload_sha256,
            "canonical_snapshot_sha256": parsed.canonical_snapshot_sha256,
            "object_count": parsed.object_count,
            "member_count": parsed.member_count,
            "migration_source_artifact_count": source_artifact_references.len(),
        }),
    })
}

async fn batch_source_snapshot(workspace_id: Uuid, batch_id: Uuid) -> laravel::Result<Option<String>> {
    db::query!(
        "SELECT source_snapshot_sha256 FROM migration_batches WHERE workspace_id = {workspace_id} AND id = {batch_id}"
    )
    .scalar()
    .await
}

async fn load_source_hash_keys(workspace_id: Uuid, root_batch_id: Uuid) -> laravel::Result<BTreeSet<(String, String)>> {
    #[derive(db::FromRow)]
    struct Row {
        source_object_type: String,
        payload_sha256: String,
    }
    let rows: Vec<Row> = db::query!(
        "SELECT DISTINCT objects.source_object_type, objects.payload_sha256
         FROM migration_objects objects
         JOIN migration_batches batches
           ON batches.workspace_id = objects.workspace_id AND batches.id = objects.batch_id
         WHERE objects.workspace_id = {workspace_id}
           AND batches.root_batch_id = {root_batch_id}
           AND batches.batch_kind IN ('initial_migration', 'delta_refresh')"
    )
    .select_as()
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| (row.source_object_type, row.payload_sha256))
        .collect())
}

#[derive(db::FromRow, Clone)]
struct ComparisonGateRow {
    id: Uuid,
    canonical_comparison_sha256: String,
    comparison_period_start: Date,
    comparison_period_end: Date,
    financial_account_id: Option<Uuid>,
    drift_classification: String,
    canonical_deltas_json: Value,
    full_calendar_month: bool,
    seven_day_window: bool,
    started_during_shadow_epoch: bool,
    period_elapsed: bool,
    recorded_after_period_end: bool,
    export_uploaded_after_period_end: bool,
}

#[derive(db::FromRow)]
struct ShadowEpochClockRow {
    workspace_timezone: String,
    activation_local_date: Option<Date>,
    today_local_date: Date,
}

/// Later files are only compared with the books; their rows are never booked. This counts the journal lines and bank
/// transactions in them that the initial files do not have. Later files repeat each other, so a row counts once. The
/// last file of a period replaces the earlier ones.
async fn count_later_rows_not_in_books(workspace_id: Uuid, root_batch_id: Uuid) -> laravel::Result<i64> {
    let archived_only = archived_rows_after_cutoff(workspace_id, root_batch_id)
        .await?
        .iter()
        .map(Uuid::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let count: Option<i64> = db::query!(
        "WITH later_files AS (
             SELECT DISTINCT ON (batches.operation_window_start, batches.operation_window_end) batches.id
             FROM migration_batches batches
             LEFT JOIN migration_source_artifacts artifacts
               ON artifacts.workspace_id = batches.workspace_id AND artifacts.batch_id = batches.id
             LEFT JOIN migration_parallel_run_comparisons comparisons
               ON comparisons.workspace_id = artifacts.workspace_id
              AND comparisons.quickbooks_snapshot_artifact_id = artifacts.id
             WHERE batches.workspace_id = {workspace_id}
               AND batches.root_batch_id = {root_batch_id}
               AND batches.batch_kind = 'delta_refresh'
             ORDER BY batches.operation_window_start, batches.operation_window_end, batches.created_at DESC,
                      comparisons.comparison_sequence DESC NULLS LAST, batches.id DESC
         ),
         rows_per_file AS (
             SELECT objects.source_object_type, objects.object_dedupe_sha256, COUNT(*) AS row_count
             FROM migration_objects objects
             JOIN later_files ON later_files.id = objects.batch_id
             WHERE objects.workspace_id = {workspace_id}
               AND objects.source_object_type IN ('journal_entry', 'bank_transaction')
             GROUP BY objects.batch_id, objects.source_object_type, objects.object_dedupe_sha256
         ),
         later_rows AS (
             SELECT source_object_type, object_dedupe_sha256, MAX(row_count) AS row_count
             FROM rows_per_file
             GROUP BY source_object_type, object_dedupe_sha256
         ),
         initial_rows AS (
             SELECT objects.source_object_type, objects.object_dedupe_sha256, COUNT(*) AS row_count
             FROM migration_objects objects
             JOIN migration_object_states states
               ON states.workspace_id = objects.workspace_id
              AND states.object_identity_id = objects.object_identity_id
             WHERE objects.workspace_id = {workspace_id} AND objects.batch_id = {root_batch_id}
               AND states.disposition IN ('committed', 'lossy_journal_only')
               AND NOT objects.id = ANY(string_to_array({archived_only}, ',')::uuid[])
             GROUP BY objects.source_object_type, objects.object_dedupe_sha256
         )
         SELECT SUM(GREATEST(later_rows.row_count - COALESCE(initial_rows.row_count, 0), 0))::bigint
         FROM later_rows
         LEFT JOIN initial_rows USING (source_object_type, object_dedupe_sha256)"
    )
    .scalar()
    .await?
    .flatten();
    Ok(count.unwrap_or(0))
}

/// The opening balance contains the archived rows up to the cutoff date. The later ones are not in Books at all.
async fn archived_rows_after_cutoff(workspace_id: Uuid, root_batch_id: Uuid) -> laravel::Result<Vec<Uuid>> {
    #[derive(db::FromRow)]
    struct Row {
        id: Uuid,
        source_object_type: String,
        canonical_payload_json: Value,
    }
    let root = load_cutover_batch(workspace_id, root_batch_id).await?;
    let rows: Vec<Row> = db::query!(
        "SELECT objects.id, objects.source_object_type, objects.canonical_payload_json
         FROM migration_objects objects
         JOIN migration_object_states states
           ON states.workspace_id = objects.workspace_id
          AND states.object_identity_id = objects.object_identity_id
         WHERE objects.workspace_id = {workspace_id} AND objects.batch_id = {root_batch_id}
           AND objects.source_object_type IN ('journal_entry', 'bank_transaction')
           AND states.disposition = 'lossy_journal_only'"
    )
    .select_as()
    .await?;
    Ok(rows
        .into_iter()
        .filter(|row| {
            let contained = if row.source_object_type == "journal_entry" {
                journal_date(&row.canonical_payload_json).is_some_and(|date| date <= root.cutoff_date)
            } else {
                in_opening_balance(&root.migration_mode, root.cutoff_date, &row.canonical_payload_json).unwrap_or(false)
            };
            !contained
        })
        .map(|row| row.id)
        .collect())
}

fn later_rows_explanation(count: i64) -> String {
    let rows = if count == 1 {
        "1 row of the later QuickBooks files is".to_string()
    } else {
        format!("{count} rows of the later QuickBooks files are")
    };
    format!(
        "{rows} not in Books. Books cannot yet take over rows that were entered in QuickBooks after the import. Until it can, QuickBooks stays the official record."
    )
}

async fn evaluate_cutover_readiness(
    workspace_id: Uuid,
    batch: &CutoverBatchRow,
    operation_id: Uuid,
) -> laravel::Result<FinalEvaluation> {
    let mut criteria = Vec::new();
    let state = load_state_for_update(workspace_id).await?;
    let authority_exact = state.current_authoritative_system == "quickbooks_online"
        && state.migration_interaction_mode == "cutover_frozen"
        && state.parallel_run_write_policy.as_deref() == Some("hard_read_only")
        && state.active_cutover_candidate_batch_id == Some(batch.root_batch_id)
        && state.cutover_batch_id == Some(batch.id);
    let authority_detail = json!({
        "current_authoritative_system": state.current_authoritative_system,
        "migration_interaction_mode": state.migration_interaction_mode,
        "parallel_run_write_policy": state.parallel_run_write_policy,
        "active_cutover_candidate_batch_id": state.active_cutover_candidate_batch_id,
        "cutover_batch_id": state.cutover_batch_id,
    });
    if authority_exact {
        criteria.push(FinalCriterion::pass(
            "cutover_freeze_authority",
            "exact pre-flip authority freeze",
            authority_detail,
        ));
    } else {
        criteria.push(FinalCriterion::fail(
            "cutover_freeze_authority",
            "exact pre-flip authority freeze",
            "failed",
            authority_detail,
            "cutover_authority_state_inexact",
            "workspace is not in the exact QuickBooks-authoritative cutover_frozen hard-read-only state for this cutover batch",
        ));
    }

    let later_rows = count_later_rows_not_in_books(workspace_id, batch.root_batch_id).await?;
    let later_rows_detail = json!({"rows_not_in_books": later_rows});
    if later_rows == 0 {
        criteria.push(FinalCriterion::pass(
            "later_rows_in_books",
            "rows of the later QuickBooks files in Books",
            later_rows_detail,
        ));
    } else {
        criteria.push(FinalCriterion::fail(
            "later_rows_in_books",
            "rows of the later QuickBooks files in Books",
            "failed",
            later_rows_detail,
            "cutover_later_rows_not_in_books",
            later_rows_explanation(later_rows),
        ));
    }

    let final_archive_id = state.final_archive_batch_id;
    let mut final_archive_exact = false;
    let mut archive_detail = json!({"final_archive_batch_id": final_archive_id});
    if let Some(archive_id) = final_archive_id {
        let archive = load_cutover_batch(workspace_id, archive_id).await.ok();
        let acceptable: bool = db::query!(
            "SELECT migration_verification_report_is_acceptable({workspace_id}, {archive_id}, 'final_cutover_verification')"
        )
        .scalar()
        .await?
        .unwrap_or(false);
        final_archive_exact = archive.as_ref().is_some_and(|archive| {
            archive.batch_kind == "final_archive"
                && archive.root_batch_id == batch.root_batch_id
                && archive.status == "verified"
        }) && acceptable;
        archive_detail = json!({
            "final_archive_batch_id": archive_id,
            "status": archive.as_ref().map(|archive| archive.status.as_str()),
            "root_batch_id": archive.as_ref().map(|archive| archive.root_batch_id),
            "acceptable_final_archive_verification": acceptable,
        });
    }
    if final_archive_exact {
        criteria.push(FinalCriterion::pass(
            "final_archive_verified",
            "verified terminal archive evidence",
            archive_detail,
        ));
    } else {
        criteria.push(FinalCriterion::fail(
            "final_archive_verified",
            "verified terminal archive evidence",
            "unresolved",
            archive_detail,
            "cutover_final_archive_not_verified",
            "cutover readiness requires a verified terminal final-archive batch with acceptable final-cutover verification evidence",
        ));
    }

    for (key, attestation_type, label, explanation) in [
        (
            "terminal_inventory_owner_attestation",
            "terminal_inventory_owner",
            "owner terminal-inventory attestation",
            "owner has not attested that the exact terminal archive hashes represent everything QuickBooks offered; external totality is never claimed",
        ),
        (
            "archive_restore_runbook_attestation",
            "archive_restore_runbook",
            "archive-and-restore runbook attestation",
            "Q8 requires an exact owner/accountant archive-and-restore runbook attestation before cutover",
        ),
        (
            "cutoff_no_quickbooks_writes_attestation",
            "cutoff_no_quickbooks_writes",
            "cutoff no-further-QuickBooks-writes acknowledgment",
            "cutover requires owner/accountant cutoff acknowledgment binding exact batch and report evidence",
        ),
        (
            "tax_bir_currency_signoff",
            "tax_bir_currency_signoff",
            "tax/BIR/currency signoff",
            "Q6 requires explicit owner/accountant signoff for tax, BIR, and currency treatment",
        ),
        (
            "bank_reconciliation_report_only_signoff",
            "bank_reconciliation_report_only_signoff",
            "bank/reconciliation report-only limitation signoff",
            "Q5 requires explicit acknowledgment that historical reconciliation evidence is report-only/not-applicable and no matches were fabricated",
        ),
    ] {
        let scope_batch =
            if attestation_type == "terminal_inventory_owner" || attestation_type == "archive_restore_runbook" {
                final_archive_id
            } else {
                Some(batch.id)
            };
        let require_report = !matches!(attestation_type, "terminal_inventory_owner" | "archive_restore_runbook");
        let counts = if let (Some(scope_batch), Some(archive_id)) = (scope_batch, final_archive_id) {
            signoff_scope_counts(
                workspace_id,
                scope_batch,
                batch.root_batch_id,
                archive_id,
                attestation_type,
                require_report,
            )
            .await?
        } else {
            SignoffScopeCounts {
                historical_count: 0,
                exact_scope_count: 0,
            }
        };
        let required_exact_scope = if let Some(archive_id) = final_archive_id {
            load_current_archive_signoff_requirements(workspace_id, archive_id).await?
        } else {
            json!({"final_archive_batch_id": null})
        };
        let detail = json!({
            "attestation_type": attestation_type,
            "scope_batch_id": scope_batch,
            "attestation_count": counts.exact_scope_count,
            "exact_scope_attestation_count": counts.exact_scope_count,
            "historical_attestation_count": counts.historical_count,
            "stale_or_misbound_attestation_count": counts.historical_count - counts.exact_scope_count,
            "required_exact_scope": required_exact_scope,
        });
        if counts.exact_scope_count > 0 {
            criteria.push(FinalCriterion::pass(key, label, detail));
        } else {
            criteria.push(FinalCriterion::fail(
                key,
                label,
                "unresolved",
                detail,
                "cutover_required_attestation_missing",
                explanation,
            ));
        }
    }

    let q4 = evaluate_q4_proof(workspace_id, batch.root_batch_id, state.comparison_epoch).await?;
    let q4_detail = q4.detail.clone();
    if q4.passed {
        criteria.push(FinalCriterion::pass(
            "q4_parallel_proof",
            "Q4 weekly/monthly parallel-run proof",
            q4.detail,
        ));
    } else {
        criteria.push(FinalCriterion::fail(
            "q4_parallel_proof",
            "Q4 weekly/monthly parallel-run proof",
            "unresolved",
            q4.detail,
            "cutover_q4_parallel_proof_incomplete",
            "cutover requires at least four non-overlapping complete 7-day comparison windows plus one complete full-calendar-month close, with all drift resolved or exact-evidence accepted",
        ));
    }

    let open_critical = count_critical_cutover_blockers(workspace_id, batch.root_batch_id).await?;
    let exception_detail = json!({
        "open_or_acknowledged_critical_exception_count": open_critical,
        "acknowledgment_semantics": "acknowledged is visibility only and never cutover-satisfying",
    });
    if open_critical == 0 {
        criteria.push(FinalCriterion::pass(
            "critical_exceptions_closed",
            "critical exception closure",
            exception_detail,
        ));
    } else {
        criteria.push(FinalCriterion::fail(
            "critical_exceptions_closed",
            "critical exception closure",
            "unresolved",
            exception_detail,
            "cutover_critical_exceptions_open",
            format!("{open_critical} critical migration exceptions remain open or merely acknowledged"),
        ));
    }

    let incomplete_operations: i64 = db::query!(
        "SELECT COUNT(*)::bigint
         FROM migration_operations operations
         JOIN migration_batches batches
           ON batches.workspace_id = operations.workspace_id AND batches.id = operations.batch_id
         WHERE operations.workspace_id = {workspace_id}
           AND batches.root_batch_id = {batch.root_batch_id}
           AND operations.status IN ('pending', 'running')
           AND operations.id <> {operation_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    let operations_detail = json!({"incomplete_operation_count": incomplete_operations});
    if incomplete_operations == 0 {
        criteria.push(FinalCriterion::pass(
            "no_background_operations",
            "no background migration operations",
            operations_detail,
        ));
    } else {
        criteria.push(FinalCriterion::fail(
            "no_background_operations",
            "no background migration operations",
            "unresolved",
            operations_detail,
            "cutover_background_operations_running",
            format!("{incomplete_operations} migration operations are still pending or running in the root chain"),
        ));
    }

    let chain_blockers: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_batches
         WHERE workspace_id = {workspace_id}
           AND root_batch_id = {batch.root_batch_id}
           AND (
               status IN ('remediation_required', 'remediating')
               OR (status IN ('failed', 'quarantined', 'cancelled') AND COALESCE(terminal_chain_effect, 'blocking_unresolved') = 'blocking_unresolved')
           )"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    let chain_detail = json!({"blocking_terminal_or_remediating_batch_count": chain_blockers});
    if chain_blockers == 0 {
        criteria.push(FinalCriterion::pass(
            "terminal_chain_clear",
            "terminal chain effects clear",
            chain_detail,
        ));
    } else {
        criteria.push(FinalCriterion::fail(
            "terminal_chain_clear",
            "terminal chain effects clear",
            "unresolved",
            chain_detail,
            "cutover_terminal_chain_blocked",
            format!("{chain_blockers} blocking terminal or unremediated remediation batches remain in the root chain"),
        ));
    }

    let unverified_commit_batches: i64 = db::query!(
        "SELECT COUNT(*)::bigint
         FROM migration_batches batches
         WHERE batches.workspace_id = {workspace_id}
           AND batches.root_batch_id = {batch.root_batch_id}
           AND batches.batch_kind IN ('initial_migration', 'corrective_remediation')
           AND batches.status NOT IN ('failed', 'quarantined', 'cancelled')
           AND NOT migration_verification_report_is_acceptable({workspace_id}, batches.id, 'post_commit_verification')"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    let committed_batches_detail = json!({
        "unverified_initial_or_corrective_batch_count": unverified_commit_batches,
        "accepted_results": ["passed", "passed_with_remediation", "accepted documented_difference"],
    });
    if unverified_commit_batches == 0 {
        criteria.push(FinalCriterion::pass(
            "committed_batches_verified",
            "all production-committing migration batches verified",
            committed_batches_detail,
        ));
    } else {
        criteria.push(FinalCriterion::fail(
            "committed_batches_verified",
            "all production-committing migration batches verified",
            "unresolved",
            committed_batches_detail,
            "cutover_committed_batch_verification_incomplete",
            format!("{unverified_commit_batches} production-committing migration batches lack acceptable post-commit verification"),
        ));
    }

    let postcommit_acceptable: bool = db::query!(
        "SELECT migration_verification_report_is_acceptable({workspace_id}, {batch.root_batch_id}, 'post_commit_verification')"
    )
    .scalar()
    .await?
    .unwrap_or(false);
    let verification_detail = json!({"acceptable_root_post_commit_verification": postcommit_acceptable});
    if postcommit_acceptable {
        criteria.push(FinalCriterion::pass(
            "root_postcommit_verification",
            "root post-commit verification acceptable",
            verification_detail,
        ));
    } else {
        criteria.push(FinalCriterion::fail(
            "root_postcommit_verification",
            "root post-commit verification acceptable",
            "unresolved",
            verification_detail,
            "cutover_root_postcommit_unacceptable",
            "cutover requires acceptable root post-commit verification evidence",
        ));
    }

    let postcommit_report_reference =
        load_acceptable_postcommit_report_reference(workspace_id, batch.root_batch_id).await?;
    let source_artifact_references = load_root_source_artifact_references(workspace_id, batch.root_batch_id).await?;
    let artifact_references = json!({
        "final_archive_batch_id": final_archive_id,
        "comparison_evidence": q4.comparison_references,
        "postcommit_report": postcommit_report_reference,
        "migration_source_artifacts": source_artifact_references,
    });
    Ok(FinalEvaluation {
        criteria,
        artifact_references: json!([artifact_references]),
        evidence: json!({
            "final_archive_batch_id": final_archive_id,
            "q4_proof": q4_detail,
            "postcommit_report": postcommit_report_reference,
            "migration_source_artifact_count": source_artifact_references.len(),
            "supersedes": "PR27 evidence-only verify_final_cutover; this verifier evaluates gates and transitions lifecycle",
        }),
    })
}

async fn validate_current_archive_signoff_scope(
    workspace_id: Uuid,
    cutover_batch_id: Uuid,
    root_batch_id: Uuid,
    current_archive_batch_id: Uuid,
) -> laravel::Result<()> {
    for (attestation_type, scope_batch_id, require_report) in [
        ("terminal_inventory_owner", current_archive_batch_id, false),
        ("archive_restore_runbook", current_archive_batch_id, false),
        ("cutoff_no_quickbooks_writes", cutover_batch_id, true),
        ("tax_bir_currency_signoff", cutover_batch_id, true),
        ("bank_reconciliation_report_only_signoff", cutover_batch_id, true),
    ] {
        let counts = signoff_scope_counts(
            workspace_id,
            scope_batch_id,
            root_batch_id,
            current_archive_batch_id,
            attestation_type,
            require_report,
        )
        .await?;
        if counts.exact_scope_count == 0 {
            return Err(conflict(format!(
                "cutover commit requires fresh {attestation_type} evidence exactly bound to the current terminal archive"
            )));
        }
    }
    Ok(())
}

#[derive(db::FromRow)]
struct SignoffScopeCounts {
    historical_count: i64,
    exact_scope_count: i64,
}

async fn signoff_scope_counts(
    workspace_id: Uuid,
    scope_batch_id: Uuid,
    root_batch_id: Uuid,
    current_archive_batch_id: Uuid,
    attestation_type: &str,
    require_report: bool,
) -> laravel::Result<SignoffScopeCounts> {
    db::query!(
        "SELECT COUNT(*)::bigint AS historical_count,
                (COUNT(*) FILTER (
                    WHERE artifacts.id IS NOT NULL
                      AND artifact_batches.id IS NOT NULL
                      AND ({require_report} = false OR reports.id IS NOT NULL)
                      AND (
                          {attestation_type} != 'cutoff_no_quickbooks_writes'
                          OR jsonb_typeof(attestations.evidence_json -> 'cutoff_at') = 'string'
                          OR jsonb_typeof(attestations.evidence_json -> 'cutoff_date') = 'string'
                      )
                ))::bigint AS exact_scope_count
         FROM migration_cutover_attestations attestations
         LEFT JOIN migration_source_artifacts artifacts
           ON artifacts.workspace_id = attestations.workspace_id
          AND artifacts.id = attestations.bound_artifact_id
          AND artifacts.batch_id = {current_archive_batch_id}
          AND COALESCE((artifacts.metadata ->> 'terminal_archive') = 'true', false)
          AND attestations.evidence_json ->> 'archive_payload_sha256' = artifacts.payload_sha256
         LEFT JOIN migration_batches artifact_batches
           ON artifact_batches.workspace_id = attestations.workspace_id
          AND artifact_batches.id = artifacts.batch_id
          AND artifact_batches.batch_kind = 'final_archive'
          AND artifact_batches.status = 'verified'
          AND artifact_batches.root_batch_id = {root_batch_id}
         LEFT JOIN migration_verification_reports reports
           ON reports.workspace_id = attestations.workspace_id
          AND reports.id = attestations.bound_verification_report_id
          AND reports.batch_id = {current_archive_batch_id}
          AND reports.verification_type = 'final_cutover_verification'
          AND reports.overall_result = 'passed'
          AND migration_verification_report_row_is_acceptable(reports.workspace_id, reports.id)
         WHERE attestations.workspace_id = {workspace_id}
           AND attestations.batch_id = {scope_batch_id}
           AND attestations.attestation_type = {attestation_type}"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("signoff scope count query returned no row"))
}

async fn load_current_archive_signoff_requirements(workspace_id: Uuid, archive_id: Uuid) -> laravel::Result<Value> {
    #[derive(db::FromRow)]
    struct RequiredArtifactRow {
        id: Uuid,
        payload_sha256: String,
    }
    let artifact: Option<RequiredArtifactRow> = db::query!(
        "SELECT id, payload_sha256
         FROM migration_source_artifacts
         WHERE workspace_id = {workspace_id} AND batch_id = {archive_id}
           AND COALESCE((metadata ->> 'terminal_archive') = 'true', false)
         ORDER BY created_at ASC, id ASC LIMIT 1"
    )
    .select_one_as()
    .await?;

    #[derive(db::FromRow)]
    struct RequiredReportRow {
        id: Uuid,
        report_sha256: String,
    }
    let report: Option<RequiredReportRow> = db::query!(
        "SELECT id, report_sha256
         FROM migration_verification_reports
         WHERE workspace_id = {workspace_id} AND batch_id = {archive_id}
           AND verification_type = 'final_cutover_verification'
           AND overall_result = 'passed'
         ORDER BY verification_sequence DESC, id DESC LIMIT 1"
    )
    .select_one_as()
    .await?;

    Ok(json!({
        "final_archive_batch_id": archive_id,
        "bound_artifact_id": artifact.as_ref().map(|artifact| artifact.id),
        "archive_payload_sha256": artifact.as_ref().map(|artifact| artifact.payload_sha256.as_str()),
        "bound_verification_report_id": report.as_ref().map(|report| report.id),
        "verification_report_sha256": report.as_ref().map(|report| report.report_sha256.as_str()),
        "required_binding": "current terminal archive artifact payload hash plus the exact passed final-cutover verification report for cutover-scoped signoffs",
    }))
}

struct Q4Evaluation {
    passed: bool,
    detail: Value,
    comparison_references: Vec<Value>,
}

async fn evaluate_q4_proof(workspace_id: Uuid, root_batch_id: Uuid, epoch: i64) -> laravel::Result<Q4Evaluation> {
    evaluate_q4_proof_inner(workspace_id, root_batch_id, epoch, true).await
}

async fn evaluate_q4_preflight_shape(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    epoch: i64,
) -> laravel::Result<Q4Evaluation> {
    evaluate_q4_proof_inner(workspace_id, root_batch_id, epoch, false).await
}

async fn evaluate_q4_proof_inner(
    workspace_id: Uuid,
    root_batch_id: Uuid,
    epoch: i64,
    require_drift_closed: bool,
) -> laravel::Result<Q4Evaluation> {
    let clock: ShadowEpochClockRow = db::query!(
        "SELECT COALESCE(NULLIF(ws.timezone, ''), 'UTC') AS workspace_timezone,
                (
                    SELECT (events.created_at AT TIME ZONE COALESCE(NULLIF(ws.timezone, ''), 'UTC'))::date
                    FROM workspace_migration_state_events events
                    WHERE events.workspace_id = ws.id
                      AND events.comparison_epoch = {epoch}
                      AND events.next_interaction_mode = 'quickbooks_authoritative_shadow'
                      AND events.next_write_policy = 'hard_read_only'
                    ORDER BY events.created_at ASC, events.id ASC
                    LIMIT 1
                ) AS activation_local_date,
                (now() AT TIME ZONE COALESCE(NULLIF(ws.timezone, ''), 'UTC'))::date AS today_local_date
         FROM workspaces ws
         WHERE ws.id = {workspace_id}"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::abort_with(StatusCode::NOT_FOUND, "workspace not found"))?;

    let ws_tz = clock.workspace_timezone.clone();
    let activation_local_date = clock.activation_local_date;
    let today_local_date = clock.today_local_date;

    let rows: Vec<ComparisonGateRow> = db::query!(
        "SELECT comparisons.id, comparisons.canonical_comparison_sha256, comparisons.comparison_period_start, comparisons.comparison_period_end, comparisons.financial_account_id, comparisons.drift_classification, comparisons.canonical_deltas_json,
                (comparisons.comparison_period_start = date_trunc('month', comparisons.comparison_period_start)::date
                 AND comparisons.comparison_period_end = (date_trunc('month', comparisons.comparison_period_start)::date + interval '1 month -1 day')::date) AS full_calendar_month,
                ((comparisons.comparison_period_end - comparisons.comparison_period_start) = 6) AS seven_day_window,
                ({activation_local_date}::date IS NOT NULL
                 AND comparisons.comparison_period_start >= {activation_local_date}::date) AS started_during_shadow_epoch,
                (comparisons.comparison_period_end < {today_local_date}::date) AS period_elapsed,
                (comparisons.created_at >= ((comparisons.comparison_period_end + 1)::timestamp AT TIME ZONE {ws_tz})) AS recorded_after_period_end,
                (qb_artifact.created_at >= ((comparisons.comparison_period_end + 1)::timestamp AT TIME ZONE {ws_tz})
                 AND delta_batch.created_at >= ((comparisons.comparison_period_end + 1)::timestamp AT TIME ZONE {ws_tz})) AS export_uploaded_after_period_end
         FROM migration_parallel_run_comparisons comparisons
         JOIN migration_source_artifacts qb_artifact
           ON qb_artifact.workspace_id = comparisons.workspace_id
          AND qb_artifact.id = comparisons.quickbooks_snapshot_artifact_id
         JOIN migration_batches delta_batch
           ON delta_batch.workspace_id = qb_artifact.workspace_id
          AND delta_batch.id = qb_artifact.batch_id
         WHERE comparisons.workspace_id = {workspace_id}
           AND comparisons.root_batch_id = {root_batch_id}
           AND comparisons.comparison_epoch = {epoch}
           AND comparisons.parallel_run_write_policy = 'hard_read_only'
           AND NOT EXISTS (
               SELECT 1
               FROM migration_parallel_run_comparisons newer
               WHERE newer.workspace_id = comparisons.workspace_id
                 AND newer.root_batch_id = comparisons.root_batch_id
                 AND newer.comparison_epoch = comparisons.comparison_epoch
                 AND newer.comparison_period_start = comparisons.comparison_period_start
                 AND newer.comparison_period_end = comparisons.comparison_period_end
                 AND newer.currency_code = comparisons.currency_code
                 AND newer.financial_account_id IS NOT DISTINCT FROM comparisons.financial_account_id
                 AND newer.parallel_run_write_policy = comparisons.parallel_run_write_policy
                 AND newer.comparison_sequence > comparisons.comparison_sequence
           )
         ORDER BY comparison_period_start ASC, comparison_period_end ASC, id ASC"
    )
    .select_as()
    .await?;
    let mut weekly_candidates = Vec::new();
    let mut monthly_candidates = Vec::new();
    let mut rejected = Vec::new();
    let mut unclosable_latest_count = 0_i64;
    for row in rows {
        let coverage_complete = row
            .canonical_deltas_json
            .pointer("/coverage_completeness/object_families/complete")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            && row
                .canonical_deltas_json
                .pointer("/coverage_completeness/watermark/complete")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        let drift_closed = comparison_drift_closed(workspace_id, row.id, &row.drift_classification).await?;
        let unclosable_before_freeze =
            comparison_unclosable_before_freeze(workspace_id, row.id, &row.drift_classification).await?;
        if unclosable_before_freeze {
            unclosable_latest_count += 1;
        }
        if row.financial_account_id.is_some() {
            continue;
        }
        let elapsed_during_shadow = row.started_during_shadow_epoch
            && row.period_elapsed
            && row.recorded_after_period_end
            && row.export_uploaded_after_period_end;
        let eligible = coverage_complete
            && elapsed_during_shadow
            && if require_drift_closed {
                drift_closed
            } else {
                !unclosable_before_freeze
            };
        let detail = json!({
            "comparison_id": row.id,
            "period_start": row.comparison_period_start.to_string(),
            "period_end": row.comparison_period_end.to_string(),
            "coverage_complete": coverage_complete,
            "started_during_shadow_epoch": row.started_during_shadow_epoch,
            "period_elapsed": row.period_elapsed,
            "recorded_after_period_end": row.recorded_after_period_end,
            "export_uploaded_after_period_end": row.export_uploaded_after_period_end,
            "elapsed_during_shadow": elapsed_during_shadow,
            "drift_classification": row.drift_classification,
            "drift_closed": drift_closed,
            "unclosable_before_freeze": unclosable_before_freeze,
            "full_calendar_month": row.full_calendar_month,
            "seven_day_window": row.seven_day_window,
        });
        if eligible && row.seven_day_window {
            weekly_candidates.push(row);
        } else if eligible && row.full_calendar_month {
            monthly_candidates.push(row);
        } else {
            rejected.push(detail);
        }
    }
    weekly_candidates.sort_by_key(|row| (row.comparison_period_start, row.comparison_period_end, row.id));
    let mut selected_weekly = Vec::new();
    for start_index in 0..weekly_candidates.len() {
        let mut chain = vec![weekly_candidates[start_index].id];
        let mut end = weekly_candidates[start_index].comparison_period_end;
        loop {
            let expected_start = next_day(end);
            let Some(next) = weekly_candidates
                .iter()
                .find(|candidate| candidate.comparison_period_start == expected_start)
            else {
                break;
            };
            chain.push(next.id);
            end = next.comparison_period_end;
        }
        if chain.len() > selected_weekly.len() {
            selected_weekly = chain;
        }
    }
    let monthly_selected = monthly_candidates.first().map(|row| row.id);
    let passed = selected_weekly.len() >= 4
        && monthly_selected.is_some()
        && (require_drift_closed || unclosable_latest_count == 0);
    let comparison_references = selected_weekly
        .iter()
        .chain(monthly_selected.iter())
        .map(|id| {
            let row = weekly_candidates
                .iter()
                .chain(monthly_candidates.iter())
                .find(|row| row.id == *id);
            json!({
                "comparison_id": id,
                "canonical_comparison_sha256": row.map(|row| row.canonical_comparison_sha256.as_str()),
            })
        })
        .collect::<Vec<_>>();
    Ok(Q4Evaluation {
        passed,
        comparison_references,
        detail: json!({
            "workspace_timezone": clock.workspace_timezone,
            "activation_local_date": activation_local_date.map(|date| date.to_string()),
            "today_local_date": today_local_date.to_string(),
            "required_weekly_contiguous_non_overlapping_count": 4,
            "qualifying_non_overlapping_weekly_count": selected_weekly.len(),
            "selected_weekly_comparison_ids": selected_weekly,
            "full_calendar_month_comparison_id": monthly_selected,
            "rejected_or_incomplete_comparison_count": rejected.len(),
            "unclosable_latest_comparison_count": unclosable_latest_count,
            "rejected_or_incomplete_examples": rejected.into_iter().take(20).collect::<Vec<_>>(),
            "semantics": "immutable comparisons only; scope names are never trusted; complete object-family and watermark coverage required; each qualifying weekly/monthly window must begin on or after the shadow-epoch activation date in workspace timezone, fully elapse before the workspace local server date, and be recorded after the period ends; only the deterministically latest comparison per exact scope/window can satisfy candidacy; prefreeze rejects latest unresolved or acceptance-ineligible evidence because the irreversible freeze cannot recover it",
        }),
    })
}

fn next_day(date: Date) -> Date {
    if date.day() < date.days_in_month() {
        Date::new(date.year(), date.month(), date.day() + 1).expect("valid next calendar day")
    } else if date.month() < 12 {
        Date::new(date.year(), date.month() + 1, 1).expect("valid next calendar month")
    } else {
        Date::new(date.year() + 1, 1, 1).expect("valid next calendar year")
    }
}

async fn comparison_unclosable_before_freeze(
    workspace_id: Uuid,
    comparison_id: Uuid,
    drift: &str,
) -> laravel::Result<bool> {
    if drift == "none" {
        return Ok(false);
    }
    if drift == "unresolved" {
        return Ok(true);
    }
    let unclosable: i64 = db::query!(
        "SELECT COUNT(*)::bigint
         FROM migration_parallel_comparison_exceptions links
         JOIN migration_exceptions exceptions
           ON exceptions.workspace_id = links.workspace_id AND exceptions.id = links.migration_exception_id
         WHERE links.workspace_id = {workspace_id}
           AND links.comparison_id = {comparison_id}
           AND exceptions.severity IN ('critical', 'warning')
           AND NOT migration_reason_code_acceptance_eligible(exceptions.reason_code)
           AND NOT migration_exception_closure_is_valid(exceptions.workspace_id, exceptions.id)"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    Ok(unclosable != 0)
}

async fn comparison_drift_closed(workspace_id: Uuid, comparison_id: Uuid, drift: &str) -> laravel::Result<bool> {
    if drift == "none" {
        return Ok(true);
    }
    let blockers: i64 = db::query!(
        "SELECT COUNT(*)::bigint
         FROM migration_parallel_comparison_exceptions links
         JOIN migration_exceptions exceptions
           ON exceptions.workspace_id = links.workspace_id AND exceptions.id = links.migration_exception_id
         WHERE links.workspace_id = {workspace_id}
           AND links.comparison_id = {comparison_id}
           AND exceptions.severity IN ('critical', 'warning')
           AND NOT migration_exception_closure_is_valid(exceptions.workspace_id, exceptions.id)"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    Ok(blockers == 0)
}

async fn load_root_object_chain_heads(workspace_id: Uuid, root_batch_id: Uuid) -> laravel::Result<Vec<Value>> {
    #[derive(db::FromRow)]
    struct Row {
        object_identity_id: Uuid,
        migration_object_id: Uuid,
        object_version_number: i32,
        source_object_type: String,
        payload_sha256: String,
        presence_state: String,
        disposition: String,
    }
    let rows: Vec<Row> = db::query!(
        "SELECT objects.object_identity_id, objects.id AS migration_object_id, objects.object_version_number,
                objects.source_object_type, objects.payload_sha256, objects.presence_state, states.disposition
         FROM migration_object_states states
         JOIN migration_objects objects
           ON objects.workspace_id = states.workspace_id AND objects.id = states.current_migration_object_id
         JOIN migration_batches batches
           ON batches.workspace_id = objects.workspace_id AND batches.id = objects.batch_id
         WHERE objects.workspace_id = {workspace_id}
           AND batches.root_batch_id = {root_batch_id}
           AND batches.batch_kind IN ('initial_migration', 'delta_refresh', 'corrective_remediation')
         ORDER BY objects.object_identity_id ASC, objects.id ASC"
    )
    .select_as()
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            json!({
                "object_identity_id": row.object_identity_id,
                "migration_object_id": row.migration_object_id,
                "object_version_number": row.object_version_number,
                "source_object_type": row.source_object_type,
                "payload_sha256": row.payload_sha256,
                "presence_state": row.presence_state,
                "disposition": row.disposition,
            })
        })
        .collect())
}

async fn insert_generated_json_artifact(
    workspace_id: Uuid,
    batch_id: Uuid,
    filename: String,
    bytes: Vec<u8>,
    payload_sha256: String,
    metadata: Value,
    actor_user_id: i64,
) -> laravel::Result<Uuid> {
    let artifact_id = str::uuid();
    let correlation_id = str::uuid();
    let byte_size = bytes.len() as i64;
    let content_type = "application/json".to_string();
    db::query!(
        "INSERT INTO migration_source_artifacts (
             id, workspace_id, batch_id, artifact_kind, filename, content_type, byte_size,
             content_sha256, payload_sha256, data, parser_version, encryption_state,
             redaction_state, retention_class, metadata, actor_type, actor_user_id, correlation_id
         ) VALUES (
             {artifact_id}, {workspace_id}, {batch_id}, 'json', {filename}, {content_type}, {byte_size},
             {payload_sha256}, {payload_sha256}, {bytes}, {OBJECT_CHAIN_HEADS_VERSION}, 'plaintext_bounded',
             'none', 'migration_evidence', {metadata}, 'user', {actor_user_id}, {correlation_id}
         )"
    )
    .insert()
    .await?;
    Ok(artifact_id)
}

async fn persist_root_object_chain_heads(
    workspace_id: Uuid,
    batch_id: Uuid,
    root_batch_id: Uuid,
    actor_user_id: i64,
) -> laravel::Result<(Value, Vec<Value>)> {
    let rows = load_root_object_chain_heads(workspace_id, root_batch_id).await?;
    let part_count = rows.len().div_ceil(OBJECT_CHAIN_HEADS_ROWS_PER_PART).max(1);
    let mut parts = Vec::new();
    let mut artifact_references = Vec::new();
    for (index, chunk) in rows.chunks(OBJECT_CHAIN_HEADS_ROWS_PER_PART).enumerate() {
        let part = index + 1;
        let payload = json!({
            "schema": OBJECT_CHAIN_HEADS_VERSION,
            "part": part,
            "part_count": part_count,
            "root_batch_id": root_batch_id,
            "ordering": "object_identity_id ASC, migration_object_id ASC",
            "rows": chunk,
        });
        let bytes = serde_json::to_vec(&payload)
            .map_err(|error| laravel::Error::msg(format!("object-chain evidence serialization failed: {error}")))?;
        if bytes.len() > MAX_QBO_UPLOAD_BYTES {
            return Err(unprocessable(
                "object-chain evidence artifact part exceeds the bounded artifact payload cap",
            ));
        }
        let payload_sha256 = hex::encode(Sha256::digest(&bytes));
        let artifact_id = insert_generated_json_artifact(
            workspace_id,
            batch_id,
            format!("final-cutover-object-chain-heads-part-{part}.json"),
            bytes,
            payload_sha256.clone(),
            json!({
                "generator_version": FINAL_CUTOVER_VERIFIER_VERSION,
                "snapshot_role": "final_cutover_object_chain_heads",
                "part": part,
                "part_count": part_count,
                "row_count": chunk.len(),
            }),
            actor_user_id,
        )
        .await?;
        let reference = json!({
            "artifact_id": artifact_id,
            "payload_sha256": payload_sha256,
            "part": part,
            "row_count": chunk.len(),
        });
        parts.push(reference.clone());
        artifact_references.push(reference);
    }
    if rows.is_empty() {
        let payload = json!({
            "schema": OBJECT_CHAIN_HEADS_VERSION,
            "part": 1,
            "part_count": 1,
            "root_batch_id": root_batch_id,
            "ordering": "object_identity_id ASC, migration_object_id ASC",
            "rows": [],
        });
        let bytes = serde_json::to_vec(&payload)
            .map_err(|error| laravel::Error::msg(format!("object-chain evidence serialization failed: {error}")))?;
        let payload_sha256 = hex::encode(Sha256::digest(&bytes));
        let artifact_id = insert_generated_json_artifact(
            workspace_id,
            batch_id,
            "final-cutover-object-chain-heads-part-1.json".to_string(),
            bytes,
            payload_sha256.clone(),
            json!({
                "generator_version": FINAL_CUTOVER_VERIFIER_VERSION,
                "snapshot_role": "final_cutover_object_chain_heads",
                "part": 1,
                "part_count": 1,
                "row_count": 0,
            }),
            actor_user_id,
        )
        .await?;
        let reference = json!({
            "artifact_id": artifact_id,
            "payload_sha256": payload_sha256,
            "part": 1,
            "row_count": 0,
        });
        parts.push(reference.clone());
        artifact_references.push(reference);
    }
    Ok((
        json!([{
            "representation": "chunked_immutable_artifacts",
            "schema": OBJECT_CHAIN_HEADS_VERSION,
            "root_batch_id": root_batch_id,
            "row_count": rows.len(),
            "part_count": part_count,
            "ordering": "object_identity_id ASC, migration_object_id ASC",
            "parts": parts,
        }]),
        artifact_references,
    ))
}

async fn record_workspace_verification_reference(
    workspace_id: Uuid,
    batch_id: Uuid,
    report_id: Uuid,
    actor_user_id: i64,
) -> laravel::Result<()> {
    let state = load_state_for_update(workspace_id).await?;
    if state.last_verification_report_id == Some(report_id) {
        return Ok(());
    }
    let event_id = str::uuid();
    let correlation_id = str::uuid();
    let metadata = json!({
        "batch_id": batch_id,
        "verification_report_id": report_id,
        "verification_type": "final_cutover_verification",
    });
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
         ) VALUES (
             {event_id}, {workspace_id}, {state.id}, 'verification_completed',
             {state.current_authoritative_system}, {state.current_authoritative_system},
             {state.migration_interaction_mode}, {state.migration_interaction_mode},
             {state.parallel_run_write_policy}, {state.parallel_run_write_policy}, {state.comparison_epoch},
             {state.active_cutover_candidate_batch_id}, {state.active_cutover_candidate_batch_id},
             {state.final_archive_batch_id}, {state.final_archive_batch_id},
             {state.cutover_batch_id}, {state.cutover_batch_id},
             {state.last_verification_report_id}, {report_id},
             'final-cutover verification completed', {metadata}, 'user', {actor_user_id}, {correlation_id}
         )"
    )
    .insert()
    .await?;
    db::query!(
        "UPDATE workspace_migration_states
         SET last_verification_report_id = {report_id}, version = version + 1,
             actor_type = 'user', actor_user_id = {actor_user_id}, correlation_id = {correlation_id}, updated_at = now()
         WHERE workspace_id = {workspace_id} AND id = {state.id}"
    )
    .statement()
    .await?;
    Ok(())
}

async fn write_final_verification_report(
    workspace_id: Uuid,
    batch: CutoverBatchRow,
    operation_id: Uuid,
    attempt_count: i32,
    actor_user_id: i64,
    evaluation: FinalEvaluation,
) -> laravel::Result<VerificationRunResult> {
    let batch_id = batch.id;
    let failure_count = evaluation.criteria.iter().filter(|criterion| !criterion.passed).count();
    let failed_count = evaluation
        .criteria
        .iter()
        .filter(|criterion| criterion.failure_class == Some("failed"))
        .count();
    let overall_result = if failure_count == 0 {
        "passed"
    } else if failed_count != 0 {
        "failed"
    } else {
        "unresolved"
    };
    let canonical_inputs = json!({
        "batch_id": batch_id,
        "batch_kind": batch.batch_kind,
        "root_batch_id": batch.root_batch_id,
        "criteria": evaluation.criteria.iter().map(|criterion| json!({
            "key": criterion.key,
            "label": criterion.label,
            "passed": criterion.passed,
            "failure_class": criterion.failure_class,
            "detail": criterion.detail,
        })).collect::<Vec<_>>(),
        "evidence": evaluation.evidence,
        "supersession": "PR31 truthful final-readiness path supersedes PR27 evidence-only verify_final_cutover",
    });
    let (object_chain_heads, object_chain_artifact_references) =
        persist_root_object_chain_heads(workspace_id, batch_id, batch.root_batch_id, actor_user_id).await?;
    let mut artifact_references = evaluation.artifact_references.clone();
    let Some(reference_entries) = artifact_references.as_array_mut() else {
        return Err(laravel::Error::msg(
            "final-cutover artifact references must use the canonical array envelope",
        ));
    };
    reference_entries.push(json!({
        "object_chain_head_artifacts": object_chain_artifact_references,
    }));
    let input_hash = dependency_input_sha256(&json!({
        "canonical_inputs": canonical_inputs,
        "object_chain_heads": object_chain_heads,
        "artifact_references": artifact_references,
        "verifier_version": FINAL_CUTOVER_VERIFIER_VERSION,
        "rule_version": FINAL_CUTOVER_RULE_VERSION,
        "schema_version": FINAL_CUTOVER_SCHEMA_VERSION,
    }));
    let input_snapshot_id = str::uuid();
    let correlation_id = str::uuid();
    db::query!(
        "INSERT INTO migration_verification_input_snapshots (
             id, workspace_id, batch_id, canonical_inputs_json, object_chain_heads_json,
             mapping_decisions_json, effective_target_links_json, target_references_json,
             artifact_references_json, period_start, period_end, currency_code,
             verifier_version, rule_version, schema_version, canonical_snapshot_sha256,
             actor_type, actor_user_id, correlation_id
         ) VALUES (
             {input_snapshot_id}, {workspace_id}, {batch_id}, {canonical_inputs}, {object_chain_heads},
             '[]'::jsonb, '[]'::jsonb, '[]'::jsonb,
             {artifact_references}, NULL, NULL, {batch.functional_currency},
             {FINAL_CUTOVER_VERIFIER_VERSION}, {FINAL_CUTOVER_RULE_VERSION}, {FINAL_CUTOVER_SCHEMA_VERSION}, {input_hash},
             'user', {actor_user_id}, {correlation_id}
         )"
    )
    .insert()
    .await?;

    let summary_json = json!({
        "operation_id": operation_id,
        "attempt_count": attempt_count,
        "batch_status_after": if overall_result == "passed" && batch.batch_kind == "cutover" {
            "cutover_ready"
        } else if overall_result == "passed" {
            "verified"
        } else {
            batch.status.as_str()
        },
        "criteria_count": evaluation.criteria.len(),
        "failed_criteria_count": failure_count,
        "external_quickbooks_totality": "never_claimed",
        "critical_drift_acknowledgment": "visibility_only_never_cutover_satisfying",
        "verifier_version": FINAL_CUTOVER_VERIFIER_VERSION,
        "rule_version": FINAL_CUTOVER_RULE_VERSION,
        "schema_version": FINAL_CUTOVER_SCHEMA_VERSION,
        "supersession": "PR31 truthful final-readiness path supersedes PR27 evidence-only verify_final_cutover",
    });
    let report_hash_input = json!({
        "batch_id": batch_id,
        "verification_type": "final_cutover_verification",
        "input_snapshot_sha256": input_hash,
        "overall_result": overall_result,
        "summary": summary_json,
        "criteria": evaluation.criteria.iter().map(|criterion| json!({
            "key": criterion.key,
            "passed": criterion.passed,
            "detail": criterion.detail,
        })).collect::<Vec<_>>(),
    });
    let report_sha256 = dependency_input_sha256(&report_hash_input);
    let report_id = str::uuid();
    let critical_count = failure_count as i32;
    let blocking_count = failure_count as i32;
    db::query!(
        "INSERT INTO migration_verification_reports (
             id, workspace_id, batch_id, operation_id, verification_type, verifier_version, rules_version,
             started_at, finished_at, overall_result, critical_count, blocking_count,
             summary_json, report_sha256, actor_type, actor_user_id, correlation_id
         ) VALUES (
             {report_id}, {workspace_id}, {batch_id}, {operation_id}, 'final_cutover_verification',
             {FINAL_CUTOVER_VERIFIER_VERSION}, {FINAL_CUTOVER_RULE_VERSION}, now(), now(), {overall_result},
             {critical_count}, {blocking_count}, {summary_json}, {report_sha256}, 'user', {actor_user_id}, {correlation_id}
         )"
    )
    .insert()
    .await?;
    let report_input_id = str::uuid();
    db::query!(
        "INSERT INTO migration_verification_report_inputs (
             id, workspace_id, verification_report_id, input_snapshot_id, position
         ) VALUES ({report_input_id}, {workspace_id}, {report_id}, {input_snapshot_id}, 1)"
    )
    .insert()
    .await?;
    Box::pin(record_workspace_verification_reference(
        workspace_id,
        batch_id,
        report_id,
        actor_user_id,
    ))
    .await?;

    let mut created_exception_count = 0_i64;
    for criterion in &evaluation.criteria {
        let control_id = str::uuid();
        let failure_identity_sha256 = if !criterion.passed && batch.batch_kind == "final_archive" {
            let reason_code = criterion.exception_reason.unwrap_or("final_cutover_gate_failed");
            let mismatch_fingerprint = criterion
                .detail
                .get("exact_mismatch_fingerprint")
                .and_then(Value::as_str);
            Some(mismatch_fingerprint.map(str::to_string).unwrap_or_else(|| {
                dependency_input_sha256(&json!({
                    "detail": criterion.detail,
                    "key": criterion.key,
                    "reason_code": reason_code,
                }))
            }))
        } else {
            None
        };
        let mut canonical = json!({
            "key": criterion.key,
            "label": criterion.label,
            "passed": criterion.passed,
            "detail": criterion.detail,
        });
        let legacy_canonical_hash = dependency_input_sha256(&canonical);
        if let Some(failure_identity_sha256) = failure_identity_sha256.as_ref() {
            canonical["failure_identity_sha256"] = json!(failure_identity_sha256);
        }
        let canonical_hash = dependency_input_sha256(&canonical);
        let result = if criterion.passed {
            "matched"
        } else if criterion.key == "terminal_archive_hash_comparison" {
            "documented_difference"
        } else {
            "unresolved"
        };
        db::query!(
            "INSERT INTO migration_control_totals (
                 id, workspace_id, batch_id, verification_report_id, report_kind,
                 subject_type, subject_key, measure, period_start, period_end, currency_code, accounting_basis,
                 expected_value, actual_value, delta_value, expected_count, actual_count, count_delta,
                 canonical_comparison_sha256, tolerance_policy_json, result
             ) VALUES (
                 {control_id}, {workspace_id}, {batch_id}, {report_id}, 'custom_control',
                 'batch', {criterion.key}, 'value', NULL, NULL, {batch.functional_currency}, NULL,
                 NULL, NULL, NULL, NULL, NULL, NULL,
                 {canonical_hash}, {canonical}, {result}
             )"
        )
        .insert()
        .await?;
        if !criterion.passed && batch.batch_kind == "final_archive" {
            let exception_id = str::uuid();
            let reason_code = criterion.exception_reason.unwrap_or("final_cutover_gate_failed");
            let owner_explanation = criterion
                .owner_explanation
                .clone()
                .unwrap_or_else(|| format!("final cutover gate {} failed", criterion.label));
            let failure_identity_sha256 = failure_identity_sha256.clone().unwrap_or_default();
            let duplicate_active_failure: bool = db::query!(
                "SELECT EXISTS(
                     SELECT 1
                     FROM migration_exceptions existing
                     JOIN migration_control_totals existing_controls
                       ON existing_controls.workspace_id = existing.workspace_id
                      AND existing_controls.id = existing.control_total_id
                     WHERE existing.workspace_id = {workspace_id}
                       AND existing.batch_id = {batch_id}
                       AND existing.reason_code = {reason_code}
                       AND existing.status IN ('open', 'acknowledged')
                       AND (
                           COALESCE(
                               existing_controls.tolerance_policy_json ->> 'failure_identity_sha256',
                               existing_controls.tolerance_policy_json #>> '{{detail,exact_mismatch_fingerprint}}'
                           ) = {failure_identity_sha256}
                           OR existing_controls.canonical_comparison_sha256 = {legacy_canonical_hash}
                       )
                 )"
            )
            .scalar()
            .await?
            .unwrap_or(false);
            if !duplicate_active_failure {
                db::query!(
                    "INSERT INTO migration_exceptions (
                         id, workspace_id, batch_id, verification_report_id, control_total_id,
                         severity, reason_code, status, owner_explanation, actor_type, actor_user_id, correlation_id
                     ) VALUES (
                         {exception_id}, {workspace_id}, {batch_id}, {report_id}, {control_id},
                         'critical', {reason_code}, 'open', {owner_explanation}, 'system', {actor_user_id}, {correlation_id}
                     )"
                )
                .insert()
                .await?;
                created_exception_count += 1;
            }
        }
    }

    let result_json = json!({
        "batch_id": batch_id,
        "operation_id": operation_id,
        "verification_report_id": report_id,
        "input_snapshot_id": input_snapshot_id,
        "overall_result": overall_result,
        "report_sha256": report_sha256,
    });
    let result_sha256 = dependency_input_sha256(&result_json);
    if overall_result == "passed" {
        transition_operation(
            workspace_id,
            batch_id,
            operation_id,
            "running",
            "succeeded",
            attempt_count,
            attempt_count,
            Some(result_sha256.as_str()),
            None,
            actor_user_id,
        )
        .await?;
        transition_batch(
            workspace_id,
            batch_id,
            "verifying",
            "verified",
            actor_user_id,
            Some(report_id),
        )
        .await?;
        if batch.batch_kind == "cutover" {
            transition_batch(
                workspace_id,
                batch_id,
                "verified",
                "cutover_ready",
                actor_user_id,
                Some(report_id),
            )
            .await?;
        }
    } else {
        let failure_reason = format!("final-cutover verification completed with overall result {overall_result}");
        transition_operation(
            workspace_id,
            batch_id,
            operation_id,
            "running",
            "failed",
            attempt_count,
            attempt_count,
            Some(result_sha256.as_str()),
            Some(failure_reason.as_str()),
            actor_user_id,
        )
        .await?;
    }
    let batch_status: String =
        db::query!("SELECT status FROM migration_batches WHERE workspace_id = {workspace_id} AND id = {batch_id}")
            .scalar()
            .await?
            .ok_or_else(|| conflict("migration batch disappeared during final verification"))?;
    Ok(VerificationRunResult {
        batch_id,
        operation_id,
        verification_report_id: report_id,
        input_snapshot_id,
        verification_type: "final_cutover_verification".to_string(),
        overall_result: overall_result.to_string(),
        batch_status,
        critical_count,
        blocking_count,
        control_total_count: evaluation.criteria.len() as i64,
        exception_count: if batch.batch_kind == "final_archive" {
            created_exception_count
        } else {
            0
        },
        report_sha256,
        input_snapshot_sha256: input_hash,
        idempotent_replay: false,
    })
}

#[derive(db::FromRow)]
struct ReplayReportRow {
    id: Uuid,
    verification_type: String,
    overall_result: String,
    critical_count: i32,
    blocking_count: i32,
    summary_json: Value,
    report_sha256: String,
    input_snapshot_id: Option<Uuid>,
}

async fn load_verification_replay(
    workspace_id: Uuid,
    batch_id: Uuid,
    operation_id: Uuid,
) -> laravel::Result<VerificationRunResult> {
    let report: ReplayReportRow = db::query!(
        "SELECT reports.id, reports.verification_type, reports.overall_result, reports.critical_count,
                reports.blocking_count, reports.summary_json, reports.report_sha256,
                (SELECT inputs.input_snapshot_id FROM migration_verification_report_inputs inputs
                  WHERE inputs.workspace_id = reports.workspace_id AND inputs.verification_report_id = reports.id
                  ORDER BY inputs.position ASC LIMIT 1) AS input_snapshot_id
         FROM migration_verification_reports reports
         WHERE reports.workspace_id = {workspace_id} AND reports.batch_id = {batch_id} AND reports.operation_id = {operation_id}
         ORDER BY reports.created_at DESC, reports.id DESC LIMIT 1"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| conflict("succeeded final-cutover verification is missing its immutable report"))?;
    let input_snapshot_id = report
        .input_snapshot_id
        .ok_or_else(|| conflict("final-cutover verification report is missing input snapshot linkage"))?;
    let input_hash: Option<String> = db::query!(
        "SELECT canonical_snapshot_sha256 FROM migration_verification_input_snapshots
         WHERE workspace_id = {workspace_id} AND id = {input_snapshot_id}"
    )
    .scalar()
    .await?;
    let batch_status = report
        .summary_json
        .get("batch_status_after")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if batch_status.is_empty() {
        return Err(conflict(
            "final-cutover verification replay is missing immutable batch-status outcome evidence",
        ));
    }
    let control_total_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_control_totals WHERE workspace_id = {workspace_id} AND verification_report_id = {report.id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    let exception_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM migration_exceptions WHERE workspace_id = {workspace_id} AND verification_report_id = {report.id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    Ok(VerificationRunResult {
        batch_id,
        operation_id,
        verification_report_id: report.id,
        input_snapshot_id,
        verification_type: report.verification_type,
        overall_result: report.overall_result,
        batch_status,
        critical_count: report.critical_count,
        blocking_count: report.blocking_count,
        control_total_count,
        exception_count,
        report_sha256: report.report_sha256,
        input_snapshot_sha256: input_hash.unwrap_or_default(),
        idempotent_replay: true,
    })
}

async fn validate_final_report_for_commit(workspace_id: Uuid, batch_id: Uuid, report_id: Uuid) -> laravel::Result<()> {
    #[derive(db::FromRow)]
    struct Row {
        overall_result: String,
    }
    let report: Row = db::query!(
        "SELECT overall_result FROM migration_verification_reports
         WHERE workspace_id = {workspace_id} AND id = {report_id} AND batch_id = {batch_id}
           AND verification_type = 'final_cutover_verification'"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| conflict("cutover commit requires the exact final-cutover verification report for this batch"))?;
    if report.overall_result != "passed" {
        return Err(conflict(format!(
            "cutover commit requires a passed final-cutover verification report, not {}",
            report.overall_result
        )));
    }
    let acceptable: bool =
        db::query!("SELECT migration_verification_report_row_is_acceptable({workspace_id}, {report_id})")
            .scalar()
            .await?
            .unwrap_or(false);
    if !acceptable {
        return Err(conflict(
            "final-cutover verification report is not acceptable immutable evidence",
        ));
    }
    Ok(())
}

#[derive(db::FromRow)]
struct CriticalCutoverBlockerRow {
    id: Uuid,
    reason_code: String,
    status: String,
}

async fn critical_cutover_blocker_rows(
    workspace_id: Uuid,
    root_batch_id: Uuid,
) -> laravel::Result<Vec<CriticalCutoverBlockerRow>> {
    db::query!(
        "SELECT exceptions.id, exceptions.reason_code, exceptions.status
         FROM migration_exceptions exceptions
         JOIN migration_batches batches
           ON batches.workspace_id = exceptions.workspace_id AND batches.id = exceptions.batch_id
         WHERE exceptions.workspace_id = {workspace_id}
           AND batches.root_batch_id = {root_batch_id}
           AND exceptions.severity = 'critical'
           AND NOT migration_exception_closure_is_valid(exceptions.workspace_id, exceptions.id)
         ORDER BY exceptions.created_at ASC, exceptions.id ASC"
    )
    .select_as()
    .await
}

async fn count_critical_cutover_blockers(workspace_id: Uuid, root_batch_id: Uuid) -> laravel::Result<i64> {
    Ok(critical_cutover_blocker_rows(workspace_id, root_batch_id).await?.len() as i64)
}

async fn exception_resolution_evidence_exists(workspace_id: Uuid, exception_id: Uuid) -> laravel::Result<bool> {
    db::query!(
        "SELECT EXISTS (
             SELECT 1
             FROM migration_parallel_run_comparisons comparisons
             WHERE comparisons.workspace_id = {workspace_id}
               AND migration_parallel_resolution_evidence_is_valid(
                   {workspace_id}, {exception_id}, comparisons.id, comparisons.canonical_comparison_sha256
               )
         )"
    )
    .scalar()
    .await
    .map(|exists| exists.unwrap_or(false))
}

async fn exception_acceptance_evidence_exists(workspace_id: Uuid, exception_id: Uuid) -> laravel::Result<bool> {
    db::query!("SELECT migration_exception_acceptance_evidence_is_valid({workspace_id}, {exception_id})")
        .scalar()
        .await
        .map(|exists| exists.unwrap_or(false))
}

async fn validate_prefreeze_critical_exceptions_recoverable(
    workspace_id: Uuid,
    root_batch_id: Uuid,
) -> laravel::Result<()> {
    let blockers = critical_cutover_blocker_rows(workspace_id, root_batch_id).await?;
    let mut unrecoverable = 0_i64;
    for blocker in blockers {
        let recoverable_during_freeze = match blocker.status.as_str() {
            "open" | "acknowledged" => {
                exception_resolution_evidence_exists(workspace_id, blocker.id).await?
                    || acceptance_eligible_reason_code(&blocker.reason_code)
                        && exception_acceptance_evidence_exists(workspace_id, blocker.id).await?
            }
            _ => false,
        };
        if !recoverable_during_freeze {
            unrecoverable += 1;
        }
    }
    if unrecoverable != 0 {
        return Err(conflict(format!(
            "cutover freeze requires chain-wide critical exceptions to be validly closed or recoverable with existing immutable exact evidence; {unrecoverable} critical exceptions would become unrecoverable during cutover_frozen"
        )));
    }
    Ok(())
}

async fn validate_no_inflight_root_operations(workspace_id: Uuid, root_batch_id: Uuid) -> laravel::Result<()> {
    let inflight: i64 = db::query!(
        "SELECT COUNT(*)::bigint
         FROM migration_operations operations
         JOIN migration_batches batches
           ON batches.workspace_id = operations.workspace_id AND batches.id = operations.batch_id
         WHERE operations.workspace_id = {workspace_id}
           AND batches.root_batch_id = {root_batch_id}
           AND operations.status IN ('pending', 'running')"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    if inflight != 0 {
        return Err(conflict(format!(
            "cutover commit blocked by {inflight} pending or running migration operations"
        )));
    }
    Ok(())
}

async fn validate_no_open_cutover_blockers(workspace_id: Uuid, root_batch_id: Uuid) -> laravel::Result<()> {
    let open_critical = count_critical_cutover_blockers(workspace_id, root_batch_id).await?;
    if open_critical != 0 {
        return Err(conflict(format!(
            "cutover commit blocked by {open_critical} open or acknowledged critical exceptions"
        )));
    }
    Ok(())
}

async fn load_cutover_commit_replay(
    workspace_id: Uuid,
    batch_id: Uuid,
    operation_id: Uuid,
) -> laravel::Result<CommitCutoverResult> {
    let authority_event = find_commit_authority_event(workspace_id, batch_id)
        .await?
        .ok_or_else(|| conflict("succeeded cutover commit is missing immutable authority-transition evidence"))?;
    let archive_event_id = find_archive_completed_event(workspace_id, batch_id)
        .await?
        .ok_or_else(|| conflict("succeeded cutover commit is missing immutable archive-completion evidence"))?;
    Ok(CommitCutoverResult {
        cutover_batch_id: batch_id,
        operation_id,
        authority_transition_event_id: authority_event.id,
        archive_completed_event_id: archive_event_id,
        final_archive_batch_id: authority_event
            .next_final_archive_batch_id
            .ok_or_else(|| conflict("cutover replay missing immutable final archive reference"))?,
        final_verification_report_id: authority_event
            .next_verification_report_id
            .ok_or_else(|| conflict("cutover replay missing immutable final verification report reference"))?,
        batch_status: "cutover_committed".to_string(),
        authoritative_system: authority_event.next_authoritative_system,
        migration_interaction_mode: authority_event.next_interaction_mode,
        parallel_run_write_policy: authority_event.next_write_policy,
        comparison_epoch: authority_event.comparison_epoch,
        idempotent_replay: true,
    })
}

#[derive(db::FromRow)]
struct CommitAuthorityEventRow {
    id: Uuid,
    next_authoritative_system: String,
    next_interaction_mode: String,
    next_write_policy: Option<String>,
    comparison_epoch: i64,
    next_final_archive_batch_id: Option<Uuid>,
    next_verification_report_id: Option<Uuid>,
}

async fn find_commit_authority_event(
    workspace_id: Uuid,
    batch_id: Uuid,
) -> laravel::Result<Option<CommitAuthorityEventRow>> {
    db::query!(
        "SELECT id, next_authoritative_system, next_interaction_mode, next_write_policy, comparison_epoch,
                next_final_archive_batch_id, next_verification_report_id
         FROM workspace_migration_state_events
         WHERE workspace_id = {workspace_id}
           AND event_type = 'authority_transition'
           AND next_authoritative_system = 'books'
           AND next_interaction_mode = 'books_authoritative'
           AND next_cutover_batch_id = {batch_id}
         ORDER BY created_at DESC, id DESC LIMIT 1"
    )
    .select_one_as()
    .await
}

async fn find_archive_completed_event(workspace_id: Uuid, batch_id: Uuid) -> laravel::Result<Option<Uuid>> {
    db::query!(
        "SELECT id FROM workspace_migration_state_events
         WHERE workspace_id = {workspace_id}
           AND event_type = 'archive_completed'
           AND next_interaction_mode = 'books_authoritative'
           AND next_cutover_batch_id = {batch_id}
         ORDER BY created_at DESC, id DESC LIMIT 1"
    )
    .scalar()
    .await
}
