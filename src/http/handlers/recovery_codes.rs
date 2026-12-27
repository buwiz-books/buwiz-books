use laravel::auth::{Authenticated, TwoFactor, TwoFactorAuthenticatable};
use laravel::http::Redirect;

use crate::http::handlers::two_factor::tell_owner;
use crate::mail::TwoFactorChange;
use crate::models::User;

pub async fn store(Authenticated(user): Authenticated<User>, two_factor: TwoFactor<User>) -> laravel::Result<Redirect> {
    two_factor.regenerate_recovery_codes().await?;
    if user.has_two_factor() {
        tell_owner(&user, TwoFactorChange::CodesReplaced).await;
    }
    Ok(Redirect::to("/account/two-factor"))
}
