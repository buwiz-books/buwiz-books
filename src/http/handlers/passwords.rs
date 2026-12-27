use laravel::auth::{Auth, Passwords};
use laravel::hash::Password;
use laravel::http::{IntoResponse, Response};
use laravel::inertia::{Inertia, props};
use laravel::model::update;
use laravel::prelude::{Params, Query};
use laravel::validation::{ValidRequest, Validate};
use serde::Deserialize;

use crate::account_limit::AccountLimit;
use crate::http::handlers::auth::signed_in;
use crate::http::handlers::password_links;
use crate::http::middleware::{known_mark, renew_known_mark};
use crate::models::User;

#[laravel::query]
pub struct PasswordLinkQuery {
    #[default]
    #[validate(email)]
    pub email: String,
}

#[derive(Deserialize, Validate)]
#[validate(anyone)]
pub struct NewPasswordInput {
    #[validate(required)]
    pub token: String,
    #[transform(lowercase)]
    #[validate(required, email)]
    pub email: String,
    #[validate(required, min_length(8), confirmed)]
    pub password: Password,
}

pub async fn edit(
    links: Passwords<User>,
    inertia: Inertia,
    Params(token): Params<String>,
    Query(PasswordLinkQuery { email }): Query<PasswordLinkQuery>,
) -> laravel::Result<Response> {
    if links.validate(&email, &token).await?.is_none() {
        return Ok(password_links::page(&inertia, email, true));
    }
    Ok(inertia
        .render("Auth/ResetPassword", props! { token => token, email => email })
        .into_response())
}

pub async fn update(
    links: Passwords<User>,
    auth: Auth<User>,
    inertia: Inertia,
    input: ValidRequest<NewPasswordInput>,
) -> laravel::Result<Response> {
    let is_known_browser = known_mark(input.request(), &input.email).await?.is_some();
    let mut user = links.reset(&input.email, &input.token, &input.password).await?;
    if !user.has_verified_email() {
        update!(user {
            email_verified_at: laravel::now()
        })
        .await?;
    }
    AccountLimit::clear_password_tries(&user.email).await?;
    if is_known_browser {
        renew_known_mark(input.request(), &user)?;
    }

    // Someone else's "keep me signed in" cookie would sign them in here again after this session.
    if auth.user().await?.is_some_and(|current| current.id != user.id) {
        auth.logout_current_device().await?;
        inertia.clear_history();
    }
    inertia.flash("success", "Your new password is saved.");
    auth.login(&user).with_two_factor().await?;
    signed_in(&user, input.request(), None).await
}
