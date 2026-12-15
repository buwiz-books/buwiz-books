use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use laravel::auth::{Auth, Authorizable};
use laravel::http::{IntoResponse, Json, Request, Response, StatusCode};
use laravel::prelude::Params;
use laravel::str::Uuid;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::http::handlers::workspaces::current_workspace;
use crate::http::json::parse_json;
use crate::migration::cutover::{
    CommitCutoverInput, CutoverAttestationInput, ExceptionResolutionInput, FinalArchiveImportInput,
    MigrationCutoverService, StartCutoverInput,
};
use crate::models::{User, WorkspacePolicy, WorkspaceRole};
use crate::tenancy::with_workspace_context;

#[derive(Deserialize)]
pub struct WorkspaceMigrationBatchParam {
    #[allow(dead_code)]
    slug: String,
    batch_id: Uuid,
}

#[derive(Deserialize)]
pub struct WorkspaceMigrationExceptionParam {
    #[allow(dead_code)]
    slug: String,
    exception_id: Uuid,
}

#[derive(Deserialize)]
pub struct StartCutoverPayload {
    pub root_batch_id: Uuid,
    pub idempotency_key: String,
}

#[derive(Deserialize)]
pub struct FinalArchiveImportPayload {
    pub filename: String,
    #[serde(default)]
    pub content_type: Option<String>,
    pub content_base64: String,
    pub idempotency_key: String,
}

#[derive(Deserialize)]
pub struct FinalArchiveSupersessionPayload {
    pub filename: String,
    #[serde(default)]
    pub content_type: Option<String>,
    pub content_base64: String,
    pub superseded_final_archive_batch_id: Uuid,
    pub idempotency_key: String,
}

#[derive(Deserialize)]
pub struct CutoverAttestationPayload {
    pub attestation_type: String,
    pub statement: String,
    #[serde(default)]
    pub evidence_json: Value,
    pub idempotency_key: String,
    #[serde(default)]
    pub bound_artifact_id: Option<Uuid>,
    #[serde(default)]
    pub bound_verification_report_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct ExceptionResolutionPayload {
    pub action: String,
    pub exact_exception_version: i64,
    pub reason: String,
    #[serde(default)]
    pub evidence_json: Value,
    pub idempotency_key: String,
}

#[derive(Deserialize)]
pub struct CommitCutoverPayload {
    pub nonce: String,
    pub final_verification_report_id: Uuid,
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
    } else if err.status() == StatusCode::FORBIDDEN {
        Ok((StatusCode::FORBIDDEN, Json(json!({ "message": err.to_string() }))).into_response())
    } else {
        Err(err)
    }
}

async fn authorized_context(
    auth: Auth<User>,
    request: &Request,
) -> laravel::Result<(User, crate::models::Workspace, WorkspaceRole)> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(request)?;
    user.authorize(WorkspacePolicy::manage_migration, &current.workspace)
        .await?;
    Ok((user, current.workspace, current.role))
}

