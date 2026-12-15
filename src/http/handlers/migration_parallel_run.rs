use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use laravel::auth::{Auth, Authorizable};
use laravel::db;
use laravel::http::{IntoResponse, Json, Request, Response, StatusCode};
use laravel::prelude::Params;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::accounting::parse_import_date;
use crate::http::handlers::workspaces::current_workspace;
use crate::http::json::parse_json;
use crate::migration::parallel_run::{
    DeltaRefreshImportInput, MigrationParallelRunService, ParallelComparisonInput, ShadowParallelActivationInput,
};
use crate::migration::recovery_projection::load_exception_recovery_projection;
use crate::migration::redact_internal_parallel_comparison_sequences;
use crate::models::{User, WorkspacePolicy};
use crate::tenancy::with_workspace_context;

#[derive(Deserialize)]
pub struct WorkspaceMigrationBatchParam {
    #[allow(dead_code)]
    slug: String,
    batch_id: Uuid,
}

#[derive(Deserialize)]
pub struct WorkspaceParallelComparisonParam {
    #[allow(dead_code)]
    slug: String,
    comparison_id: Uuid,
}

#[derive(Deserialize)]
pub struct StoreDeltaRefreshImportPayload {
    pub filename: String,
    #[serde(default)]
    pub content_type: Option<String>,
    pub content_base64: String,
    pub idempotency_key: String,
    #[serde(default)]
    pub operation_scope_key: Option<String>,
    pub operation_window_start: String,
    pub operation_window_end: String,
}

#[derive(Deserialize)]
pub struct StoreParallelComparisonPayload {
    #[serde(default)]
    pub currency_code: Option<String>,
    #[serde(default)]
    pub financial_account_id: Option<Uuid>,
}

fn parse_iso_date(raw: &str, field: &str) -> Result<Date, String> {
    parse_import_date(raw, "YYYY-MM-DD").map_err(|message| format!("{field}: {message}"))
}

fn service_error_response(err: laravel::Error) -> laravel::Result<Response> {
    if err.status() == StatusCode::CONFLICT {
        Ok((StatusCode::CONFLICT, Json(json!({ "message": err.to_string() }))).into_response())
    } else if err.status() == StatusCode::UNPROCESSABLE_ENTITY {
        Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": err.to_string() })),
        )
            .into_response())
    } else if err.status() == StatusCode::NOT_FOUND {
        Ok((StatusCode::NOT_FOUND, Json(json!({ "message": err.to_string() }))).into_response())
    } else {
        Err(err)
    }
}

pub async fn store_activation(
    auth: Auth<User>,
    Params(params): Params<WorkspaceMigrationBatchParam>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::manage_migration, &current.workspace)
        .await?;
    let input = ShadowParallelActivationInput {
        workspace_id: current.workspace.id,
        root_batch_id: params.batch_id,
        actor_user_id: user.id as i64,
    };
    let workspace_id = current.workspace.id;
    let actor_user_id = user.id as i64;
    let role = current.role;
    let result = with_workspace_context(workspace_id, Some(actor_user_id), role, async move |_ctx| {
        MigrationParallelRunService::activate_shadow_parallel(input).await
    })
    .await;
    match result {
        Ok(activation) => {
            let status = if activation.idempotent_replay {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            Ok((status, Json(json!({ "parallel_activation": activation }))).into_response())
        }
        Err(err) => service_error_response(err),
    }
}

pub async fn store_delta_import(
    auth: Auth<User>,
    Params(params): Params<WorkspaceMigrationBatchParam>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::manage_migration, &current.workspace)
        .await?;
    let payload: StoreDeltaRefreshImportPayload = parse_json(&request)?;
    let bytes = match BASE64.decode(payload.content_base64.as_bytes()) {
        Ok(bytes) => bytes,
        Err(_) => laravel::abort!(422, "content_base64 is not valid base64"),
    };
    let window_start = match parse_iso_date(&payload.operation_window_start, "operation_window_start") {
        Ok(date) => date,
        Err(message) => laravel::abort!(422, message),
    };
    let window_end = match parse_iso_date(&payload.operation_window_end, "operation_window_end") {
        Ok(date) => date,
        Err(message) => laravel::abort!(422, message),
    };
    let input = DeltaRefreshImportInput {
        workspace_id: current.workspace.id,
        root_batch_id: params.batch_id,
        actor_user_id: user.id as i64,
        filename: payload.filename,
        content_type: payload.content_type,
        bytes,
        idempotency_key: payload.idempotency_key,
        operation_scope_key: payload.operation_scope_key,
        operation_window_start: window_start,
        operation_window_end: window_end,
    };
    let workspace_id = current.workspace.id;
    let actor_user_id = user.id as i64;
    let role = current.role;
    let result = with_workspace_context(workspace_id, Some(actor_user_id), role, async move |_ctx| {
        MigrationParallelRunService::import_delta_refresh(input).await
    })
    .await;
    match result {
        Ok(import) => {
            let status = if import.idempotent_replay {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            Ok((status, Json(json!({ "delta_import": import }))).into_response())
        }
        Err(err) => service_error_response(err),
    }
}

