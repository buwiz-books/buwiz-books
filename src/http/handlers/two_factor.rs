use laravel::auth::{Authenticated, TwoFactor, TwoFactorAuthenticatable};
use laravel::hash::Password;
use laravel::http::{IntoResponse, Redirect, Response};
use laravel::inertia::{Inertia, props};
use laravel::mail;
use laravel::validation::{ValidRequest, Validate};
use serde::Deserialize;
use serde_json::json;

use crate::mail::{TwoFactorChange, TwoFactorChangedMailable};
use crate::models::User;

const PAGE: &str = "/account/two-factor";

#[derive(Deserialize, Validate)]
#[validate(authenticated)]
pub struct FirstCodeInput {
    #[validate(required, max_length(100))]
    pub code: Password,
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    two_factor: TwoFactor<User>,
    inertia: Inertia,
) -> laravel::Result<Response> {
    let setup = match two_factor.pending()? {
        Some(setup) => Some(json!({ "qr_code": setup.qr_code_svg()?, "key": setup.secret() })),
        None => None,
    };
    let recovery_codes = user.two_factor.as_ref().map(|credentials| credentials.recovery_codes());
    Ok(inertia
        .render(
            "Account/TwoFactor",
            props! {
                setup => setup,
                recoveryCodes => recovery_codes,
            },
        )
        .into_response())
}

pub async fn store(two_factor: TwoFactor<User>) -> laravel::Result<Redirect> {
    two_factor.enable().await?;
    Ok(Redirect::to(PAGE))
}

/// Turns it on, once the first code shows that the app has the key.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    two_factor: TwoFactor<User>,
    input: ValidRequest<FirstCodeInput>,
) -> laravel::Result<Redirect> {
    two_factor.confirm(&without_spaces(&input.code)).await?;
    tell_owner(&user, TwoFactorChange::TurnedOn).await;
    Ok(Redirect::to(PAGE))
}

/// The change is saved by now, so a failed email must not look like a failed change.
pub(crate) async fn tell_owner(user: &User, change: TwoFactorChange) {
    let email = TwoFactorChangedMailable { change };
    if let Err(error) = mail::to(&user.email).queue(email).await {
        laravel::report(error);
    }
}

/// Many apps show a code as `123 456`.
pub(crate) fn without_spaces(code: &Password) -> Password {
    code.as_str().split_whitespace().collect::<String>().into()
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    two_factor: TwoFactor<User>,
) -> laravel::Result<Redirect> {
    two_factor.disable().await?;
    if user.has_two_factor() {
        tell_owner(&user, TwoFactorChange::TurnedOff).await;
    }
    Ok(Redirect::to(PAGE))
}
