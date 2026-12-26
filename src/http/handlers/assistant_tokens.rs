use laravel::auth::{Auth, Authorizable};
use laravel::http::{IntoResponse, Json, Request, Response};
use laravel::rate_limit::{self, Limit};
use serde::Deserialize;
use serde_json::{Value, json};

use super::workspaces::current_workspace;
use crate::assistant::periods::Calendar;
use crate::assistant::tmp::books_registry;
use crate::assistant::tokens::{Binding, Completion, Resolver, Token, TokenResolver};
use crate::http::json::require_json_content_type;
use crate::models::{User, WorkspacePolicy};
use crate::tenancy::with_workspace_context;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input<T> {
    binding: Option<Binding>,
    token: T,
}

pub async fn store(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    lookup(auth, request, false).await
}

pub async fn resolve(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    lookup(auth, request, true).await
}

async fn lookup(auth: Auth<User>, request: Request, resolve: bool) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required")
    };
    let current = current_workspace(&request)?;
    user.authorize(WorkspacePolicy::draft_journals, &current.workspace)
        .await?;
    user.authorize(WorkspacePolicy::view, &current.workspace).await?;
    require_json_content_type(&request)?;
    rate_limit::attempt(
        &format!("assistant:tokens:{}:{}", current.workspace.id, user.id),
        Limit::per_minute(180),
    )
    .await??;
    let raw: Value = request.json()?;
    let limit = match raw["token"]["kind"].as_str() {
        Some("file") if resolve => 1_501_024,
        _ => 32_768,
    };
    if raw.to_string().len() > limit {
        laravel::abort!(422, "Token input too large")
    }
    let calendar = Calendar::for_workspace(&current.workspace);
    let result = with_workspace_context(
        current.workspace.id,
        Some(user.id as i64),
        current.role,
        async move |context| {
            crate::assistant::limit_reads_in_context().await?;
            let Ok(Input { binding, token }) = serde_json::from_value::<Input<Value>>(raw) else {
                laravel::abort!(422, "Invalid token request")
            };
            let resolver = Resolver {
                context,
                calendar,
                registry: books_registry(),
                binding,
            };
            let result = if resolve {
                let Ok(input) = serde_json::from_value::<Token>(token) else {
                    laravel::abort!(422, "Invalid token value")
                };
                json!(resolver.resolve(input).await?)
            } else {
                let Ok(input) = serde_json::from_value::<Completion>(token) else {
                    laravel::abort!(422, "Invalid completion")
                };
                json!({"candidates":resolver.candidates(input).await?})
            };
            Ok(json!({"version":1,"binding":resolver.binding,"result":result}))
        },
    )
    .await?;
    let mut response = Json(result).into_response();
    response
        .headers_mut()
        .insert("Cache-Control", "private, no-store".parse().unwrap());
    Ok(response)
}
