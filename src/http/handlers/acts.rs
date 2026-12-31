use laravel::auth::Auth;
use laravel::http::{IntoResponse, Json, Request, Response};

use crate::actions::door::{self, Act};
use crate::http::handlers::workspaces::current_workspace;
use crate::http::json::parse_json;
use crate::models::User;

/// Every answer of the door is a 200, also a refusal.
pub async fn store(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    let act: Act = parse_json(&request)?;
    let answer = door::knock(current.workspace.id, user.id as i64, current.role, act).await?;
    Ok(Json(answer).into_response())
}
