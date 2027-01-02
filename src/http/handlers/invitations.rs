use laravel::auth::{Auth, Authorizable};
use laravel::db;
use laravel::http::{IntoResponse, Json, Redirect, Request, Response, StatusCode, header};
use laravel::inertia::{Inertia, props};
use laravel::mail;
use laravel::prelude::Params;
use laravel::rate_limit::{self, Limit, TooManyAttempts};
use laravel::str::{self, Uuid};
use laravel::task;
use laravel::time::Timestamp;
use laravel::validation::{ValidRequest, Validate};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::account_limit::{AccountAction, AccountLimit};
use crate::http::handlers::auth::sha256_hex;
use crate::http::handlers::workspaces::current_workspace;
use crate::http::json::{is_inertia, saved, try_again_in, wants_inertia_or_html};
use crate::mail::WorkspaceInvitationMailable;
use crate::models::{GoesOut, User, Workspace, WorkspaceInvitation, WorkspacePolicy, WorkspaceRole};
use crate::tenancy::{with_admin_context, with_workspace_context};

const UNKNOWN_LINK: &str = "This invitation link doesn't work. If this workspace invited you more than once, use the \
                            link in the newest email. Otherwise, ask a workspace admin for a new invitation.";

#[derive(Deserialize, Validate)]
#[validate(authenticated)]
pub struct CreateInvitationInput {
    #[transform(lowercase)]
    #[validate(required, email)]
    pub email: String,
    #[validate(required)]
    pub role: String,
}

#[derive(laravel::db::FromRow)]
struct InvitationDetailsRow {
    id: Uuid,
    workspace_id: Uuid,
    workspace_name: String,
    workspace_slug: String,
    functional_currency: String,
    email: String,
    role: String,
    invited_by_name: Option<String>,
    expires_at: Timestamp,
    is_expired: bool,
    accepted_at: Option<Timestamp>,
    revoked_at: Option<Timestamp>,
}

pub async fn store(auth: Auth<User>, input: ValidRequest<CreateInvitationInput>) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(input.request())?;
    let is_inertia = is_inertia(input.request());
    user.authorize(WorkspacePolicy::manage_members, &current.workspace)
        .await?;

    let Ok(invite_role) = input.role.parse::<WorkspaceRole>() else {
        laravel::abort!(422, "Invalid workspace role");
    };

    if invite_role == WorkspaceRole::Owner {
        user.authorize(WorkspacePolicy::manage_owners, &current.workspace)
            .await?;
    }

    let raw_token = str::random(40);
    let token_hash = sha256_hex(&raw_token);
    let invite_id = str::uuid();
    let ws_id = current.workspace.id;
    let actor_user_id = user.id as i64;
    let actor_role = current.role;
    let email = input.email.trim().to_lowercase();

    let app_url = std::env::var("APP_URL")
        .ok()
        .map(|u| {
            u.trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .trim_end_matches('/')
                .to_string()
        })
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| "http://localhost:8000".to_string());
    let accept_url = format!("{app_url}/invitations/{raw_token}");
    let mailable = WorkspaceInvitationMailable {
        workspace_name: current.workspace.name.clone(),
        role: invite_role.as_str().to_string(),
        token: raw_token,
        accept_url,
    };

    let invitee = email.clone();
    with_workspace_context(ws_id, Some(actor_user_id), actor_role, async move |_ctx| {
        Workspace::assert_may_send(ws_id, GoesOut::Invitation).await?;
        ensure_can_be_invited(ws_id, &invitee, actor_role).await
    })
    .await?;

    let workspace_limit = format!("invitations:workspace:{ws_id}");
    // An invitation that the limit of the address refuses must not count for the workspace.
    rate_limit::check(&workspace_limit, Limit::per_day(100)).await??;
    AccountLimit::count(AccountAction::SendInvitation, &email, input.request())
        .await
        .map_err(name_the_address)?;
    rate_limit::attempt(&workspace_limit, Limit::per_day(100)).await??;

    // The new invitation replaces the last one, which has to keep working when the email can't be sent. A spawned task
    // finishes even when the sender leaves the page, so a link that was sent is stored too.
    let invitation: Option<WorkspaceInvitation> = task::spawn(async move {
        mail::to(&email).send(mailable).await?;
        with_workspace_context(ws_id, Some(actor_user_id), actor_role, async move |_ctx| {
            let (role, sender_role) = (invite_role.as_str(), actor_role.as_str());
            let can_manage_owners = actor_role.can_manage_owners();
            // The sender may have lost their role since the request began. The lock makes a removal of the sender wait,
            // so that it revokes this invitation too.
            db::query!(
                "INSERT INTO workspace_invitations (
                     id, workspace_id, email, role, token_hash, invited_by, expires_at
                 )
                 SELECT {invite_id}, workspace_id, {email}, {role}, {token_hash}, user_id, now() + INTERVAL '7 days'
                 FROM workspace_members
                 WHERE workspace_id = {ws_id} AND user_id = {actor_user_id} AND role = {sender_role}
                 FOR SHARE
                 ON CONFLICT (workspace_id, lower(email)) WHERE accepted_at IS NULL AND revoked_at IS NULL
                 DO UPDATE SET role = EXCLUDED.role, token_hash = EXCLUDED.token_hash,
                               invited_by = EXCLUDED.invited_by, expires_at = EXCLUDED.expires_at, updated_at = now()
                 WHERE workspace_invitations.role <> 'owner'
                    OR workspace_invitations.expires_at <= now()
                    OR {can_manage_owners}
                 RETURNING id, workspace_id, email, role, token_hash, invited_by,
                           expires_at, accepted_at, revoked_at, created_at, updated_at"
            )
            .insert_returning_as()
            .await
        })
        .await
    })
    .await??;

    let Some(invitation) = invitation else {
        laravel::abort!(
            409,
            "Your role or this person's invitation has just changed. Reload the page and try again."
        );
    };

    Ok(saved(
        is_inertia,
        Redirect::back(),
        (
            StatusCode::CREATED,
            Json(json!({
                "invitation": {
                    "id": invitation.id,
                    "workspace_id": invitation.workspace_id,
                    "email": invitation.email,
                    "role": invitation.role,
                    "expires_at": invitation.expires_at,
                }
            })),
        ),
    ))
}

