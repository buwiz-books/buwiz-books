use laravel::auth::{Auth, Authorizable};
use laravel::http::{IntoResponse, Json, Request, Response};
use laravel::inertia::{Inertia, props};
use laravel::prelude::Params;
use laravel::str::Uuid;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::http::handlers::workspaces::{current_workspace, shared_workspace_props};
use crate::migration;
use crate::migration::mapping_review::load_reference_target_snapshot_for_read;
use crate::migration::redact_internal_parallel_comparison_sequences;
use crate::models::{User, WorkspacePolicy};
use crate::tenancy::with_workspace_context;

const INVENTORY_PREVIEW_LIMIT: i64 = 200;

#[derive(Deserialize)]
pub struct WorkspaceMigrationBatchParam {
    #[allow(dead_code)]
    slug: String,
    batch_id: Uuid,
}

#[derive(Deserialize)]
pub struct WorkspaceMigrationTargetParam {
    #[allow(dead_code)]
    slug: String,
    target_type: String,
    target_id: Uuid,
}

pub async fn page(auth: Auth<User>, inertia: Inertia, request: Request) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;

    let (workspace, realtime) = shared_workspace_props(&current);
    Ok(inertia
        .render(
            "Migration/Index",
            props! {
                workspace => workspace,
                realtime => realtime,
                can_manage_migration => migration::is_enabled() && current.role.can_manage_migration(),
                offers_migration => migration::is_enabled(),
            },
        )
        .into_response())
}

pub async fn target_snapshot(
    auth: Auth<User>,
    Params(params): Params<WorkspaceMigrationTargetParam>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;
    let workspace_id = current.workspace.id;
    let role = current.role;
    let actor_user_id = Some(user.id as i64);
    let target_type = params.target_type;
    let target_id = params.target_id;

    let snapshot = with_workspace_context(workspace_id, actor_user_id, role, async move |_ctx| {
        load_reference_target_snapshot_for_read(workspace_id, &target_type, target_id).await
    })
    .await?;
    let Some((snapshot, active)) = snapshot else {
        laravel::abort!(404, "migration reuse target not found");
    };

    Ok(Json(json!({
        "target_id": target_id,
        "active": active,
        "snapshot": snapshot,
    }))
    .into_response())
}

pub async fn index(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;
    let workspace_id = current.workspace.id;
    let role = current.role;
    let actor_user_id = Some(user.id as i64);

    let batches = with_workspace_context(workspace_id, actor_user_id, role, async move |_ctx| {
        let rows: Vec<BatchListRow> = laravel::db::query!(
            "SELECT id, root_batch_id, batch_kind, status, migration_mode,
                    cutoff_date::text AS cutoff_date, functional_currency, timezone,
                    source_snapshot_sha256, created_at::text AS created_at, updated_at::text AS updated_at
             FROM migration_batches
             WHERE workspace_id = {workspace_id}
             ORDER BY created_at DESC, id DESC
             LIMIT 20"
        )
        .select_as()
        .await?;

        let mut batches = Vec::with_capacity(rows.len());
        for row in rows {
            let object_count: i64 = laravel::db::query!(
                "SELECT COUNT(*) FROM migration_objects
                 WHERE workspace_id = {workspace_id} AND batch_id = {row.id}"
            )
            .scalar()
            .await?
            .unwrap_or(0);
            batches.push(json!({
                "id": row.id,
                "root_batch_id": row.root_batch_id,
                "batch_kind": row.batch_kind,
                "status": row.status,
                "migration_mode": row.migration_mode,
                "cutoff_date": row.cutoff_date,
                "functional_currency": row.functional_currency,
                "timezone": row.timezone,
                "source_snapshot_sha256": row.source_snapshot_sha256,
                "object_count": object_count,
                "created_at": row.created_at,
                "updated_at": row.updated_at,
            }));
        }
        Ok(batches)
    })
    .await?;

    Ok(Json(json!({ "batches": batches })).into_response())
}

