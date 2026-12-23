use laravel::auth::Authenticated;
use laravel::http::{IntoResponse, Json, Redirect, Request, Response};
use laravel::inertia::{Inertia, props};
use laravel::model::update;
use laravel::prelude::Query;
use laravel::validation::{InvalidInput, ValidRequest, Validate};
use serde::Deserialize;
use serde_json::json;

use crate::http::handlers::auth::{self, AuthPageQuery, stash_redirect, take_redirect};
use crate::http::json::{is_inertia, saved};
use crate::models::{EmailOtpCode, User};

#[derive(Deserialize, Validate)]
#[validate(authenticated)]
pub struct VerifyEmailInput {
    #[validate(required, min_length(6), max_length(6))]
    pub code: String,
}

pub async fn create(
    Authenticated(user): Authenticated<User>,
    inertia: Inertia,
    Query(q): Query<AuthPageQuery>,
    request: Request,
) -> laravel::Result<Response> {
    stash_redirect(&request, q.redirect.as_deref());
    if user.has_verified_email() {
        return Ok(next_page(&request).into_response());
    }

    let code_sent = EmailOtpCode::is_usable(&user.email).await?;
    Ok(inertia
        .render(
            "Auth/VerifyEmail",
            props! {
                email => user.email,
                codeSent => code_sent,
            },
        )
        .into_response())
}

pub async fn store(
    Authenticated(mut user): Authenticated<User>,
    input: ValidRequest<VerifyEmailInput>,
) -> laravel::Result<Response> {
    if !user.has_verified_email() {
        if !EmailOtpCode::redeem(&user.email, &input.code).await? {
            return Err(InvalidInput::new()
                .with("code", "This code is wrong or has expired.")
                .into());
        }
        update!(user {
            email_verified_at: laravel::now()
        })
        .await?;
    }

    let request = input.request();
    Ok(saved(
        is_inertia(request),
        next_page(request),
        Json(json!({ "verified": true })),
    ))
}

/// The page the user wanted before they were asked to confirm, or else their home.
fn next_page(request: &Request) -> Redirect {
    take_redirect(request, None).map_or_else(|| Redirect::route(auth::home, ()), Redirect::to)
}