pub async fn store_comparison(
    auth: Auth<User>,
    Params(params): Params<WorkspaceMigrationBatchParam>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::manage_migration, &current.workspace)
        .await?;
    let payload: StoreParallelComparisonPayload = parse_json(&request)?;
    let input = ParallelComparisonInput {
        workspace_id: current.workspace.id,
        delta_batch_id: params.batch_id,
        actor_user_id: user.id as i64,
        currency_code: payload.currency_code,
        financial_account_id: payload.financial_account_id,
    };
    let workspace_id = current.workspace.id;
    let actor_user_id = user.id as i64;
    let role = current.role;
    let result = with_workspace_context(workspace_id, Some(actor_user_id), role, async move |_ctx| {
        MigrationParallelRunService::compare_parallel_period(input).await
    })
    .await;
    match result {
        Ok(comparison) => {
            let status = if comparison.idempotent_replay {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            Ok((status, Json(json!({ "parallel_comparison": comparison }))).into_response())
        }
        Err(err) => service_error_response(err),
    }
}

#[derive(db::FromRow)]
struct ParallelComparisonListRow {
    id: Uuid,
    delta_batch_id: Uuid,
    operation_scope_key: String,
    comparison_period_start: Date,
    comparison_period_end: Date,
    currency_code: String,
    financial_account_id: Option<Uuid>,
    comparison_epoch: i64,
    root_chain_sequence: i64,
    parallel_run_write_policy: String,
    drift_classification: String,
    journal_count_delta: Option<i64>,
    bank_transaction_count_delta: Option<i64>,
    canonical_comparison_sha256: String,
    coverage_completeness: Value,
    exception_count: i64,
}

fn parallel_coverage_summary(coverage: &Value) -> Value {
    let object_families = coverage.get("object_families").cloned().unwrap_or(Value::Null);
    let watermark = coverage.get("watermark").cloned().unwrap_or(Value::Null);
    json!({
        "object_families": {
            "complete": object_families.get("complete").cloned().unwrap_or(Value::Null),
            "required_transaction_object_types": object_families.get("required_transaction_object_types").cloned().unwrap_or(Value::Null),
            "recognized_object_types": object_families.get("recognized_object_types").cloned().unwrap_or(Value::Null),
            "missing_transaction_object_types": object_families.get("missing_transaction_object_types").cloned().unwrap_or(Value::Null),
            "member_metadata_present": object_families.get("member_metadata_present").cloned().unwrap_or(Value::Null),
            "member_metadata_complete": object_families.get("member_metadata_complete").cloned().unwrap_or(Value::Null),
            "declared_member_count": object_families.get("declared_member_count").cloned().unwrap_or(Value::Null),
            "invalid_core_schema_member_count": object_families.get("invalid_core_schema_member_count").cloned().unwrap_or(Value::Null),
        },
        "watermark": {
            "complete": watermark.get("complete").cloned().unwrap_or(Value::Null),
            "window_count": watermark.get("window_count").cloned().unwrap_or(Value::Null),
            "gap_count": watermark.get("gap_count").cloned().unwrap_or(Value::Null),
            "overlap_count": watermark.get("overlap_count").cloned().unwrap_or(Value::Null),
            "first_window_start": watermark.get("first_window_start").cloned().unwrap_or(Value::Null),
            "latest_window_end": watermark.get("latest_window_end").cloned().unwrap_or(Value::Null),
        }
    })
}