pub async fn show(
    auth: Auth<User>,
    Params(params): Params<WorkspaceMigrationBatchParam>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;
    let workspace_id = current.workspace.id;
    let batch_id = params.batch_id;
    let role = current.role;
    let actor_user_id = Some(user.id as i64);

    let detail = with_workspace_context(workspace_id, actor_user_id, role, async move |_ctx| {
        load_batch_detail(workspace_id, batch_id).await
    })
    .await?;

    Ok(Json(detail).into_response())
}

async fn load_batch_detail(workspace_id: Uuid, batch_id: Uuid) -> laravel::Result<Value> {
    let batch: Option<BatchDetailRow> = laravel::db::query!(
        "SELECT id, parent_batch_id, root_batch_id, batch_kind, status, migration_mode,
                cutoff_date::text AS cutoff_date, functional_currency, timezone,
                source_system, import_lane, source_product_region,
                source_snapshot_sha256, batch_config_json, batch_config_sha256, idempotency_key,
                terminal_chain_effect, created_at::text AS created_at, updated_at::text AS updated_at
         FROM migration_batches
         WHERE workspace_id = {workspace_id} AND id = {batch_id}"
    )
    .select_one_as()
    .await?;
    let Some(batch) = batch else {
        laravel::abort!(404, "migration batch not found");
    };

    let requires_terminal_archive_artifact = batch.batch_kind == "final_archive";
    let artifact: Option<ArtifactRow> = laravel::db::query!(
        "SELECT id, artifact_kind, filename, content_type, byte_size,
                payload_sha256, parser_version, metadata, created_at::text AS created_at
         FROM migration_source_artifacts
         WHERE workspace_id = {workspace_id} AND batch_id = {batch_id}
           AND ({requires_terminal_archive_artifact} = false OR metadata ->> 'terminal_archive' = 'true')
         ORDER BY created_at ASC, id ASC
         LIMIT 1"
    )
    .select_one_as()
    .await?;

    let operations: Vec<OperationRow> = laravel::db::query!(
        "SELECT id, operation_key, operation_type, status, attempt_count,
                failure_reason, request_sha256, result_sha256,
                created_at::text AS created_at, updated_at::text AS updated_at
         FROM migration_operations
         WHERE workspace_id = {workspace_id} AND batch_id = {batch_id}
         ORDER BY ordering_index ASC, id ASC"
    )
    .select_as()
    .await?;

    let authority: Option<AuthorityRow> = laravel::db::query!(
        "SELECT current_authoritative_system, migration_interaction_mode, parallel_run_write_policy,
                comparison_epoch, final_archive_batch_id, version
         FROM workspace_migration_states
         WHERE workspace_id = {workspace_id}"
    )
    .select_one_as()
    .await?;

    let totals: Option<InventoryTotalsRow> = laravel::db::query!(
        "SELECT COUNT(*)::bigint AS object_count,
                COUNT(*) FILTER (WHERE states.disposition = 'quarantined')::bigint AS quarantined_count,
                COUNT(*) FILTER (WHERE states.disposition = 'skipped_non_goal')::bigint AS skipped_non_goal_count
         FROM migration_objects objects
         JOIN migration_object_states states
           ON states.workspace_id = objects.workspace_id
          AND states.current_migration_object_id = objects.id
         WHERE objects.workspace_id = {workspace_id} AND objects.batch_id = {batch_id}"
    )
    .select_one_as()
    .await?;

    let by_type: Vec<InventoryTypeRow> = laravel::db::query!(
        "SELECT objects.source_object_type,
                COUNT(*)::bigint AS object_count,
                COUNT(*) FILTER (WHERE states.disposition = 'quarantined')::bigint AS quarantined_count,
                COUNT(*) FILTER (WHERE states.disposition = 'skipped_non_goal')::bigint AS skipped_non_goal_count,
                COUNT(*) FILTER (WHERE objects.presence_state = 'present')::bigint AS present_count,
                COUNT(*) FILTER (WHERE objects.presence_state <> 'present')::bigint AS not_present_count
         FROM migration_objects objects
         JOIN migration_object_states states
           ON states.workspace_id = objects.workspace_id
          AND states.current_migration_object_id = objects.id
         WHERE objects.workspace_id = {workspace_id} AND objects.batch_id = {batch_id}
         GROUP BY objects.source_object_type
         ORDER BY objects.source_object_type ASC"
    )
    .select_as()
    .await?;

    let object_rows: Vec<InventoryObjectRow> = laravel::db::query!(
        "SELECT objects.id, objects.object_identity_id, objects.source_object_type,
                objects.source_object_id, objects.presence_state, objects.payload_sha256,
                objects.canonical_payload_json, states.disposition, states.exception_reason_code
         FROM migration_objects objects
         JOIN migration_object_states states
           ON states.workspace_id = objects.workspace_id
          AND states.current_migration_object_id = objects.id
         WHERE objects.workspace_id = {workspace_id} AND objects.batch_id = {batch_id}
         ORDER BY objects.source_object_type ASC, objects.id ASC
         LIMIT {INVENTORY_PREVIEW_LIMIT}"
    )
    .select_as()
    .await?;

    let objects = object_rows
        .into_iter()
        .map(|row| {
            let summary = inventory_object_summary(&row.canonical_payload_json, &row.source_object_type);
            json!({
                "id": row.id,
                "object_identity_id": row.object_identity_id,
                "source_object_type": row.source_object_type,
                "source_object_id": row.source_object_id,
                "presence_state": row.presence_state,
                "disposition": row.disposition,
                "exception_reason_code": row.exception_reason_code,
                "payload_sha256": row.payload_sha256,
                "summary": summary,
            })
        })
        .collect::<Vec<_>>();

    let corrective_children: Vec<CorrectiveChildRow> = laravel::db::query!(
        "SELECT id, status, batch_config_json->>'remediates_verification_report_id' AS remediates_verification_report_id,
                created_at::text AS created_at
         FROM migration_batches
         WHERE workspace_id = {workspace_id} AND parent_batch_id = {batch_id}
           AND batch_kind = 'corrective_remediation'
         ORDER BY created_at ASC, id ASC"
    )
    .select_as()
    .await?;

    let batch_event_count: i64 = laravel::db::query!(
        "SELECT COUNT(*)::bigint FROM migration_batch_events
         WHERE workspace_id = {workspace_id} AND batch_id = {batch_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    let batch_events: Vec<BatchEventRow> = laravel::db::query!(
        "SELECT id, event_type, previous_status, next_status,
                previous_terminal_chain_effect, next_terminal_chain_effect,
                verification_report_id, reason, metadata, actor_type, actor_user_id,
                batch_version, created_at::text AS created_at
         FROM migration_batch_events
         WHERE workspace_id = {workspace_id} AND batch_id = {batch_id}
         ORDER BY created_at DESC, id DESC
         LIMIT 200"
    )
    .select_as()
    .await?;

    let target_link_count: i64 = laravel::db::query!(
        "SELECT COUNT(*)::bigint
         FROM migration_target_links links
         JOIN migration_objects objects
           ON objects.workspace_id = links.workspace_id
          AND objects.id = links.migration_object_id
         WHERE links.workspace_id = {workspace_id} AND objects.batch_id = {batch_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0);

    let remediation_target_link_count: i64 = laravel::db::query!(
        "SELECT COUNT(*)::bigint
         FROM migration_target_links links
         JOIN migration_objects objects
           ON objects.workspace_id = links.workspace_id
          AND objects.id = links.migration_object_id
         LEFT JOIN migration_operations operations
           ON operations.workspace_id = links.workspace_id
          AND operations.id = links.operation_id
         WHERE links.workspace_id = {workspace_id} AND objects.batch_id = {batch_id}
           AND (links.link_role LIKE '%remediat%'
                OR links.link_role LIKE '%reversal%'
                OR (links.approved_mapping_decision_id IS NOT NULL
                    AND operations.operation_type = 'apply_corrective_mapping'
                    AND (links.link_kind = 'ownership' OR links.assertion_state LIKE 'retracted%')))"
    )
    .scalar()
    .await?
    .unwrap_or(0);

    let target_links: Vec<TargetLinkRow> = laravel::db::query!(
        "SELECT links.id, links.object_identity_id, links.migration_object_id, links.link_kind,
                links.target_type, links.link_role, links.link_version, links.supersedes_link_id,
                links.account_id, links.party_id, links.tax_code_id, links.dimension_id,
                links.financial_account_id, links.journal_header_id, links.journal_line_id,
                links.ingestion_envelope_id, links.ingestion_item_id, links.reconciliation_id,
                links.statement_line_id, links.migration_exception_id, links.target_hash_sha256,
                links.target_version, links.action, links.assertion_state, links.reason,
                links.approved_mapping_decision_id, links.approved_mapping_version,
                links.approved_mapping_sha256, links.approved_mapping_dependency_sha256,
                links.operation_id, links.created_at::text AS created_at
         FROM migration_target_links links
         JOIN migration_objects objects
           ON objects.workspace_id = links.workspace_id
          AND objects.id = links.migration_object_id
         WHERE links.workspace_id = {workspace_id} AND objects.batch_id = {batch_id}
         ORDER BY links.created_at DESC, links.id DESC
         LIMIT 500"
    )
    .select_as()
    .await?;

    let totals = totals.unwrap_or(InventoryTotalsRow {
        object_count: 0,
        quarantined_count: 0,
        skipped_non_goal_count: 0,
    });
    let operation_values = operations.into_iter().map(operation_json).collect::<Vec<_>>();
    let operation = operation_values.first().cloned();

    let cutover_evidence = if matches!(batch.batch_kind.as_str(), "final_archive" | "cutover") {
        let member_rows: Vec<FinalArchiveMemberRow> = laravel::db::query!(
            "SELECT member_ordinal, member_name, sheet_name, byte_size, content_sha256, row_count,
                    canonical_headers_sha256, schema_status, inferred_object_type, object_type_basis, evidence_json,
                    created_at::text AS created_at
             FROM migration_final_archive_members
             WHERE workspace_id = {workspace_id} AND final_archive_batch_id = {batch_id}
             ORDER BY member_ordinal ASC"
        )
        .select_as()
        .await?;
        let attestation_rows: Vec<CutoverAttestationRow> = laravel::db::query!(
            "SELECT id, attestation_type, bound_artifact_id, bound_verification_report_id,
                    exact_evidence_sha256, statement, evidence_json, signer_user_id, signer_capability,
                    created_at::text AS created_at
             FROM migration_cutover_attestations
             WHERE workspace_id = {workspace_id} AND batch_id = {batch_id}
             ORDER BY created_at ASC, id ASC"
        )
        .select_as()
        .await?;
        let resolution_rows: Vec<ExceptionResolutionRow> = laravel::db::query!(
            "SELECT id, migration_exception_id, action, previous_status, next_status,
                    exact_exception_version, reason, evidence_json, actor_type, actor_user_id,
                    signer_capability, created_at::text AS created_at
             FROM migration_exception_resolutions
             WHERE workspace_id = {workspace_id} AND batch_id = {batch_id}
             ORDER BY created_at ASC, id ASC"
        )
        .select_as()
        .await?;
        let supersession_rows: Vec<FinalArchiveSupersessionRow> = laravel::db::query!(
            "SELECT id, root_batch_id, superseded_final_archive_batch_id, replacement_final_archive_batch_id,
                    superseded_artifact_id, replacement_artifact_id,
                    superseded_payload_sha256, replacement_payload_sha256,
                    superseded_canonical_snapshot_sha256, replacement_canonical_snapshot_sha256,
                    failure_verification_report_id, failure_verification_report_sha256,
                    workspace_state_event_id, actor_type, actor_user_id, actor_capability, correlation_id,
                    created_at::text AS created_at
             FROM migration_final_archive_supersessions
             WHERE workspace_id = {workspace_id}
               AND (superseded_final_archive_batch_id = {batch_id}
                    OR replacement_final_archive_batch_id = {batch_id})
             ORDER BY created_at ASC, id ASC"
        )
        .select_as()
        .await?;
        json!({
            "final_archive_members": member_rows.iter().map(|row| json!({
                "member_ordinal": row.member_ordinal,
                "member_name": row.member_name,
                "sheet_name": row.sheet_name,
                "byte_size": row.byte_size,
                "content_sha256": row.content_sha256,
                "row_count": row.row_count,
                "canonical_headers_sha256": row.canonical_headers_sha256,
                "schema_status": row.schema_status,
                "inferred_object_type": row.inferred_object_type,
                "object_type_basis": row.object_type_basis,
                "evidence_json": row.evidence_json,
                "created_at": row.created_at,
            })).collect::<Vec<_>>(),
            "attestations": attestation_rows.iter().map(|row| json!({
                "id": row.id,
                "attestation_type": row.attestation_type,
                "bound_artifact_id": row.bound_artifact_id,
                "bound_verification_report_id": row.bound_verification_report_id,
                "exact_evidence_sha256": row.exact_evidence_sha256,
                "statement": row.statement,
                "evidence_json": row.evidence_json,
                "signer_user_id": row.signer_user_id,
                "signer_capability": row.signer_capability,
                "created_at": row.created_at,
            })).collect::<Vec<_>>(),
            "exception_resolutions": resolution_rows.iter().map(|row| json!({
                "id": row.id,
                "migration_exception_id": row.migration_exception_id,
                "action": row.action,
                "previous_status": row.previous_status,
                "next_status": row.next_status,
                "exact_exception_version": row.exact_exception_version,
                "reason": row.reason,
                "evidence_json": redact_internal_parallel_comparison_sequences(&row.evidence_json),
                "actor_type": row.actor_type,
                "actor_user_id": row.actor_user_id,
                "signer_capability": row.signer_capability,
                "created_at": row.created_at,
            })).collect::<Vec<_>>(),
            "final_archive_supersessions": supersession_rows.iter().map(|row| json!({
                "id": row.id,
                "root_batch_id": row.root_batch_id,
                "superseded_final_archive_batch_id": row.superseded_final_archive_batch_id,
                "replacement_final_archive_batch_id": row.replacement_final_archive_batch_id,
                "superseded_artifact_id": row.superseded_artifact_id,
                "replacement_artifact_id": row.replacement_artifact_id,
                "superseded_payload_sha256": row.superseded_payload_sha256,
                "replacement_payload_sha256": row.replacement_payload_sha256,
                "superseded_canonical_snapshot_sha256": row.superseded_canonical_snapshot_sha256,
                "replacement_canonical_snapshot_sha256": row.replacement_canonical_snapshot_sha256,
                "failure_verification_report_id": row.failure_verification_report_id,
                "failure_verification_report_sha256": row.failure_verification_report_sha256,
                "workspace_state_event_id": row.workspace_state_event_id,
                "actor_type": row.actor_type,
                "actor_user_id": row.actor_user_id,
                "actor_capability": row.actor_capability,
                "correlation_id": row.correlation_id,
                "created_at": row.created_at,
            })).collect::<Vec<_>>(),
        })
    } else {
        Value::Null
    };

    Ok(json!({
        "batch": {
            "id": batch.id,
            "parent_batch_id": batch.parent_batch_id,
            "root_batch_id": batch.root_batch_id,
            "batch_kind": batch.batch_kind,
            "status": batch.status,
            "migration_mode": batch.migration_mode,
            "cutoff_date": batch.cutoff_date,
            "functional_currency": batch.functional_currency,
            "timezone": batch.timezone,
            "source_system": batch.source_system,
            "import_lane": batch.import_lane,
            "source_product_region": batch.source_product_region,
            "source_snapshot_sha256": batch.source_snapshot_sha256,
            "batch_config": batch.batch_config_json,
            "batch_config_sha256": batch.batch_config_sha256,
            "idempotency_key": batch.idempotency_key,
            "terminal_chain_effect": batch.terminal_chain_effect,
            "created_at": batch.created_at,
            "updated_at": batch.updated_at,
        },
        "artifact": artifact.map(|artifact| json!({
            "id": artifact.id,
            "artifact_kind": artifact.artifact_kind,
            "filename": artifact.filename,
            "content_type": artifact.content_type,
            "byte_size": artifact.byte_size,
            "payload_sha256": artifact.payload_sha256,
            "parser_version": artifact.parser_version,
            "metadata": artifact.metadata,
            "created_at": artifact.created_at,
        })),
        "operation": operation,
        "operations": operation_values,
        "corrective_children": corrective_children.into_iter().map(|row| json!({
            "id": row.id,
            "status": row.status,
            "remediates_verification_report_id": row.remediates_verification_report_id,
            "created_at": row.created_at,
        })).collect::<Vec<_>>(),
        "batch_event_count": batch_event_count,
        "batch_event_preview_limit": 200,
        "batch_events": batch_events.into_iter().map(|row| json!({
            "id": row.id,
            "event_type": row.event_type,
            "previous_status": row.previous_status,
            "next_status": row.next_status,
            "previous_terminal_chain_effect": row.previous_terminal_chain_effect,
            "next_terminal_chain_effect": row.next_terminal_chain_effect,
            "verification_report_id": row.verification_report_id,
            "reason": row.reason,
            "metadata": row.metadata,
            "actor_type": row.actor_type,
            "actor_user_id": row.actor_user_id,
            "batch_version": row.batch_version,
            "created_at": row.created_at,
        })).collect::<Vec<_>>(),
        "target_link_count": target_link_count,
        "remediation_target_link_count": remediation_target_link_count,
        "target_link_preview_limit": 500,
        "target_links": target_links.into_iter().map(target_link_json).collect::<Vec<_>>(),
        "workspace_authority": authority.map(|authority| json!({
            "current_authoritative_system": authority.current_authoritative_system,
            "migration_interaction_mode": authority.migration_interaction_mode,
            "parallel_run_write_policy": authority.parallel_run_write_policy,
            "comparison_epoch": authority.comparison_epoch,
            "final_archive_batch_id": authority.final_archive_batch_id,
            "version": authority.version,
        })),
        "cutover_evidence": cutover_evidence,
        "inventory": {
            "object_count": totals.object_count,
            "quarantined_count": totals.quarantined_count,
            "skipped_non_goal_count": totals.skipped_non_goal_count,
            "by_type": by_type,
            "objects": objects,
            "preview_limit": INVENTORY_PREVIEW_LIMIT,
        }
    }))
}

fn inventory_object_summary(payload: &Value, source_object_type: &str) -> Value {
    let mut fields = serde_json::Map::new();
    for container in ["normalized", "fields"] {
        if let Some(object) = payload.get(container).and_then(Value::as_object) {
            for (key, value) in object.iter().take(16) {
                if value.is_string() || value.is_boolean() || value.is_null() {
                    fields.insert(key.clone(), value.clone());
                }
            }
            if !fields.is_empty() {
                break;
            }
        }
    }
    let mut summary = json!({
        "source": payload.get("source").cloned().unwrap_or(Value::Null),
        "fields": Value::Object(fields),
    });
    if source_object_type == "journal_entry"
        && let Ok(Some(group_key)) = crate::migration::journal_history::grouping_key(payload)
    {
        summary["journal_group_key"] = json!(group_key);
    }
    summary
}

#[derive(laravel::db::FromRow)]
struct BatchListRow {
    id: Uuid,
    root_batch_id: Uuid,
    batch_kind: String,
    status: String,
    migration_mode: String,
    cutoff_date: String,
    functional_currency: String,
    timezone: String,
    source_snapshot_sha256: Option<String>,
    created_at: String,
    updated_at: String,
}

#[derive(laravel::db::FromRow)]
struct CorrectiveChildRow {
    id: Uuid,
    status: String,
    remediates_verification_report_id: Option<String>,
    created_at: String,
}

#[derive(laravel::db::FromRow)]
struct BatchEventRow {
    id: Uuid,
    event_type: String,
    previous_status: Option<String>,
    next_status: Option<String>,
    previous_terminal_chain_effect: Option<String>,
    next_terminal_chain_effect: Option<String>,
    verification_report_id: Option<Uuid>,
    reason: Option<String>,
    metadata: Value,
    actor_type: String,
    actor_user_id: Option<i64>,
    batch_version: i64,
    created_at: String,
}

#[derive(laravel::db::FromRow)]
struct BatchDetailRow {
    id: Uuid,
    parent_batch_id: Option<Uuid>,
    root_batch_id: Uuid,
    batch_kind: String,
    status: String,
    migration_mode: String,
    cutoff_date: String,
    functional_currency: String,
    timezone: String,
    source_system: String,
    import_lane: String,
    source_product_region: Option<String>,
    source_snapshot_sha256: Option<String>,
    batch_config_json: Value,
    batch_config_sha256: String,
    idempotency_key: String,
    terminal_chain_effect: Option<String>,
    created_at: String,
    updated_at: String,
}

#[derive(laravel::db::FromRow)]
struct ArtifactRow {
    id: Uuid,
    artifact_kind: String,
    filename: Option<String>,
    content_type: Option<String>,
    byte_size: Option<i64>,
    payload_sha256: String,
    parser_version: String,
    metadata: Value,
    created_at: String,
}

#[derive(laravel::db::FromRow)]
struct OperationRow {
    id: Uuid,
    operation_key: String,
    operation_type: String,
    status: String,
    attempt_count: i32,
    failure_reason: Option<String>,
    request_sha256: String,
    result_sha256: Option<String>,
    created_at: String,
    updated_at: String,
}

fn operation_json(operation: OperationRow) -> Value {
    json!({
        "id": operation.id,
        "operation_key": operation.operation_key,
        "operation_type": operation.operation_type,
        "status": operation.status,
        "attempt_count": operation.attempt_count,
        "failure_reason": operation.failure_reason,
        "request_sha256": operation.request_sha256,
        "result_sha256": operation.result_sha256,
        "created_at": operation.created_at,
        "updated_at": operation.updated_at,
    })
}

fn target_link_json(row: TargetLinkRow) -> Value {
    json!({
        "id": row.id,
        "object_identity_id": row.object_identity_id,
        "migration_object_id": row.migration_object_id,
        "link_kind": row.link_kind,
        "target_type": row.target_type,
        "link_role": row.link_role,
        "link_version": row.link_version,
        "supersedes_link_id": row.supersedes_link_id,
        "account_id": row.account_id,
        "party_id": row.party_id,
        "tax_code_id": row.tax_code_id,
        "dimension_id": row.dimension_id,
        "financial_account_id": row.financial_account_id,
        "journal_header_id": row.journal_header_id,
        "journal_line_id": row.journal_line_id,
        "ingestion_envelope_id": row.ingestion_envelope_id,
        "ingestion_item_id": row.ingestion_item_id,
        "reconciliation_id": row.reconciliation_id,
        "statement_line_id": row.statement_line_id,
        "migration_exception_id": row.migration_exception_id,
        "target_hash_sha256": row.target_hash_sha256,
        "target_version": row.target_version,
        "action": row.action,
        "assertion_state": row.assertion_state,
        "reason": row.reason,
        "approved_mapping_decision_id": row.approved_mapping_decision_id,
        "approved_mapping_version": row.approved_mapping_version,
        "approved_mapping_sha256": row.approved_mapping_sha256,
        "approved_mapping_dependency_sha256": row.approved_mapping_dependency_sha256,
        "operation_id": row.operation_id,
        "created_at": row.created_at,
    })
}

#[derive(laravel::db::FromRow)]
struct TargetLinkRow {
    id: Uuid,
    object_identity_id: Uuid,
    migration_object_id: Uuid,
    link_kind: String,
    target_type: String,
    link_role: String,
    link_version: i32,
    supersedes_link_id: Option<Uuid>,
    account_id: Option<Uuid>,
    party_id: Option<Uuid>,
    tax_code_id: Option<Uuid>,
    dimension_id: Option<Uuid>,
    financial_account_id: Option<Uuid>,
    journal_header_id: Option<Uuid>,
    journal_line_id: Option<Uuid>,
    ingestion_envelope_id: Option<Uuid>,
    ingestion_item_id: Option<Uuid>,
    reconciliation_id: Option<Uuid>,
    statement_line_id: Option<Uuid>,
    migration_exception_id: Option<Uuid>,
    target_hash_sha256: Option<String>,
    target_version: Option<i64>,
    action: String,
    assertion_state: String,
    reason: Option<String>,
    approved_mapping_decision_id: Option<Uuid>,
    approved_mapping_version: Option<i32>,
    approved_mapping_sha256: Option<String>,
    approved_mapping_dependency_sha256: Option<String>,
    operation_id: Option<Uuid>,
    created_at: String,
}

#[derive(laravel::db::FromRow)]
struct AuthorityRow {
    current_authoritative_system: String,
    migration_interaction_mode: String,
    parallel_run_write_policy: Option<String>,
    comparison_epoch: i64,
    final_archive_batch_id: Option<Uuid>,
    version: i64,
}

#[derive(laravel::db::FromRow)]
struct FinalArchiveSupersessionRow {
    id: Uuid,
    root_batch_id: Uuid,
    superseded_final_archive_batch_id: Uuid,
    replacement_final_archive_batch_id: Uuid,
    superseded_artifact_id: Uuid,
    replacement_artifact_id: Uuid,
    superseded_payload_sha256: String,
    replacement_payload_sha256: String,
    superseded_canonical_snapshot_sha256: String,
    replacement_canonical_snapshot_sha256: String,
    failure_verification_report_id: Uuid,
    failure_verification_report_sha256: String,
    workspace_state_event_id: Uuid,
    actor_type: String,
    actor_user_id: Option<i64>,
    actor_capability: String,
    correlation_id: Uuid,
    created_at: String,
}

#[derive(laravel::db::FromRow)]
struct FinalArchiveMemberRow {
    member_ordinal: i32,
    member_name: String,
    sheet_name: Option<String>,
    byte_size: i64,
    content_sha256: String,
    row_count: i64,
    canonical_headers_sha256: Option<String>,
    schema_status: String,
    inferred_object_type: String,
    object_type_basis: String,
    evidence_json: Value,
    created_at: String,
}

#[derive(laravel::db::FromRow)]
struct CutoverAttestationRow {
    id: Uuid,
    attestation_type: String,
    bound_artifact_id: Option<Uuid>,
    bound_verification_report_id: Option<Uuid>,
    exact_evidence_sha256: String,
    statement: String,
    evidence_json: Value,
    signer_user_id: i64,
    signer_capability: String,
    created_at: String,
}

#[derive(laravel::db::FromRow)]
struct ExceptionResolutionRow {
    id: Uuid,
    migration_exception_id: Uuid,
    action: String,
    previous_status: String,
    next_status: String,
    exact_exception_version: i64,
    reason: String,
    evidence_json: Value,
    actor_type: String,
    actor_user_id: Option<i64>,
    signer_capability: String,
    created_at: String,
}

#[derive(laravel::db::FromRow)]
struct InventoryTotalsRow {
    object_count: i64,
    quarantined_count: i64,
    skipped_non_goal_count: i64,
}

#[derive(laravel::db::FromRow, serde::Serialize)]
struct InventoryTypeRow {
    source_object_type: String,
    object_count: i64,
    quarantined_count: i64,
    skipped_non_goal_count: i64,
    present_count: i64,
    not_present_count: i64,
}

#[derive(laravel::db::FromRow)]
struct InventoryObjectRow {
    id: Uuid,
    object_identity_id: Uuid,
    source_object_type: String,
    source_object_id: Option<String>,
    presence_state: String,
    payload_sha256: String,
    canonical_payload_json: Value,
    disposition: String,
    exception_reason_code: Option<String>,
}
