use laravel::auth::{Auth, Authorizable};
use laravel::http::{Request, Response};
use laravel::prelude::Params;
use laravel::str::Uuid;
use serde::Deserialize;

use super::assistant::private_json;
use super::workspaces::current_workspace;
use crate::assistant::draft_preview::ApproveDraftWriteRequest;
use crate::assistant::reconciliation_preview::{
    ReconciliationMatchPreviewRequest, approve_reconciliation_match, approve_reconciliation_unmatch,
    preview_reconciliation_match, preview_reconciliation_unmatch,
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
    user.authorize(WorkspacePolicy::reconcile, &current.workspace).await?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;
    let actor_id = i64::try_from(user.id).map_err(|_| laravel::Error::msg("Invalid user id"))?;
    Ok((actor_id, current))
}

/// `POST /w/{slug}/assistant/reconciliation-match-preview`
///
/// Validates a `reconciliation.confirm_match` payload and computes exact before/after
/// cleared balance and reconciliation difference. When `BOOKS_ASSISTANT_DRAFT_WRITES=false`,
/// performs zero database writes and returns `writes_enabled: false`.
pub async fn store(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let (actor_id, current) = authorize(&auth, &request).await?;
    let input: ReconciliationMatchPreviewRequest = parse_json(&request)?;
    let preview = preview_reconciliation_match(&current.workspace, actor_id, current.role, &input).await?;
    Ok(private_json(serde_json::to_value(preview)?))
}

/// `POST /w/{slug}/assistant/reconciliation-match-preview/{review_id}/approve`
///
/// Executes a previously previewed `reconciliation.confirm_match` review with `{ "nonce": "..." }`.
pub async fn approve(
    auth: Auth<User>,
    Params(param): Params<ReviewParam>,
    request: Request,
) -> laravel::Result<Response> {
    let (actor_id, current) = authorize(&auth, &request).await?;
    let input: ApproveDraftWriteRequest = parse_json(&request)?;
    let receipt = approve_reconciliation_match(
        &current.workspace,
        actor_id,
        current.role,
        param.review_id,
        &input.nonce,
    )
    .await?;
    Ok(private_json(serde_json::to_value(receipt)?))
}

/// `POST /w/{slug}/assistant/reconciliation-match-receipts/{receipt_id}/unmatch-preview`
///
/// Builds a fresh-approval preview to unmatch a statement line matched via the assistant.
pub async fn unmatch_preview(
    auth: Auth<User>,
    Params(param): Params<ReceiptParam>,
    request: Request,
) -> laravel::Result<Response> {
    let (actor_id, current) = authorize(&auth, &request).await?;
    let preview = preview_reconciliation_unmatch(&current.workspace, actor_id, current.role, param.receipt_id).await?;
    Ok(private_json(serde_json::to_value(preview)?))
}

/// `POST /w/{slug}/assistant/reconciliation-unmatch/{review_id}/approve`
///
/// Executes a fresh-approval `reconciliation.unmatch` review with `{ "nonce": "..." }`.
pub async fn approve_unmatch(
    auth: Auth<User>,
    Params(param): Params<ReviewParam>,
    request: Request,
) -> laravel::Result<Response> {
    let (actor_id, current) = authorize(&auth, &request).await?;
    let input: ApproveDraftWriteRequest = parse_json(&request)?;
    let receipt = approve_reconciliation_unmatch(
        &current.workspace,
        actor_id,
        current.role,
        param.review_id,
        &input.nonce,
    )
    .await?;
    Ok(private_json(serde_json::to_value(receipt)?))
}
