use laravel::auth::{Auth, Authorizable};
use laravel::http::{IntoResponse, Json, Request, Response};
use laravel::str::Uuid;
use serde::Deserialize;

use super::business_rules::business_rule_error_response;
use super::workspaces::current_workspace;
use crate::business_rules::scans;
use crate::http::json::parse_json;
use crate::models::{User, WorkspacePolicy};
use crate::tenancy::with_workspace_context;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scan {
    item_id: Option<Uuid>,
    draft: Option<scans::Draft>,
    #[serde(default)]
    explain: bool,
}

pub async fn store(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::draft_journals, &current.workspace)
        .await?;
    let scan: Scan = parse_json(&request)?;
    if scan.explain && (scan.item_id.is_none() || scan.draft.is_some()) {
        laravel::abort!(422, "Choose one staged transaction and enabled rules for AI");
    }
    let ws = current.workspace.id;
    let actor = user.id as i64;
    let result = with_workspace_context(ws, Some(actor), current.role, async move |_ctx| {
        scans::preview(&current.workspace, scan.draft, scan.item_id).await
    })
    .await;
    let mut result = match result {
        Ok(value) => value,
        Err(err) => return business_rule_error_response(err),
    };
    if scan.explain {
        result["ai"] = scans::explain(ws, actor, &result["rows"][0]).await?;
    }
    Ok(Json(result).into_response())
}
