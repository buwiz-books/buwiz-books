use laravel::auth::{Authenticated, TwoFactor, TwoFactorAuthenticatable};
use laravel::http::Redirect;

use crate::models::User;

/// Cancels a setup. A page left open from before must not turn off what another tab turned on.
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    two_factor: TwoFactor<User>,
) -> laravel::Result<Redirect> {
    if !user.has_two_factor() {
        two_factor.disable().await?;
    }
    Ok(Redirect::to("/account/two-factor"))
}
