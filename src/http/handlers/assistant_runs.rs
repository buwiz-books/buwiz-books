use laravel::auth::{Auth, Authorizable};
use laravel::http::{Request, Response};
use laravel::prelude::Params;
use laravel::str::Uuid;
use serde::Deserialize;
use serde_json::json;

use super::assistant::private_json;
use super::workspaces::current_workspace;
use crate::assistant::runs::{self, CreateRunInput};
use crate::http::json::parse_json;
use crate::models::{User, WorkspacePolicy};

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

pub async fn index(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let (actor, current) = authorize(&auth, &request).await?;
    let list = runs::list_runs(current.workspace.id, actor, current.role).await?;
    Ok(private_json(json!({ "runs": list })))
}

pub async fn store(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let (actor, current) = authorize(&auth, &request).await?;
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
