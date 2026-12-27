use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::http::{IntoResponse, Redirect, Response};
use laravel::inertia::{Inertia, props};
use laravel::validation::{ValidRequest, Validate};
use serde::Deserialize;

use crate::http::handlers::auth::home;
use crate::models::User;

#[derive(Deserialize, Validate)]
#[validate(authenticated)]
pub struct ConfirmPasswordInput {
    #[validate(required)]
    pub password: Password,
}

#[laravel::auth::page(confirm_password)]
pub async fn create(inertia: Inertia) -> Response {
    inertia.render("Auth/ConfirmPassword", props! {}).into_response()
}

pub async fn store(auth: Auth<User>, input: ValidRequest<ConfirmPasswordInput>) -> laravel::Result<Redirect> {
    auth.confirm_password(&input.password).await?;
    Ok(Redirect::intended(home, ()))
}
