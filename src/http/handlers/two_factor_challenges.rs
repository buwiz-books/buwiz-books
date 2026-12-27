use laravel::auth::TwoFactor;
use laravel::hash::Password;
use laravel::http::{IntoResponse, Response};
use laravel::inertia::{Inertia, props};
use laravel::validation::{ValidRequest, Validate};
use serde::Deserialize;

use crate::account_limit::{AccountAction, AccountLimit};
use crate::http::handlers::auth::{see_other, signed_in};
use crate::http::handlers::two_factor::without_spaces;
use crate::models::User;

#[derive(Deserialize, Validate)]
#[validate(anyone)]
pub struct ChallengeInput {
    #[validate(required, max_length(100))]
    pub code: Password,
}

#[laravel::auth::page(two_factor_challenge)]
pub async fn create(two_factor: TwoFactor<User>, inertia: Inertia) -> laravel::Result<Response> {
    if two_factor.challenged_user().await?.is_none() {
        return Ok(see_other("/login"));
    }
    Ok(inertia.render("Auth/TwoFactorChallenge", props! {}).into_response())
}

pub async fn store(two_factor: TwoFactor<User>, input: ValidRequest<ChallengeInput>) -> laravel::Result<Response> {
    let request = input.request();
    let limit = match two_factor.challenged_user().await? {
        Some(user) => Some(AccountLimit::count(AccountAction::TryTwoFactorCode, &user.email, request).await?),
        None => None,
    };
    let user = two_factor.challenge(&without_spaces(&input.code)).await?;
    if let Some(limit) = limit {
        limit.clear().await?;
    }
    AccountLimit::forget_password_tries(&user.email, request).await?;
    signed_in(&user, request, None).await
}
