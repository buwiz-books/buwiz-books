use laravel::auth::{Auth, Authorizable};
use laravel::http::{Request, Response};

use super::assistant::private_json;
use super::workspaces::current_workspace;
use crate::assistant::draft_preview::{DraftJournalPreviewRequest, preview_draft_journal};
use crate::http::json::parse_json;
use crate::models::{User, WorkspacePolicy};

/// `POST /w/{slug}/assistant/draft-journal-preview`
///
/// Preview-only validation for `journals.create_draft`. Performs zero database writes,
/// verifies balanced lines, open accounting period, and workspace-owned active accounts,
/// and returns a deterministic binding hash with `writes_enabled: false`.
pub async fn store(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::draft_journals, &current.workspace)
        .await?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;

    let input: DraftJournalPreviewRequest = parse_json(&request)?;
    let actor_id = i64::try_from(user.id).map_err(|_| laravel::Error::msg("Invalid user id"))?;
    let preview = preview_draft_journal(&current.workspace, actor_id, current.role, &input).await?;
    Ok(private_json(serde_json::to_value(preview)?))
}
