use laravel::auth::{Auth, Authorizable};
use laravel::http::{Request, Response};
use laravel::prelude::Params;
use laravel::rate_limit::{self, Limit};
use laravel::str::Uuid;
use serde::Deserialize;
use serde_json::json;

use super::assistant::private_json;
use super::workspaces::current_workspace;
use crate::assistant::activity;
use crate::assistant::runs::{self, CreateRunInput};
use crate::http::json::parse_json;
use crate::models::{User, WorkspacePolicy, WorkspaceRole};

const MONTH_END_READS: [&str; 3] = [
    "reports.profit_and_loss",
    "ledger.largest_expense",
    "ledger.largest_journal",
];

#[derive(Deserialize)]
pub struct RunParam {
    #[allow(dead_code)]
    slug: String,
    run_id: Uuid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateRunBody {
    kind: String,
    year: i32,
    month: u8,
    #[serde(default)]
    parent_thread_id: Option<Uuid>,
    #[serde(default)]
    parent_turn_id: Option<Uuid>,
}

async fn authorize(auth: &Auth<User>, request: &Request) -> laravel::Result<(i64, crate::tenancy::CurrentWorkspace)> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(request)?;
    user.authorize(WorkspacePolicy::draft_journals, &current.workspace)
        .await?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;
    Ok((user.id as i64, current))
}

/// Whether the chat may run every read of a month-end check for this role.
fn can_run_month_end_check(role: WorkspaceRole) -> bool {
    let available = activity::catalog(role);
    MONTH_END_READS
        .iter()
        .all(|id| available.iter().any(|operation| operation["id"] == *id))
}

pub async fn index(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let (actor, current) = authorize(&auth, &request).await?;
    let list = runs::list_runs(current.workspace.id, actor, current.role).await?;
    Ok(private_json(json!({ "runs": list })))
}

pub async fn store(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let (actor, current) = authorize(&auth, &request).await?;
    rate_limit::attempt(
        &format!("assistant:runs:{}:{actor}", current.workspace.id),
        Limit::per_minute(30),
    )
    .await??;
    if !can_run_month_end_check(current.role) {
        laravel::abort!(403, "Month-end checks are not available");
    }
    let body: CreateRunBody = parse_json(&request)?;
    let run = runs::enqueue_run(
        current.workspace.id,
        actor,
        current.role,
        CreateRunInput {
            kind: body.kind,
            year: body.year,
            month: body.month,
            parent_thread_id: body.parent_thread_id,
            parent_turn_id: body.parent_turn_id,
        },
    )
    .await?;
    Ok(private_json(json!({ "run": run })))
}

pub async fn show(auth: Auth<User>, Params(params): Params<RunParam>, request: Request) -> laravel::Result<Response> {
    let (actor, current) = authorize(&auth, &request).await?;
    let run = runs::show_run(current.workspace.id, actor, current.role, params.run_id).await?;
    Ok(private_json(json!({ "run": run })))
}

pub async fn cancel(auth: Auth<User>, Params(params): Params<RunParam>, request: Request) -> laravel::Result<Response> {
    let (actor, current) = authorize(&auth, &request).await?;
    let run = runs::cancel_run(current.workspace.id, actor, current.role, params.run_id).await?;
    Ok(private_json(json!({ "run": run })))
}
