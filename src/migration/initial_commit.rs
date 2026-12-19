use laravel::db;
use laravel::http::StatusCode;
use laravel::str::{self, Uuid};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::migration::bank_staging::{BankStagingResult, BankTransactionStagingService};
use crate::migration::dependency_input_sha256;
use crate::migration::journal_history::{JournalHistoryCommitResult, MigrationJournalHistoryService};
use crate::migration::reference_data::{ReferenceDataApplicationResult, ReferenceDataApplicationService};
use crate::models::WorkspaceRole;
use crate::tenancy::with_workspace_context;

const INITIAL_COMMIT_APPROVAL_VERSION: &str = "initial-commit-approval-v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct InitialCommitPreview {
    pub batch_id: Uuid,
    pub batch_kind: String,
    pub batch_status: String,
    pub batch_version: i32,
    pub pre_commit_verification_report_id: Option<Uuid>,
    pub pre_commit_verification_result: Option<String>,
    pub can_commit: bool,
    pub resumable: bool,
    pub blocking_reason: Option<String>,
    pub reference_object_count: i64,
    pub journal_object_count: i64,
    pub bank_object_count: i64,
    pub completed_operations: Vec<String>,
    pub approval_hash: Option<String>,
}

#[derive(Debug, Clone)]
pub struct InitialCommitApprovalInput {
    pub workspace_id: Uuid,
    pub batch_id: Uuid,
    pub actor_user_id: i64,
    pub pre_commit_verification_report_id: Uuid,
    pub approval_hash: String,
    pub explicit_approval: bool,
    pub approval_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct InitialCommitResult {
    pub batch_id: Uuid,
    pub batch_status: String,
    pub pre_commit_verification_report_id: Uuid,
    pub approval_hash: String,
    pub idempotent_replay: bool,
    pub resumed: bool,
    pub reference_data: ReferenceDataApplicationResult,
    pub journal_history: JournalHistoryCommitResult,
    pub bank_staging: BankStagingResult,
}

pub struct MigrationInitialCommitService;

impl MigrationInitialCommitService {
    /// Must run inside `with_workspace_context`.
    pub async fn preview(workspace_id: Uuid, batch_id: Uuid) -> laravel::Result<InitialCommitPreview> {
        let batch = load_batch(workspace_id, batch_id, false).await?;
        build_preview(workspace_id, &batch).await
    }

