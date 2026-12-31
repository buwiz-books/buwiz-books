use laravel::config::app::Environment;
use laravel::db;

use crate::config::services::SignUp;
use crate::models::User;
use crate::tenancy::with_admin_context;

pub(crate) const INVITATION_NEEDED: &str =
    "Only invited people can create an account. Ask the owner of your business for an invitation.";
/// The sign-up form also answers people who have an account.
pub(crate) const SIGN_UP_REFUSED: &str = "Only invited people can create an account. Ask the owner of your business for an invitation. If you already have an account, sign in instead.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SignUpMode {
    Open,
    Invited,
}

/// A live server never opens by accident: only the word `open` opens it.
fn mode_for(environment: &Environment, setting: Option<&str>) -> SignUpMode {
    let setting = setting.map(str::trim).filter(|setting| !setting.is_empty());
    match (setting, environment) {
        (Some("open"), _) | (None, Environment::Local | Environment::Testing) => SignUpMode::Open,
        _ => SignUpMode::Invited,
    }
}

pub(crate) fn is_open() -> bool {
    let config = laravel::config();
    let setting = config.section::<SignUp>().mode.as_deref();
    mode_for(&config.app.env, setting) == SignUpMode::Open
}

fn is_founder(email: &str) -> bool {
    let config = laravel::config();
    let email = email.trim().to_lowercase();
    !email.is_empty()
        && config
            .section::<SignUp>()
            .founders
            .iter()
            .any(|founder| founder.trim().to_lowercase() == email)
}

pub(crate) fn may_create_workspace(user: &User) -> bool {
    is_open() || is_founder(&user.email)
}

pub(crate) async fn may_open_account(email: &str) -> laravel::Result<bool> {
    if is_open() || is_founder(email) {
        return Ok(true);
    }
    let email = email.trim().to_lowercase();
    let is_invited: Option<bool> = with_admin_context(async move || {
        db::query!(
            "SELECT EXISTS(
                 SELECT 1
                 FROM workspace_invitations
                 WHERE lower(email) = {email}
                   AND accepted_at IS NULL
                   AND revoked_at IS NULL
                   AND expires_at > now()
             )"
        )
        .scalar()
        .await
    })
    .await?;
    Ok(is_invited.unwrap_or(false))
}

/// Whether a sign-in code goes to this address: it has an account, or may open one.
pub(crate) async fn may_get_code(email: &str) -> laravel::Result<bool> {
    Ok(may_open_account(email).await? || has_account(email).await?)
}

pub(crate) async fn has_account(email: &str) -> laravel::Result<bool> {
    let email = email.trim().to_lowercase();
    let has_account: Option<bool> = db::query!("SELECT EXISTS(SELECT 1 FROM users WHERE email = {email})")
        .scalar()
        .await?;
    Ok(has_account.unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_live_server_is_invited_only_without_any_setting() {
        let live = [
            Environment::Production,
            Environment::Staging,
            Environment::Other("preview".into()),
        ];
        for environment in &live {
            assert_eq!(mode_for(environment, None), SignUpMode::Invited);
            assert_eq!(mode_for(environment, Some(" ")), SignUpMode::Invited);
            assert_eq!(mode_for(environment, Some("open")), SignUpMode::Open);
        }
        for environment in [Environment::Local, Environment::Testing] {
            assert_eq!(mode_for(&environment, None), SignUpMode::Open);
            assert_eq!(mode_for(&environment, Some("invited")), SignUpMode::Invited);
            assert_eq!(mode_for(&environment, Some("opne")), SignUpMode::Invited);
        }
    }
}
