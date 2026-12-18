use laravel::broadcast::Channels;
use laravel::db;
use laravel::prelude::*;
use laravel::str::Uuid;

use crate::models::User;
use crate::tenancy::with_admin_context;

#[derive(serde::Deserialize)]
struct WorkspaceUserParams {
    workspace_id: Uuid,
    actor_id: i64,
}

pub fn routes(channel: &mut Channels) {
    channel.private("workspaces.{workspace_id}", authorize_workspace_channel);
    channel.private(
        "workspaces.{workspace_id}.users.{actor_id}",
        authorize_workspace_user_channel,
    );
    channel.private("users.{user_id}", authorize_user_channel);
}

/// Live Postgres membership check for `private-workspaces.{workspace_id}`.
/// Because membership is queried live on every subscription authorization,
/// removing a member immediately denies subsequent subscriptions.
pub async fn can_subscribe_workspace(user_id: i64, workspace_id: Uuid) -> laravel::Result<bool> {
    with_admin_context(async move || {
        let is_member: bool = db::query!(
            "SELECT EXISTS (
                SELECT 1 FROM workspace_members
                WHERE workspace_id = {workspace_id} AND user_id = {user_id}
            )"
        )
        .scalar()
        .await?
        .unwrap_or(false);
        Ok(is_member)
    })
    .await
}

async fn authorize_workspace_channel(
    Params(workspace_id): Params<Uuid>,
    Authenticated(user): Authenticated<User>,
) -> laravel::Result<bool> {
    can_subscribe_workspace(user.id as i64, workspace_id).await
}

async fn authorize_workspace_user_channel(
    Params(params): Params<WorkspaceUserParams>,
    Authenticated(user): Authenticated<User>,
) -> laravel::Result<bool> {
    if user.id as i64 != params.actor_id {
        return Ok(false);
    }
    let workspace_id = params.workspace_id;
    let user_id = user.id as i64;
    with_admin_context(async move || {
        let allowed: bool = db::query!(
            "SELECT EXISTS (
                SELECT 1 FROM workspace_members
                WHERE workspace_id = {workspace_id}
                  AND user_id = {user_id}
                  AND role IN ('owner', 'admin', 'accountant', 'bookkeeper')
            )"
        )
        .scalar()
        .await?
        .unwrap_or(false);
        Ok(allowed)
    })
    .await
}

async fn authorize_user_channel(Params(user_id): Params<i64>, Authenticated(user): Authenticated<User>) -> bool {
    user.id as i64 == user_id
}