    /// Runs the explicit-approval, resumable initial-commit sequence across discrete tenant
    /// transactions so completed sub-operations persist and replay idempotently on retry.
    pub async fn commit(
        input: InitialCommitApprovalInput,
        role: WorkspaceRole,
    ) -> laravel::Result<InitialCommitResult> {
        if !input.explicit_approval {
            return Err(laravel::abort_with(
                StatusCode::UNPROCESSABLE_ENTITY,
                "explicit human approval is required before committing an initial migration batch",
            ));
        }

        let workspace_id = input.workspace_id;
        let batch_id = input.batch_id;
        let actor_user_id = input.actor_user_id;
        let expected_report_id = input.pre_commit_verification_report_id;
        let expected_approval_hash = input.approval_hash.clone();
        let approval_note = input
            .approval_note
            .as_deref()
            .map(str::trim)
            .filter(|note| !note.is_empty())
            .map(str::to_string);

        enum BeginOutcome {
            AlreadyCommitted,
            Proceed { resumed: bool },
        }

        let begin = with_workspace_context(workspace_id, Some(actor_user_id), role, async move |_ctx| {
            revalidate_commit_actor(workspace_id, actor_user_id).await?;
            let lock_key = format!("migration-initial-commit:{workspace_id}:{batch_id}");
            db::query!("SELECT pg_advisory_xact_lock(hashtextextended({lock_key}, 0))")
                .statement()
                .await?;
            let authority = load_workspace_authority_state(workspace_id, true).await?;
            let batch = load_batch(workspace_id, batch_id, true).await?;
            if batch.batch_kind != "initial_migration" {
                return Err(laravel::abort_with(
                    StatusCode::CONFLICT,
                    "initial migration commit coordinator only supports initial_migration batches",
                ));
            }
            let preview = build_preview(workspace_id, &batch).await?;
            let Some(latest_report_id) = preview.pre_commit_verification_report_id else {
                return Err(laravel::abort_with(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "initial migration commit requires a passed pre-commit validation report",
                ));
            };
            if preview.pre_commit_verification_result.as_deref() != Some("passed") {
                return Err(laravel::abort_with(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "initial migration commit requires the latest pre-commit validation report to have passed",
                ));
            }
            if latest_report_id != expected_report_id {
                return Err(laravel::abort_with(
                    StatusCode::CONFLICT,
                    "pre_commit_verification_report_id does not match the latest passed pre-commit report; refresh preview and re-approve",
                ));
            }
            if preview.approval_hash.as_deref() != Some(expected_approval_hash.as_str()) {
                return Err(laravel::abort_with(
                    StatusCode::CONFLICT,
                    "approval_hash is stale or does not match the current commit preview; refresh preview and re-approve",
                ));
            }

            if matches!(
                batch.status.as_str(),
                "committed"
                    | "verifying"
                    | "verified"
                    | "remediation_required"
                    | "remediating"
                    | "parallel_running"
            ) {
                return Ok(BeginOutcome::AlreadyCommitted);
            }

            if !authority.is_active_migration_trial() {
                return Err(laravel::abort_with(
                    StatusCode::CONFLICT,
                    format!(
                        "workspace authority state ({}/{}) does not permit initial migration commit; an active migration_trial is required",
                        authority.current_authoritative_system, authority.migration_interaction_mode
                    ),
                ));
            }

            if has_competing_committed_initial_batch(workspace_id, batch_id).await? {
                return Err(laravel::abort_with(
                    StatusCode::CONFLICT,
                    "another initial migration batch has already committed or started committing in this workspace",
                ));
            }

            if batch.status == "committing" {
                return Ok(BeginOutcome::Proceed { resumed: true });
            }

            if batch.status != "ready_for_commit" {
                return Err(laravel::abort_with(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    format!(
                        "initial migration commit requires ready_for_commit or committing status (currently {})",
                        batch.status
                    ),
                ));
            }

            let event_id = str::uuid();
            let correlation_id = str::uuid();
            let next_version = batch.version + 1;
            let metadata = json!({
                "explicit_approval": true,
                "approval_hash": expected_approval_hash,
                "approval_note": approval_note,
                "pre_commit_verification_report_id": latest_report_id,
                "reference_object_count": preview.reference_object_count,
                "journal_object_count": preview.journal_object_count,
                "bank_object_count": preview.bank_object_count,
            });
            db::query!(
                "INSERT INTO migration_batch_events (
                     id, workspace_id, batch_id, event_type, previous_status, next_status,
                     verification_report_id, reason, metadata, batch_version, actor_type,
                     actor_user_id, correlation_id
                 ) VALUES (
                     {event_id}, {workspace_id}, {batch_id}, 'status_transition',
                     'ready_for_commit', 'committing', {latest_report_id},
                     'explicit human approval for initial migration commit', {metadata},
                     {next_version}, 'user', {actor_user_id}, {correlation_id}
                 )"
            )
            .insert()
            .await?;
            db::query!(
                "UPDATE migration_batches
                 SET status = 'committing', version = version + 1, updated_at = now()
                 WHERE workspace_id = {workspace_id} AND id = {batch_id} AND status = 'ready_for_commit'"
            )
            .statement()
            .await?;

            Ok(BeginOutcome::Proceed { resumed: false })
        })
        .await?;

        let (idempotent_replay, resumed) = match begin {
            BeginOutcome::AlreadyCommitted => (true, false),
            BeginOutcome::Proceed { resumed } => (false, resumed),
        };

        let reference_data = with_workspace_context(workspace_id, Some(actor_user_id), role, async move |_ctx| {
            ReferenceDataApplicationService::apply(workspace_id, batch_id, actor_user_id).await
        })
        .await?;

        let journal_history = with_workspace_context(workspace_id, Some(actor_user_id), role, async move |_ctx| {
            MigrationJournalHistoryService::commit(workspace_id, batch_id, actor_user_id).await
        })
        .await?;

        let bank_staging = with_workspace_context(workspace_id, Some(actor_user_id), role, async move |_ctx| {
            BankTransactionStagingService::stage(workspace_id, batch_id, actor_user_id).await
        })
        .await?;

        let reference_op_id = reference_data.operation_id;
        let journal_op_id = journal_history.operation_id;
        let bank_op_id = bank_staging.operation_id;
        let approval_hash_for_finalize = input.approval_hash.clone();

        let final_status = with_workspace_context(workspace_id, Some(actor_user_id), role, async move |_ctx| {
            let lock_key = format!("migration-initial-commit:{workspace_id}:{batch_id}");
            db::query!("SELECT pg_advisory_xact_lock(hashtextextended({lock_key}, 0))")
                .statement()
                .await?;
            let batch = load_batch(workspace_id, batch_id, true).await?;
            if batch.status == "committing" {
                let event_id = str::uuid();
                let correlation_id = str::uuid();
                let next_version = batch.version + 1;
                let metadata = json!({
                    "approval_hash": approval_hash_for_finalize,
                    "reference_operation_id": reference_op_id,
                    "journal_operation_id": journal_op_id,
                    "bank_operation_id": bank_op_id,
                });
                db::query!(
                    "INSERT INTO migration_batch_events (
                         id, workspace_id, batch_id, event_type, previous_status, next_status,
                         verification_report_id, reason, metadata, batch_version, actor_type,
                         actor_user_id, correlation_id
                     ) VALUES (
                         {event_id}, {workspace_id}, {batch_id}, 'status_transition',
                         'committing', 'committed', {expected_report_id},
                         'initial migration commit completed all production write steps', {metadata},
                         {next_version}, 'user', {actor_user_id}, {correlation_id}
                     )"
                )
                .insert()
                .await?;
                db::query!(
                    "UPDATE migration_batches
                     SET status = 'committed', version = version + 1, updated_at = now()
                     WHERE workspace_id = {workspace_id} AND id = {batch_id} AND status = 'committing'"
                )
                .statement()
                .await?;
                return Ok("committed".to_string());
            }
            Ok(batch.status)
        })
        .await?;

