use laravel::auth::{Auth, Passwords};
use laravel::http::{IntoResponse, Json, Redirect, Response};
use laravel::inertia::{Inertia, props};
use laravel::mail;
use laravel::prelude::route;
use laravel::validation::{ValidRequest, Validate};
use serde::Deserialize;
use serde_json::json;

use crate::account_limit::{AccountAction, AccountLimit};
use crate::http::handlers::passwords;
use crate::http::json::{is_inertia, saved};
use crate::mail::PasswordLinkMailable;
use crate::models::User;

#[derive(Deserialize, Validate)]
#[validate(anyone)]
pub struct PasswordLinkInput {
    #[transform(lowercase)]
    #[validate(required, email)]
    pub email: String,
}

pub async fn create(auth: Auth<User>, inertia: Inertia) -> laravel::Result<Response> {
    let email = auth.user().await?.map(|user| user.email).unwrap_or_default();
    Ok(page(&inertia, email, false))
}

pub(crate) fn page(inertia: &Inertia, email: String, link_is_dead: bool) -> Response {
    inertia
        .render(
            "Auth/ForgotPassword",
            props! {
                email => email,
                linkIsDead => link_is_dead,
            },
        )
        .into_response()
}

pub async fn store(links: Passwords<User>, input: ValidRequest<PasswordLinkInput>) -> laravel::Result<Response> {
    let (email, request) = (&input.email, input.request());
    AccountLimit::count(AccountAction::SendPasswordLink, email, request).await?;
    links
        .send_reset_link_with(email, async |user, token| {
            let link = route!(passwords::edit, token = &token, email = email)?;
            // Whoever sends the request also chooses its host.
            let url = link.replacen(&request.origin(), &laravel::config().app.url, 1);
            mail::to(&user.email).queue(PasswordLinkMailable { url }).await
        })
        .await?;

    let status = format!("If {email} has an account, we've sent a link to it.");
    Ok(saved(
        is_inertia(request),
        Redirect::to("/forgot-password").with("status", &status),
        Json(json!({ "message": status })),
    ))
}
