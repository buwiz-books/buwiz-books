use laravel::auth::{Auth, Authorizable};
use laravel::http::{Request, Response};
use laravel::prelude::Params;
use laravel::str::Uuid;
use serde::Deserialize;
use serde_json::json;

use super::assistant::private_json;
use super::workspaces::current_workspace;
use crate::assistant::memories;
use crate::http::json::parse_json;
use crate::models::{User, WorkspacePolicy};

#[derive(Deserialize)]
pub struct MemoryParam {
    #[allow(dead_code)]
    slug: String,
    memory_id: Uuid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProposeMemoryBody {
    key: String,
    value: String,
    #[serde(default)]
    kind: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApproveMemoryBody {
    proposal_id: Uuid,
    nonce: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DismissMemoryBody {
    proposal_id: Uuid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateMemoryBody {
    value: String,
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
    let list = memories::list_memories(current.workspace.id, actor, current.role).await?;
    let preferences = memories::resolve_preferences(current.workspace.id, actor, current.role).await?;
    Ok(private_json(json!({
        "memories": list,
        "preferences": preferences,
    })))
}

pub async fn propose(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let (actor, current) = authorize(&auth, &request).await?;
    let body: ProposeMemoryBody = parse_json(&request)?;
    let proposal = memories::propose_memory(
        current.workspace.id,
        actor,
        current.role,
        &body.key,
        &body.value,
        body.kind.as_deref(),
    )
    .await?;
    Ok(private_json(json!({ "proposal": proposal })))
}

pub async fn approve(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let (actor, current) = authorize(&auth, &request).await?;
    let body: ApproveMemoryBody = parse_json(&request)?;
    let memory =
        memories::approve_memory(current.workspace.id, actor, current.role, body.proposal_id, &body.nonce).await?;
    Ok(private_json(json!({ "memory": memory })))
}

pub async fn dismiss(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let (actor, current) = authorize(&auth, &request).await?;
    let body: DismissMemoryBody = parse_json(&request)?;
    let dismissed =
        memories::dismiss_memory_proposal(current.workspace.id, actor, current.role, body.proposal_id).await?;
    Ok(private_json(json!({ "dismissed": dismissed })))
}

pub async fn update(
    auth: Auth<User>,
    Params(params): Params<MemoryParam>,
    request: Request,
) -> laravel::Result<Response> {
    let (actor, current) = authorize(&auth, &request).await?;
    let body: UpdateMemoryBody = parse_json(&request)?;
    let memory =
        memories::update_memory(current.workspace.id, actor, current.role, params.memory_id, &body.value).await?;
    Ok(private_json(json!({ "memory": memory })))
}

pub async fn destroy(
    auth: Auth<User>,
    Params(params): Params<MemoryParam>,
    request: Request,
) -> laravel::Result<Response> {
    let (actor, current) = authorize(&auth, &request).await?;
    memories::delete_memory(current.workspace.id, actor, current.role, params.memory_id).await?;
    Ok(private_json(json!({ "deleted": true })))
}