        Ok(InitialCommitResult {
            batch_id,
            batch_status: final_status,
            pre_commit_verification_report_id: expected_report_id,
            approval_hash: input.approval_hash,
            idempotent_replay,
            resumed,
            reference_data,
            journal_history,
            bank_staging,
        })
    }
}

#[derive(db::FromRow)]
struct BatchRow {
    id: Uuid,
    batch_kind: String,
    status: String,
    version: i32,
}

#[derive(db::FromRow)]
struct PreCommitReportRow {
    id: Uuid,
    overall_result: String,
    report_sha256: String,
}

#[derive(db::FromRow)]
struct WorkspaceAuthorityRow {
    current_authoritative_system: String,
    migration_interaction_mode: String,
}

impl WorkspaceAuthorityRow {
    fn is_active_migration_trial(&self) -> bool {
        self.current_authoritative_system == "quickbooks_online" && self.migration_interaction_mode == "migration_trial"
    }
}

async fn load_workspace_authority_state(
    workspace_id: Uuid,
    for_update: bool,
) -> laravel::Result<WorkspaceAuthorityRow> {
    let row: Option<WorkspaceAuthorityRow> = if for_update {
        db::query!(
            "SELECT current_authoritative_system, migration_interaction_mode
             FROM workspace_migration_states
             WHERE workspace_id = {workspace_id}
             FOR UPDATE"
        )
        .select_one_as()
        .await?
    } else {
        db::query!(
            "SELECT current_authoritative_system, migration_interaction_mode
             FROM workspace_migration_states
             WHERE workspace_id = {workspace_id}"
        )
        .select_one_as()
        .await?
    };
    row.ok_or_else(|| {
        laravel::abort_with(
            StatusCode::CONFLICT,
            "workspace migration authority state is not initialized",
        )
    })
}

async fn has_competing_committed_initial_batch(workspace_id: Uuid, batch_id: Uuid) -> laravel::Result<bool> {
    let competing: bool = db::query!(
        "SELECT EXISTS (
             SELECT 1
             FROM migration_batches
             WHERE workspace_id = {workspace_id}
               AND id <> {batch_id}
               AND batch_kind = 'initial_migration'
               AND status IN (
                   'committing', 'committed', 'verifying', 'verified',
                   'remediation_required', 'remediating', 'parallel_running',
                   'cutover_ready', 'cutover_completed'
               )
         ) OR EXISTS (
             SELECT 1
             FROM migration_operations
             WHERE workspace_id = {workspace_id}
               AND batch_id <> {batch_id}
               AND operation_type IN ('apply_reference_data', 'commit_journal_history', 'stage_bank_transactions')
               AND status IN ('running', 'succeeded')
         ) OR EXISTS (
             SELECT 1
             FROM journal_headers
             WHERE workspace_id = {workspace_id}
               AND status = 'posted'
               AND NOT EXISTS (
                   SELECT 1
                   FROM migration_target_links links
                   JOIN migration_objects objects
                     ON objects.workspace_id = links.workspace_id
                    AND objects.id = links.migration_object_id
                   WHERE links.workspace_id = {workspace_id}
                     AND links.journal_header_id = journal_headers.id
                     AND objects.batch_id = {batch_id}
               )
         )"
    )
    .scalar()
    .await?
    .unwrap_or(false);
    Ok(competing)
}

async fn load_batch(workspace_id: Uuid, batch_id: Uuid, for_update: bool) -> laravel::Result<BatchRow> {
    let row: Option<BatchRow> = if for_update {
        db::query!(
            "SELECT id, batch_kind, status, version
             FROM migration_batches
             WHERE workspace_id = {workspace_id} AND id = {batch_id}
             FOR UPDATE"
        )
        .select_one_as()
        .await?
    } else {
        db::query!(
            "SELECT id, batch_kind, status, version
             FROM migration_batches
             WHERE workspace_id = {workspace_id} AND id = {batch_id}"
        )
        .select_one_as()
        .await?
    };
    row.ok_or_else(|| laravel::abort_with(StatusCode::NOT_FOUND, "migration batch not found"))
}