pub async fn store_cutover(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let (user, workspace, role) = authorized_context(auth, &request).await?;
    let payload: StartCutoverPayload = parse_json(&request)?;
    let input = StartCutoverInput {
        workspace_id: workspace.id,
        root_batch_id: payload.root_batch_id,
        actor_user_id: user.id as i64,
        idempotency_key: payload.idempotency_key,
    };
    let workspace_id = workspace.id;
    let actor_user_id = user.id as i64;
    let result = with_workspace_context(workspace_id, Some(actor_user_id), role, async move |_ctx| {
        MigrationCutoverService::start_cutover(input).await
    })
    .await;
    match result {
        Ok(cutover) => {
            let status = if cutover.idempotent_replay {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            Ok((status, Json(json!({ "cutover": cutover }))).into_response())
        }
        Err(err) => service_error_response(err),
    }
}

pub async fn store_final_archive_import(
    auth: Auth<User>,
    Params(params): Params<WorkspaceMigrationBatchParam>,
    request: Request,
) -> laravel::Result<Response> {
    let (user, workspace, role) = authorized_context(auth, &request).await?;
    let payload: FinalArchiveImportPayload = parse_json(&request)?;
    let bytes = match BASE64.decode(payload.content_base64.as_bytes()) {
        Ok(bytes) => bytes,
        Err(_) => laravel::abort!(422, "content_base64 is not valid base64"),
    };
    let input = FinalArchiveImportInput {
        workspace_id: workspace.id,
        root_batch_id: params.batch_id,
        actor_user_id: user.id as i64,
        filename: payload.filename,
        content_type: payload.content_type,
        bytes,
        idempotency_key: payload.idempotency_key,
        supersedes_final_archive_batch_id: None,
    };
    let workspace_id = workspace.id;
    let actor_user_id = user.id as i64;
    let result = with_workspace_context(workspace_id, Some(actor_user_id), role, async move |_ctx| {
        MigrationCutoverService::import_final_archive(input).await
    })
    .await;
    match result {
        Ok(import) => {
            let status = if import.idempotent_replay {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            Ok((status, Json(json!({ "final_archive_import": import }))).into_response())
        }
        Err(err) => service_error_response(err),
    }
}

pub async fn store_final_archive_supersession(
    auth: Auth<User>,
    Params(params): Params<WorkspaceMigrationBatchParam>,
    request: Request,
) -> laravel::Result<Response> {
    let (user, workspace, role) = authorized_context(auth, &request).await?;
    let payload: FinalArchiveSupersessionPayload = parse_json(&request)?;
    let bytes = match BASE64.decode(payload.content_base64.as_bytes()) {
        Ok(bytes) => bytes,
        Err(_) => laravel::abort!(422, "content_base64 is not valid base64"),
    };
    let input = FinalArchiveImportInput {
        workspace_id: workspace.id,
        root_batch_id: params.batch_id,
        actor_user_id: user.id as i64,
        filename: payload.filename,
        content_type: payload.content_type,
        bytes,
        idempotency_key: payload.idempotency_key,
        supersedes_final_archive_batch_id: Some(payload.superseded_final_archive_batch_id),
    };
    let workspace_id = workspace.id;
    let actor_user_id = user.id as i64;
    let result = with_workspace_context(workspace_id, Some(actor_user_id), role, async move |_ctx| {
        MigrationCutoverService::import_final_archive(input).await
    })
    .await;
    match result {
        Ok(import) => {
            let status = if import.idempotent_replay {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            Ok((status, Json(json!({ "final_archive_supersession": import }))).into_response())
        }
        Err(err) => service_error_response(err),
    }
}

pub async fn store_attestation(
    auth: Auth<User>,
    Params(params): Params<WorkspaceMigrationBatchParam>,
    request: Request,
) -> laravel::Result<Response> {
    let (user, workspace, role) = authorized_context(auth, &request).await?;
    let payload: CutoverAttestationPayload = parse_json(&request)?;
    let input = CutoverAttestationInput {
        workspace_id: workspace.id,
        batch_id: params.batch_id,
        actor_user_id: user.id as i64,
        attestation_type: payload.attestation_type,
        statement: payload.statement,
        evidence_json: payload.evidence_json,
        idempotency_key: payload.idempotency_key,
        bound_artifact_id: payload.bound_artifact_id,
        bound_verification_report_id: payload.bound_verification_report_id,
    };
    let workspace_id = workspace.id;
    let actor_user_id = user.id as i64;
    let result = with_workspace_context(workspace_id, Some(actor_user_id), role, async move |_ctx| {
        MigrationCutoverService::attest(input).await
    })
    .await;
    match result {
        Ok(attestation) => {
            let status = if attestation.idempotent_replay {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            Ok((status, Json(json!({ "attestation": attestation }))).into_response())
        }
        Err(err) => service_error_response(err),
    }
}

pub async fn store_exception_resolution(
    auth: Auth<User>,
    Params(params): Params<WorkspaceMigrationExceptionParam>,
    request: Request,
) -> laravel::Result<Response> {
    let (user, workspace, role) = authorized_context(auth, &request).await?;
    let payload: ExceptionResolutionPayload = parse_json(&request)?;
    let input = ExceptionResolutionInput {
        workspace_id: workspace.id,
        migration_exception_id: params.exception_id,
        actor_user_id: user.id as i64,
        action: payload.action,
        exact_exception_version: payload.exact_exception_version,
        reason: payload.reason,
        evidence_json: payload.evidence_json,
        idempotency_key: payload.idempotency_key,
    };
    let workspace_id = workspace.id;
    let actor_user_id = user.id as i64;
    let result = with_workspace_context(workspace_id, Some(actor_user_id), role, async move |_ctx| {
        MigrationCutoverService::resolve_exception(input).await
    })
    .await;
    match result {
        Ok(resolution) => {
            let status = if resolution.idempotent_replay {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            Ok((status, Json(json!({ "exception_resolution": resolution }))).into_response())
        }
        Err(err) => service_error_response(err),
    }
}

pub async fn store_commit(
    auth: Auth<User>,
    Params(params): Params<WorkspaceMigrationBatchParam>,
    request: Request,
) -> laravel::Result<Response> {
    let (user, workspace, role) = authorized_context(auth, &request).await?;
    let payload: CommitCutoverPayload = parse_json(&request)?;
    let input = CommitCutoverInput {
        workspace_id: workspace.id,
        cutover_batch_id: params.batch_id,
        actor_user_id: user.id as i64,
        nonce: payload.nonce,
        final_verification_report_id: payload.final_verification_report_id,
    };
    let workspace_id = workspace.id;
    let actor_user_id = user.id as i64;
    let result = with_workspace_context(workspace_id, Some(actor_user_id), role, async move |_ctx| {
        MigrationCutoverService::commit_cutover(input).await
    })
    .await;
    match result {
        Ok(commit) => {
            let status = if commit.idempotent_replay {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            Ok((status, Json(json!({ "cutover_commit": commit }))).into_response())
        }
        Err(err) => service_error_response(err),
    }
}