/// Says that the limit is about the invited address, so that the sender doesn't look for the reason in their own use.
fn name_the_address(error: laravel::Error) -> laravel::Error {
    let Some(limit) = error.downcast_ref::<TooManyAttempts>() else {
        return error;
    };
    let wait = limit.retry_after().as_secs_f64().ceil().max(1.0) as u64;
    let message = format!(
        "This address has received too many invitations today. {}",
        try_again_in(wait)
    );
    laravel::abort_with(StatusCode::TOO_MANY_REQUESTS, message).with_header(header::RETRY_AFTER, wait.to_string())
}

/// Refuses someone who is a member already, and an invitation as an owner that only an owner may replace.
async fn ensure_can_be_invited(ws_id: Uuid, email: &str, sender_role: WorkspaceRole) -> laravel::Result<()> {
    let already_member: bool = db::query!(
        "SELECT EXISTS(
             SELECT 1
             FROM workspace_members wm
             INNER JOIN users u ON u.id = wm.user_id
             WHERE wm.workspace_id = {ws_id}
               AND LOWER(u.email) = {email}
         )"
    )
    .scalar()
    .await?
    .unwrap_or(false);
    if already_member {
        laravel::abort!(422, "User is already a member of this workspace");
    }

    let invited_as_owner: bool = db::query!(
        "SELECT EXISTS(
             SELECT 1
             FROM workspace_invitations
             WHERE workspace_id = {ws_id}
               AND LOWER(email) = {email}
               AND role = 'owner'
               AND accepted_at IS NULL
               AND revoked_at IS NULL
               AND expires_at > now()
         )"
    )
    .scalar()
    .await?
    .unwrap_or(false);
    if invited_as_owner && !sender_role.can_manage_owners() {
        laravel::abort!(
            409,
            "This person is invited as an owner. Only an owner can change that."
        );
    }
    Ok(())
}