async fn revalidate_commit_actor(workspace_id: Uuid, actor_user_id: i64) -> laravel::Result<()> {
    let role: Option<String> = db::query!(
        "SELECT role FROM workspace_members WHERE workspace_id = {workspace_id} AND user_id = {actor_user_id}"
    )
    .scalar()
    .await?;
    if !matches!(role.as_deref(), Some("owner" | "accountant")) {
        return Err(laravel::abort_with(
            StatusCode::FORBIDDEN,
            "only workspace owners or accountants may approve and commit an initial migration",
        ));
    }
    Ok(())
}

async fn build_preview(workspace_id: Uuid, batch: &BatchRow) -> laravel::Result<InitialCommitPreview> {
    let batch_id = batch.id;
    let latest_report: Option<PreCommitReportRow> = db::query!(
        "SELECT id, overall_result, report_sha256
         FROM migration_verification_reports
         WHERE workspace_id = {workspace_id}
           AND batch_id = {batch_id}
           AND verification_type = 'pre_commit_validation'
         ORDER BY verification_sequence DESC, created_at DESC, id DESC
         LIMIT 1"
    )
    .select_one_as()
    .await?;

    let counts: (i64, i64, i64) = db::query!(
        "SELECT
             COUNT(*) FILTER (
                 WHERE objects.source_object_type IN (
                     'account', 'tax_code', 'dimension', 'class', 'location',
                     'customer', 'vendor', 'employee'
                 )
             )::bigint,
             COUNT(*) FILTER (
                 WHERE objects.source_object_type IN ('journal_entry', 'opening_balance')
             )::bigint,
             COUNT(*) FILTER (
                 WHERE objects.source_object_type = 'bank_transaction'
             )::bigint
         FROM migration_objects objects
         JOIN migration_object_states states
           ON states.workspace_id = objects.workspace_id
          AND states.object_identity_id = objects.object_identity_id
          AND states.current_migration_object_id = objects.id
         WHERE objects.workspace_id = {workspace_id}
           AND objects.batch_id = {batch_id}
           AND states.disposition NOT IN ('quarantined', 'skipped_non_goal')"
    )
    .select_one_as()
    .await?
    .unwrap_or((0, 0, 0));

    let completed_operations: Vec<String> = db::query!(
        "SELECT operation_type
         FROM migration_operations
         WHERE workspace_id = {workspace_id}
           AND batch_id = {batch_id}
           AND operation_type IN ('apply_reference_data', 'commit_journal_history', 'stage_bank_transactions')
           AND status = 'succeeded'
         ORDER BY ordering_index ASC, id ASC"
    )
    .select_as()
    .await?;

    let (report_id, report_result, approval_hash) = match latest_report {
        Some(report) => {
            let hash = if report.overall_result == "passed" {
                Some(dependency_input_sha256(&json!({
                    "version": INITIAL_COMMIT_APPROVAL_VERSION,
                    "batch_id": batch.id,
                    "batch_kind": batch.batch_kind,
                    "pre_commit_verification_report_id": report.id,
                    "pre_commit_report_sha256": report.report_sha256,
                    "reference_object_count": counts.0,
                    "journal_object_count": counts.1,
                    "bank_object_count": counts.2,
                })))
            } else {
                None
            };
            (Some(report.id), Some(report.overall_result), hash)
        }
        None => (None, None, None),
    };

    let authority = load_workspace_authority_state(workspace_id, false).await.ok();
    let blocking_reason = if batch.batch_kind != "initial_migration" {
        Some(format!(
            "Initial commit coordinator applies only to initial_migration batches (batch kind is {})",
            batch.batch_kind
        ))
    } else if !authority
        .as_ref()
        .is_some_and(WorkspaceAuthorityRow::is_active_migration_trial)
    {
        Some("Workspace is not in an active migration_trial state".to_string())
    } else if !matches!(batch.status.as_str(), "ready_for_commit" | "committing") {
        Some(format!(
            "Batch must be in ready_for_commit or committing status (currently {})",
            batch.status
        ))
    } else if report_result.as_deref() != Some("passed") {
        Some("A passed pre-commit validation report is required before initial commit".to_string())
    } else {
        None
    };

    let can_commit = blocking_reason.is_none() && approval_hash.is_some();
    let resumable = batch.status == "committing" && can_commit;

    Ok(InitialCommitPreview {
        batch_id: batch.id,
        batch_kind: batch.batch_kind.clone(),
        batch_status: batch.status.clone(),
        batch_version: batch.version,
        pre_commit_verification_report_id: report_id,
        pre_commit_verification_result: report_result,
        can_commit,
        resumable,
        blocking_reason,
        reference_object_count: counts.0,
        journal_object_count: counts.1,
        bank_object_count: counts.2,
        completed_operations,
        approval_hash,
    })
}
