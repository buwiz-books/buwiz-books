use laravel::auth::{Auth, Authorizable};
use laravel::http::{Json, Request};
use laravel::prelude::Params;
use laravel::str::Uuid;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::accounting::ReconciliationService;
use crate::http::handlers::reconciliations::map_domain_err;
use crate::http::handlers::workspaces::current_workspace;
use crate::models::{User, WorkspacePolicy};
use crate::tenancy::with_workspace_context;

#[derive(Deserialize)]
pub struct ReconciliationParam {
    id: Uuid,
}

pub async fn store(
    auth: Auth<User>,
    Params(ReconciliationParam { id }): Params<ReconciliationParam>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::close_periods, &current.workspace)
        .await?;

    let (ws_id, actor_id) = (current.workspace.id, user.id as i64);
    let res = with_workspace_context(ws_id, Some(actor_id), current.role, async move |_ctx| {
        ReconciliationService::cancel(ws_id, actor_id, id).await
    })
    .await;

    let cancelled = map_domain_err(res)?;
    Ok(Json(json!({ "reconciliation": cancelled })))
}