pub async fn destroy(
    auth: Auth<User>,
    Params((_slug, invitation_id)): Params<(String, Uuid)>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };
    let current = current_workspace(&request)?;
    let is_inertia = is_inertia(&request);
    user.authorize(WorkspacePolicy::manage_members, &current.workspace)
        .await?;

    let ws_id = current.workspace.id;
    let actor_user_id = user.id as i64;
    with_workspace_context(ws_id, Some(actor_user_id), current.role, async move |_ctx| {
        // The lock settles a revoke against an accept or a replacement of the same invitation.
        let invitation: Option<WorkspaceInvitation> = db::query!(
            "SELECT id, workspace_id, email, role, token_hash, invited_by,
                    expires_at, accepted_at, revoked_at, created_at, updated_at
             FROM workspace_invitations
             WHERE id = {invitation_id} AND workspace_id = {ws_id}
             FOR UPDATE"
        )
        .select_one_as()
        .await?;
        let Some(invitation) = invitation else {
            laravel::abort!(404, "Invitation not found");
        };
        if invitation.role == WorkspaceRole::Owner.as_str() && !current.role.can_manage_owners() {
            laravel::abort!(403, "Only an owner can revoke an invitation that gives the role Owner");
        }
        if invitation.accepted_at.is_some() {
            laravel::abort!(409, "This invitation was already accepted. Remove the member instead.");
        }
        if invitation.revoked_at.is_some() {
            return Ok(());
        }

        db::query!(
            "UPDATE workspace_invitations
             SET revoked_at = now(), updated_at = now()
             WHERE id = {invitation_id} AND workspace_id = {ws_id}"
        )
        .update()
        .await?;

        let (log_id, meta) = (str::uuid(), json!({ "role": invitation.role }));
        db::query!(
            "INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type, entity_id, metadata)
             VALUES ({log_id}, {ws_id}, {actor_user_id}, 'invitation.revoked', 'workspace_invitation', {invitation_id}, {meta})"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;

    Ok(saved(is_inertia, Redirect::back(), Json(json!({ "revoked": true }))))
}

pub async fn show(inertia: Inertia, Params(token): Params<String>, request: Request) -> laravel::Result<Response> {
    let is_inertia = wants_inertia_or_html(&request);
    let raw_token = token.trim().to_string();
    let token_hash = sha256_hex(&raw_token);
    let row: Option<InvitationDetailsRow> = with_admin_context(async move || {
        db::query!(
            "SELECT wi.id, wi.workspace_id, w.name AS workspace_name, w.slug AS workspace_slug,
                    w.functional_currency, wi.email, wi.role, u.name AS invited_by_name,
                    wi.expires_at, (wi.expires_at <= now()) AS is_expired,
                    wi.accepted_at, wi.revoked_at
             FROM workspace_invitations wi
             INNER JOIN workspaces w ON w.id = wi.workspace_id
             LEFT JOIN users u ON u.id = wi.invited_by
             WHERE wi.token_hash = {token_hash}"
        )
        .select_one_as()
        .await
    })
    .await?;

    let Some(row) = row else {
        if is_inertia {
            return Ok(inertia
                .render(
                    "Invitations/Show",
                    props! {
                        invitation => Value::Null,
                        error => UNKNOWN_LINK,
                    },
                )
                .into_response());
        }
        laravel::abort!(404, "Invitation not found");
    };

    let status = if row.revoked_at.is_some() {
        "revoked"
    } else if row.accepted_at.is_some() {
        "accepted"
    } else if row.is_expired {
        "expired"
    } else {
        "pending"
    };

    if is_inertia {
        let invitation = json!({
            "token": raw_token,
            "email": row.email,
            "role": row.role,
            "workspace_name": row.workspace_name,
            "workspace_slug": row.workspace_slug,
            "functional_currency": row.functional_currency,
            "invited_by_name": row.invited_by_name,
            "expires_at": row.expires_at.to_string(),
            "status": status,
        });
        return Ok(inertia
            .render(
                "Invitations/Show",
                props! {
                    invitation => invitation,
                    error => Value::Null,
                },
            )
            .into_response());
    }

    Ok(Json(json!({
        "invitation": {
            "id": row.id,
            "workspace_id": row.workspace_id,
            "workspace_name": row.workspace_name,
            "workspace_slug": row.workspace_slug,
            "functional_currency": row.functional_currency,
            "email": row.email,
            "role": row.role,
            "invited_by_name": row.invited_by_name,
            "expires_at": row.expires_at.to_string(),
            "status": status,
        }
    }))
    .into_response())
}

pub async fn accept(auth: Auth<User>, Params(token): Params<String>, request: Request) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        laravel::abort!(401, "Authentication required");
    };

    let token_hash = sha256_hex(token.trim());
    let member_id = str::uuid();
    let user_id = user.id as i64;
    let user_email = user.email.to_lowercase();

    let outcome: Result<(String, String, bool), (StatusCode, &'static str)> = with_admin_context(async move || {
        let row: Option<InvitationDetailsRow> = db::query!(
            "SELECT wi.id, wi.workspace_id, w.name AS workspace_name, w.slug AS workspace_slug,
                    w.functional_currency, wi.email, wi.role, u.name AS invited_by_name,
                    wi.expires_at, (wi.expires_at <= now()) AS is_expired,
                    wi.accepted_at, wi.revoked_at
             FROM workspace_invitations wi
             INNER JOIN workspaces w ON w.id = wi.workspace_id
             LEFT JOIN users u ON u.id = wi.invited_by
             WHERE wi.token_hash = {token_hash}"
        )
        .select_one_as()
        .await?;

        let Some(row) = row else {
            return Ok(Err((StatusCode::NOT_FOUND, UNKNOWN_LINK)));
        };

        if row.revoked_at.is_some() || row.accepted_at.is_some() || row.is_expired {
            return Ok(Err((StatusCode::GONE, "Invitation is no longer valid")));
        }

        if user_email != row.email.to_lowercase() {
            return Ok(Err((
                StatusCode::FORBIDDEN,
                "Invitation email does not match signed-in account",
            )));
        }

        let ws_id = row.workspace_id;
        let invite_id = row.id;
        let invite_role = row.role.clone();

        let existing_role: Option<String> = db::query!(
            "SELECT role FROM workspace_members
             WHERE workspace_id = {ws_id} AND user_id = {user_id}"
        )
        .scalar()
        .await?;

        if existing_role.is_some() {
            return Ok(Err((
                StatusCode::CONFLICT,
                "You are already a member of this workspace",
            )));
        }

        let updated = db::query!(
            "UPDATE workspace_invitations
             SET accepted_at = now(), updated_at = now()
             WHERE id = {invite_id}
               AND token_hash = {token_hash}
               AND accepted_at IS NULL
               AND revoked_at IS NULL
               AND expires_at > now()"
        )
        .update()
        .await?;

        if updated == 0 {
            return Ok(Err((StatusCode::GONE, "Invitation is no longer valid")));
        }

        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role, created_at)
             VALUES ({member_id}, {ws_id}, {user_id}, {invite_role}, clock_timestamp())"
        )
        .insert()
        .await?;

        crate::events::MemberUpdated {
            workspace_id: ws_id,
            member_user_id: user_id,
            action: "joined".into(),
            role: Some(row.role.clone()),
            occurred_at: crate::events::now_iso8601(),
        }
        .dispatch()
        .await?;

        let has_shop: Option<bool> =
            db::query!("SELECT EXISTS(SELECT 1 FROM shops WHERE workspace_id = {ws_id} AND closed_on IS NULL)")
                .scalar()
                .await?;
        Ok(Ok((row.workspace_slug, row.role, has_shop == Some(true))))
    })
    .await?;

    let (workspace_slug, role, has_shop) = match outcome {
        Ok(res) => res,
        // The invitation page says why the link doesn't work any more.
        Err((StatusCode::NOT_FOUND | StatusCode::GONE, _)) if is_inertia(&request) => {
            return Ok(Redirect::back().into_response());
        }
        Err((StatusCode::NOT_FOUND, msg)) => laravel::abort!(404, "{msg}"),
        Err((StatusCode::FORBIDDEN, msg)) => laravel::abort!(403, "{msg}"),
        Err((StatusCode::CONFLICT, msg)) => laravel::abort!(409, "{msg}"),
        Err((StatusCode::GONE, msg)) => laravel::abort!(410, "{msg}"),
        Err((_, msg)) => laravel::abort!(400, "{msg}"),
    };

    let page = if has_shop { "today" } else { "transactions" };
    Ok(saved(
        is_inertia(&request),
        Redirect::to(format!("/w/{workspace_slug}/{page}")),
        Json(json!({
            "accepted": true,
            "workspace_slug": workspace_slug,
            "role": role,
        })),
    ))
}
