use laravel::auth::{Auth, Authorizable};
use laravel::http::{Request, Response};
use laravel::prelude::Params;
use laravel::str::Uuid;
use serde::Deserialize;

use super::assistant::private_json;
use super::workspaces::current_workspace;
use crate::assistant::draft_preview::{
    ApproveDraftWriteRequest, DraftJournalPreviewRequest, approve_create_draft, approve_discard_draft,
    preview_discard_draft, preview_draft_journal,
};
use crate::http::json::parse_json;
use crate::models::{User, WorkspacePolicy};

#[derive(Deserialize)]
pub struct ReviewParam {
    #[allow(dead_code)]
    slug: String,
    review_id: Uuid,
}

#[derive(Deserialize)]
pub struct ReceiptParam {
    #[allow(dead_code)]
    slug: String,
    receipt_id: Uuid,
}

async fn authorize(auth: &Auth<User>, request: &Request) -> laravel::Result<(i64, crate::tenancy::CurrentWorkspace)> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(request)?;
    user.authorize(WorkspacePolicy::draft_journals, &current.workspace)
        .await?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;
    let actor_id = i64::try_from(user.id).map_err(|_| laravel::Error::msg("Invalid user id"))?;
    Ok((actor_id, current))
}

/// `POST /w/{slug}/assistant/draft-journal-preview`
///
/// Validates a `journals.create_draft` payload. When `BOOKS_ASSISTANT_DRAFT_WRITES=false`
/// (default), performs zero database writes and returns `writes_enabled: false`. When enabled,
/// persists a single-use approval review bound to the exact previewed payload and live state.
pub async fn store(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let (actor_id, current) = authorize(&auth, &request).await?;
    let input: DraftJournalPreviewRequest = parse_json(&request)?;
    let preview = preview_draft_journal(&current.workspace, actor_id, current.role, &input).await?;
    Ok(private_json(serde_json::to_value(preview)?))
}

/// `POST /w/{slug}/assistant/draft-journal-preview/{review_id}/approve`
///
/// Executes a previously previewed `journals.create_draft` review with `{ "nonce": "..." }`.
pub async fn approve(
    auth: Auth<User>,
    Params(param): Params<ReviewParam>,
    request: Request,
) -> laravel::Result<Response> {
    let (actor_id, current) = authorize(&auth, &request).await?;
    let input: ApproveDraftWriteRequest = parse_json(&request)?;
    let receipt = approve_create_draft(
        &current.workspace,
        actor_id,
        current.role,
        param.review_id,
        &input.nonce,
    )
    .await?;
    Ok(private_json(serde_json::to_value(receipt)?))
}

/// `POST /w/{slug}/assistant/draft-journal-receipts/{receipt_id}/discard-preview`
///
/// Builds a fresh-approval preview to discard an unchanged draft journal created via the assistant.
pub async fn discard_preview(
    auth: Auth<User>,
    Params(param): Params<ReceiptParam>,
    request: Request,
) -> laravel::Result<Response> {
    let (actor_id, current) = authorize(&auth, &request).await?;
    let preview = preview_discard_draft(&current.workspace, actor_id, current.role, param.receipt_id).await?;
    Ok(private_json(serde_json::to_value(preview)?))
}

/// `POST /w/{slug}/assistant/draft-journal-discard/{review_id}/approve`
///
/// Executes a fresh-approval `journals.discard_draft` review with `{ "nonce": "..." }`.
pub async fn approve_discard(
    auth: Auth<User>,
    Params(param): Params<ReviewParam>,
    request: Request,
) -> laravel::Result<Response> {
    let (actor_id, current) = authorize(&auth, &request).await?;
    let input: ApproveDraftWriteRequest = parse_json(&request)?;
    let receipt = approve_discard_draft(
        &current.workspace,
        actor_id,
        current.role,
        param.review_id,
        &input.nonce,
    )
    .await?;
    Ok(private_json(serde_json::to_value(receipt)?))
}
