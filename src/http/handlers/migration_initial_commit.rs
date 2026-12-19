use laravel::auth::{Auth, Authorizable};
use laravel::http::{IntoResponse, Json, Request, Response, StatusCode};
use laravel::prelude::Params;
use laravel::str::Uuid;
use serde::Deserialize;
use serde_json::json;

use crate::http::handlers::workspaces::current_workspace;
use crate::http::json::parse_json;
use crate::migration::initial_commit::{InitialCommitApprovalInput, MigrationInitialCommitService};
use crate::models::{User, WorkspacePolicy};
use crate::tenancy::with_workspace_context;

#[derive(Deserialize)]
pub struct WorkspaceMigrationBatchParam {
    #[allow(dead_code)]
    slug: String,
    batch_id: Uuid,
}

#[derive(Deserialize)]
pub struct InitialCommitApprovalPayload {
    pub pre_commit_verification_report_id: Uuid,
    pub approval_hash: String,
    pub explicit_approval: bool,
    #[serde(default)]
    pub approval_note: Option<String>,
}

fn error_response(err: laravel::Error) -> laravel::Result<Response> {
    match err.status() {
        StatusCode::FORBIDDEN => {
            Ok((StatusCode::FORBIDDEN, Json(json!({ "message": err.to_string() }))).into_response())
        }
        StatusCode::CONFLICT => Ok((StatusCode::CONFLICT, Json(json!({ "message": err.to_string() }))).into_response()),
        StatusCode::UNPROCESSABLE_ENTITY => Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "message": err.to_string() })),
        )
            .into_response()),
        StatusCode::NOT_FOUND => {
            Ok((StatusCode::NOT_FOUND, Json(json!({ "message": err.to_string() }))).into_response())
        }
        _ => Err(err),
    }
}

pub async fn preview(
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
    let actor_user_id = user.id as i64;
    let role = current.role;

    let result = with_workspace_context(workspace_id, Some(actor_user_id), role, async move |_ctx| {
        MigrationInitialCommitService::preview(workspace_id, params.batch_id).await
    })
    .await;

    match result {
        Ok(preview) => Ok((StatusCode::OK, Json(json!({ "preview": preview }))).into_response()),
        Err(err) => error_response(err),
    }
}

pub async fn store(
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
    let payload: InitialCommitApprovalPayload = parse_json(&request)?;
    let input = InitialCommitApprovalInput {
        workspace_id: current.workspace.id,
        batch_id: params.batch_id,
        actor_user_id: user.id as i64,
        pre_commit_verification_report_id: payload.pre_commit_verification_report_id,
        approval_hash: payload.approval_hash,
        explicit_approval: payload.explicit_approval,
        approval_note: payload.approval_note,
    };

    match MigrationInitialCommitService::commit(input, current.role).await {
        Ok(commit) => {
            let status = if commit.idempotent_replay {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            Ok((status, Json(json!({ "commit": commit }))).into_response())
        }
        Err(err) => error_response(err),
    }
}
