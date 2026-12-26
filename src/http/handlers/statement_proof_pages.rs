use laravel::auth::{Auth, Authorizable};
use laravel::http::{Request, Response};
use laravel::prelude::Params;
use laravel::str::Uuid;
use serde::Deserialize;

use crate::accounting::ReconciliationService;
use crate::http::handlers::reconciliations::statement_page_response;
use crate::http::handlers::workspaces::current_workspace;
use crate::models::{User, WorkspacePolicy};
use crate::tenancy::with_workspace_context;

#[derive(Deserialize)]
pub struct ProofPageParam {
    id: Uuid,
    page_id: Uuid,
}

pub async fn show(
    auth: Auth<User>,
    Params(ProofPageParam { id, page_id }): Params<ProofPageParam>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;

    let ws_id = current.workspace.id;
    let page = with_workspace_context(ws_id, Some(user.id as i64), current.role, async move |_ctx| {
        ReconciliationService::get_proof_page(ws_id, id, page_id).await
    })
    .await?;
    let Some(page) = page else {
        laravel::abort!(404, "Statement page not found");
    };
    Ok(statement_page_response(page))
}