pub async fn index_comparisons(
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
    let role = current.role;
    let batch_id = params.batch_id;
    let rows = with_workspace_context(workspace_id, Some(user.id as i64), role, async move |_ctx| {
        db::query!(
            "SELECT comparisons.id, delta_batches.id AS delta_batch_id, delta_batches.operation_scope_key,
                    comparisons.comparison_period_start, comparisons.comparison_period_end, comparisons.currency_code,
                    comparisons.financial_account_id, comparisons.comparison_epoch, comparison_ordinals.root_chain_sequence, comparisons.parallel_run_write_policy,
                    comparisons.drift_classification, comparisons.journal_count_delta,
                    comparisons.bank_transaction_count_delta, comparisons.canonical_comparison_sha256,
                    comparisons.canonical_deltas_json->'coverage_completeness' AS coverage_completeness,
                    (SELECT COUNT(*)::bigint FROM migration_parallel_comparison_exceptions exception_links
                      WHERE exception_links.workspace_id = comparisons.workspace_id
                        AND exception_links.comparison_id = comparisons.id) AS exception_count
             FROM migration_parallel_run_comparisons comparisons
             JOIN (
                 SELECT workspace_id, id,
                        row_number() OVER (
                            PARTITION BY workspace_id, root_batch_id
                            ORDER BY comparison_sequence ASC, id ASC
                        ) AS root_chain_sequence
                 FROM migration_parallel_run_comparisons
             ) comparison_ordinals
               ON comparison_ordinals.workspace_id = comparisons.workspace_id
              AND comparison_ordinals.id = comparisons.id
             JOIN migration_source_artifacts quickbooks_artifacts
               ON quickbooks_artifacts.workspace_id = comparisons.workspace_id
              AND quickbooks_artifacts.id = comparisons.quickbooks_snapshot_artifact_id
             JOIN migration_batches delta_batches
               ON delta_batches.workspace_id = comparisons.workspace_id
              AND delta_batches.id = quickbooks_artifacts.batch_id
             WHERE comparisons.workspace_id = {workspace_id}
               AND (
                   comparisons.root_batch_id = {batch_id}
                   OR EXISTS (
                       SELECT 1 FROM migration_source_artifacts artifacts
                       WHERE artifacts.workspace_id = comparisons.workspace_id
                         AND artifacts.id = comparisons.quickbooks_snapshot_artifact_id
                         AND artifacts.batch_id = {batch_id}
                   )
               )
             ORDER BY comparisons.comparison_period_start ASC, comparisons.comparison_epoch ASC, comparisons.created_at ASC, comparisons.id ASC"
        )
        .select_as::<ParallelComparisonListRow>()
        .await
    })
    .await?;
    let comparisons = rows
        .into_iter()
        .map(|row| {
            json!({
                "id": row.id,
                "delta_batch_id": row.delta_batch_id,
                "operation_scope_key": row.operation_scope_key,
                "comparison_period_start": row.comparison_period_start.to_string(),
                "comparison_period_end": row.comparison_period_end.to_string(),
                "currency_code": row.currency_code,
                "financial_account_id": row.financial_account_id,
                "comparison_epoch": row.comparison_epoch,
                "root_chain_sequence": row.root_chain_sequence,
                "parallel_run_write_policy": row.parallel_run_write_policy,
                "drift_classification": row.drift_classification,
                "journal_count_delta": row.journal_count_delta,
                "bank_transaction_count_delta": row.bank_transaction_count_delta,
                "canonical_comparison_sha256": row.canonical_comparison_sha256,
                "coverage_completeness": parallel_coverage_summary(&row.coverage_completeness),
                "exception_count": row.exception_count,
                "authoritative_system": "quickbooks_online",
                "books_system_role": "shadow",
            })
        })
        .collect::<Vec<_>>();
    Ok(Json(json!({ "parallel_comparisons": comparisons })).into_response())
}

