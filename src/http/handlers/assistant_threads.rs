use laravel::auth::{Auth, Authorizable};
use laravel::http::{Request, Response};
use laravel::prelude::Params;
use laravel::rate_limit::{self, Limit};
use laravel::str::Uuid;
use serde::Deserialize;
use serde_json::json;

use super::assistant::private_json;
use super::workspaces::current_workspace;
use crate::assistant::threads;
use crate::http::json::parse_json;
use crate::models::{User, WorkspacePolicy};

#[derive(Deserialize)]
pub struct ThreadParam {
    #[allow(dead_code)]
    slug: String,
    thread_id: Uuid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateThreadBody {
    title: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateThreadBody {
    title: String,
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
    let list = threads::list_threads(current.workspace.id, actor, current.role).await?;
    Ok(private_json(json!({ "threads": list })))
}

pub async fn store(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let (actor, current) = authorize(&auth, &request).await?;
    rate_limit::attempt(
        &format!("assistant:threads:{}:{actor}", current.workspace.id),
        Limit::per_minute(30),
    )
    .await??;
    let body: CreateThreadBody = parse_json(&request)?;
    let thread = threads::create_thread(current.workspace.id, actor, current.role, &body.title).await?;
    Ok(private_json(json!({ "thread": thread })))
}

pub async fn show(
    auth: Auth<User>,
    Params(params): Params<ThreadParam>,
    request: Request,
) -> laravel::Result<Response> {
    let (actor, current) = authorize(&auth, &request).await?;
    let detail = threads::show_thread(current.workspace.id, actor, current.role, params.thread_id).await?;
    Ok(private_json(json!(detail)))
}

pub async fn update(
    auth: Auth<User>,
    Params(params): Params<ThreadParam>,
    request: Request,
) -> laravel::Result<Response> {
    let (actor, current) = authorize(&auth, &request).await?;
    let body: UpdateThreadBody = parse_json(&request)?;
    let thread =
        threads::rename_thread(current.workspace.id, actor, current.role, params.thread_id, &body.title).await?;
    Ok(private_json(json!({ "thread": thread })))
}

pub async fn destroy(
    auth: Auth<User>,
    Params(params): Params<ThreadParam>,
    request: Request,
) -> laravel::Result<Response> {
    let (actor, current) = authorize(&auth, &request).await?;
    threads::delete_thread(current.workspace.id, actor, current.role, params.thread_id).await?;
    Ok(private_json(json!({ "deleted": true })))
}
