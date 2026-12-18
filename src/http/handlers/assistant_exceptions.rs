use laravel::auth::{Auth, Authorizable};
use laravel::http::{Request, Response};

use super::assistant::private_json;
use super::workspaces::current_workspace;
use crate::assistant::exceptions;
use crate::models::{User, WorkspacePolicy};

/// `GET /w/{slug}/assistant/exceptions`
///
/// Read-only Books exception overview with exact full server counts and `source_id` grouping.
/// Executes pure SQL queries with zero AI model calls.
pub async fn index(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::draft_journals, &current.workspace)
        .await?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;

    let actor_id = i64::try_from(user.id).map_err(|_| laravel::Error::msg("Invalid user id"))?;
    let overview = exceptions::overview(current.workspace.id, actor_id, current.role).await?;
    Ok(private_json(serde_json::to_value(overview)?))
}