pub async fn show_comparison(
    auth: Auth<User>,
    Params(params): Params<WorkspaceParallelComparisonParam>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;
    let workspace_id = current.workspace.id;
    let role = current.role;
    let comparison_id = params.comparison_id;

    #[derive(db::FromRow)]
    struct ParallelComparisonDetailRow {
        canonical_deltas_json: Value,
        canonical_comparison_sha256: String,
        root_chain_sequence: i64,
        comparison_period_start: Date,
        comparison_period_end: Date,
        currency_code: String,
        financial_account_id: Option<Uuid>,
        drift_classification: String,
        root_batch_id: Uuid,
        delta_batch_id: Uuid,
        operation_scope_key: String,
    }

    let comparison = with_workspace_context(workspace_id, Some(user.id as i64), role, async move |_ctx| {
        db::query!(
            "SELECT comparisons.canonical_deltas_json, comparisons.canonical_comparison_sha256,
                    comparison_ordinals.root_chain_sequence, comparisons.comparison_period_start, comparisons.comparison_period_end,
                    comparisons.currency_code, comparisons.financial_account_id, comparisons.drift_classification,
                    comparisons.root_batch_id, delta_batches.id AS delta_batch_id, delta_batches.operation_scope_key
             FROM migration_parallel_run_comparisons comparisons
             JOIN (
                 SELECT workspace_id, id,
                        row_number() OVER (
                            PARTITION BY workspace_id, root_batch_id
                            ORDER BY comparison_sequence ASC, id ASC
                        ) AS root_chain_sequence
                 FROM migration_parallel_run_comparisons
             ) comparison_ordinals
               ON comparison_ordinals.workspace_id = comparisons.workspace_id
              AND comparison_ordinals.id = comparisons.id
             JOIN migration_source_artifacts quickbooks_artifacts
               ON quickbooks_artifacts.workspace_id = comparisons.workspace_id
              AND quickbooks_artifacts.id = comparisons.quickbooks_snapshot_artifact_id
             JOIN migration_batches delta_batches
               ON delta_batches.workspace_id = comparisons.workspace_id
              AND delta_batches.id = quickbooks_artifacts.batch_id
             WHERE comparisons.workspace_id = {workspace_id} AND comparisons.id = {comparison_id}"
        )
        .select_one_as::<ParallelComparisonDetailRow>()
        .await
    })
    .await?;
    let Some(comparison) = comparison else {
        laravel::abort!(404, "parallel comparison not found");
    };

    #[derive(db::FromRow)]
    struct ParallelExceptionRow {
        id: Uuid,
        batch_id: Uuid,
        root_batch_id: Uuid,
        verification_report_id: Option<Uuid>,
        verification_report_sha256: Option<String>,
        verification_report_overall_result: Option<String>,
        version: i64,
        resolution_evidence_json: Option<Value>,
        linked_parallel_comparisons: Value,
        severity: String,
        reason_code: String,
        status: String,
        owner_explanation: String,
        object_identity_id: Option<Uuid>,
        migration_object_id: Option<Uuid>,
        created_at: String,
        age_seconds: i64,
    }

    let exception_rows = with_workspace_context(workspace_id, Some(user.id as i64), role, async move |_ctx| {
        let rows: Vec<ParallelExceptionRow> = db::query!(
            "SELECT exceptions.id, exceptions.batch_id, batches.root_batch_id,
                    exceptions.verification_report_id, reports.report_sha256 AS verification_report_sha256,
                    reports.overall_result AS verification_report_overall_result,
                    exceptions.version, exceptions.resolution_evidence_json,
                    COALESCE(linked.parallel_comparisons, '[]'::jsonb) AS linked_parallel_comparisons,
                    exceptions.severity, exceptions.reason_code,
                    exceptions.status, exceptions.owner_explanation, exceptions.object_identity_id,
                    exceptions.migration_object_id, exceptions.created_at::text AS created_at,
                    EXTRACT(EPOCH FROM now() - exceptions.created_at)::bigint AS age_seconds
             FROM migration_parallel_comparison_exceptions links
             JOIN migration_exceptions exceptions
               ON exceptions.workspace_id = links.workspace_id
              AND exceptions.id = links.migration_exception_id
             JOIN migration_batches batches
               ON batches.workspace_id = exceptions.workspace_id
              AND batches.id = exceptions.batch_id
             LEFT JOIN migration_verification_reports reports
               ON reports.workspace_id = exceptions.workspace_id
              AND reports.id = exceptions.verification_report_id
             LEFT JOIN LATERAL (
                 SELECT jsonb_agg(
                     jsonb_build_object(
                         'comparison_id', comparisons.id,
                         'canonical_comparison_sha256', comparisons.canonical_comparison_sha256,
                         'root_chain_sequence', comparison_ordinals.root_chain_sequence,
                         'comparison_period_start', comparisons.comparison_period_start,
                         'comparison_period_end', comparisons.comparison_period_end,
                         'currency_code', comparisons.currency_code,
                         'financial_account_id', comparisons.financial_account_id,
                         'drift_classification', comparisons.drift_classification,
                         'coverage_object_families_complete', COALESCE((comparisons.canonical_deltas_json -> 'coverage_completeness' -> 'object_families' ->> 'complete')::boolean, FALSE),
                         'coverage_watermark_complete', COALESCE((comparisons.canonical_deltas_json -> 'coverage_completeness' -> 'watermark' ->> 'complete')::boolean, FALSE),
                         'acceptance_evidence_eligible', (
                             comparisons.drift_classification IN ('source_change', 'target_correction')
                             AND COALESCE((comparisons.canonical_deltas_json -> 'coverage_completeness' -> 'object_families' ->> 'complete')::boolean, FALSE)
                             AND COALESCE((comparisons.canonical_deltas_json -> 'coverage_completeness' -> 'watermark' ->> 'complete')::boolean, FALSE)
                         )
                     ) ORDER BY comparison_ordinals.root_chain_sequence ASC, comparisons.id ASC
                 ) AS parallel_comparisons
                 FROM migration_parallel_comparison_exceptions evidence_links
                 JOIN migration_parallel_run_comparisons comparisons
                   ON comparisons.workspace_id = evidence_links.workspace_id
                  AND comparisons.id = evidence_links.comparison_id
                 JOIN (
                     SELECT workspace_id, id,
                            row_number() OVER (
                                PARTITION BY workspace_id, root_batch_id
                                ORDER BY comparison_sequence ASC, id ASC
                            ) AS root_chain_sequence
                     FROM migration_parallel_run_comparisons
                 ) comparison_ordinals
                   ON comparison_ordinals.workspace_id = comparisons.workspace_id
                  AND comparison_ordinals.id = comparisons.id
                 WHERE evidence_links.workspace_id = exceptions.workspace_id
                   AND evidence_links.migration_exception_id = exceptions.id
             ) linked ON TRUE
             WHERE links.workspace_id = {workspace_id} AND links.comparison_id = {comparison_id}
             ORDER BY exceptions.created_at ASC, exceptions.id ASC"
        )
        .select_as::<ParallelExceptionRow>()
        .await?;


        let mut projected_rows = Vec::with_capacity(rows.len());
        for row in rows {
            let verification_report = match (
                row.verification_report_id,
                row.verification_report_sha256.clone(),
                row.verification_report_overall_result.clone(),
            ) {
                (Some(report_id), Some(report_sha256), Some(overall_result)) => json!({
                    "verification_report_id": report_id,
                    "report_sha256": report_sha256,
                    "overall_result": overall_result,
                }),
                _ => Value::Null,
            };
            let linked_exact_evidence = json!({
                "parallel_comparisons": row.linked_parallel_comparisons,
                "verification_report": verification_report,
            });
            let recovery = load_exception_recovery_projection(workspace_id, row.id, &linked_exact_evidence).await?;
            projected_rows.push((row, linked_exact_evidence, recovery));
        }
        Ok::<Vec<_>, laravel::Error>(projected_rows)
    })
    .await?;
    let exceptions = exception_rows
        .into_iter()
        .map(|(row, linked_exact_evidence, recovery)| {
            let verification_report_sha256 = row.verification_report_sha256.clone();
            json!({
                "id": row.id,
                "batch_id": row.batch_id,
                "root_batch_id": row.root_batch_id,
                "verification_report_id": row.verification_report_id,
                "verification_report_sha256": verification_report_sha256,
                "version": row.version,
                "resolution_evidence": row
                    .resolution_evidence_json
                    .as_ref()
                    .map(redact_internal_parallel_comparison_sequences),
                "linked_exact_evidence": linked_exact_evidence,
                "acceptance_eligibility": recovery.acceptance_eligibility,
                "resolution_candidates": recovery.resolution_candidates,
                "severity": row.severity,
                "reason_code": row.reason_code,
                "status": row.status,
                "owner_explanation": row.owner_explanation,
                "object_identity_id": row.object_identity_id,
                "migration_object_id": row.migration_object_id,
                "created_at": row.created_at,
                "age_seconds": row.age_seconds,
            })
        })
        .collect::<Vec<_>>();

    Ok(Json(json!({
        "parallel_comparison": {
            "id": comparison_id,
            "root_batch_id": comparison.root_batch_id,
            "delta_batch_id": comparison.delta_batch_id,
            "operation_scope_key": comparison.operation_scope_key,
            "comparison_period_start": comparison.comparison_period_start.to_string(),
            "comparison_period_end": comparison.comparison_period_end.to_string(),
            "currency_code": comparison.currency_code,
            "financial_account_id": comparison.financial_account_id,
            "root_chain_sequence": comparison.root_chain_sequence,
            "drift_classification": comparison.drift_classification,
            "canonical_comparison_sha256": comparison.canonical_comparison_sha256,
            "canonical_deltas_json": comparison.canonical_deltas_json,
            "exceptions": exceptions,
            "authoritative_system": "quickbooks_online",
            "books_system_role": "shadow",
        }
    }))
    .into_response())
}
