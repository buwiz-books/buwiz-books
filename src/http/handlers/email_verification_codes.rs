use laravel::auth::Authenticated;
use laravel::http::{Json, Redirect, Request, Response};
use serde_json::json;

use crate::account_limit::{AccountAction, AccountLimit};
use crate::http::json::{is_inertia, saved};
use crate::mail::EmailVerificationMailable;
use crate::models::{EmailOtpCode, User};

pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let page = Redirect::to("/verify-email");
    if user.has_verified_email() {
        return Ok(saved(is_inertia(&request), page, Json(json!({ "sent": false }))));
    }

    send(&user, &request).await?;
    let status = format!("We sent a new code to {}.", user.email);
    Ok(saved(
        is_inertia(&request),
        page.with("status", status),
        Json(json!({ "sent": true })),
    ))
}

pub(crate) async fn send(user: &User, request: &Request) -> laravel::Result<()> {
    AccountLimit::count(AccountAction::SendCode, &user.email, request).await?;
    EmailOtpCode::send(&user.email, |code| EmailVerificationMailable {
        code,
        expires_in_minutes: EmailOtpCode::LIFETIME_MINUTES,
    })
    .await
}
