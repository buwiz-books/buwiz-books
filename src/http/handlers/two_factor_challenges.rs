use laravel::auth::TwoFactor;
use laravel::hash::Password;
use laravel::http::{IntoResponse, Response};
use laravel::inertia::{Inertia, props};
use laravel::rate_limit::{self, Limit};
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
    let limits = match two_factor.challenged_user().await? {
        Some(user) => {
            // The framework refuses a sixth code in a minute unread, so that one must not count for the hour.
            let minute = format!("two-factor-codes:minute:{}", user.id);
            rate_limit::check(&minute, Limit::per_minute(5)).await??;
            let limit = AccountLimit::count(AccountAction::TryTwoFactorCode, &user.email, request).await?;
            // All browsers share the minute, so a try that the hour refuses must not take a place in it.
            rate_limit::attempt(&minute, Limit::per_minute(5)).await??;
            Some((minute, limit))
        }
        None => None,
    };
    let user = two_factor.challenge(&without_spaces(&input.code)).await?;
    if let Some((minute, limit)) = limits {
        rate_limit::clear(&minute).await?;
        limit.clear().await?;
    }
    AccountLimit::forget_password_tries(&user.email, request).await?;
    signed_in(&user, request, None).await
}
