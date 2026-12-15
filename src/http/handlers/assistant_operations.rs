use laravel::auth::{Auth, Authorizable};
use laravel::http::{IntoResponse, Json, Request, Response};
use serde_json::json;

use super::workspaces::current_workspace;
use crate::assistant::tmp::books_registry;
use crate::models::{User, WorkspacePolicy};

pub async fn index(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::draft_journals, &current.workspace)
        .await?;

    let operations = books_registry().permitted_for_role(current.role);
    Ok(Json(json!({
        "version": 1,
        "operations": operations,
    }))
    .into_response())
}
