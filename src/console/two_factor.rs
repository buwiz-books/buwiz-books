use laravel::console::{Console, command};
use laravel::db;

use crate::http::handlers::two_factor::tell_owner;
use crate::mail::TwoFactorChange;
use crate::models::User;

/// Turn off two-factor sign-in for someone who lost their phone and their recovery codes.
#[command("two-factor:reset")]
pub async fn reset(
    /// Email address of the account. Check first that the request really comes from its owner.
    email: String,
    console: &mut Console,
) -> laravel::Result<()> {
    let email = email.trim().to_lowercase();
    let user_id: Option<i64> = db::query!(
        "UPDATE users SET two_factor = NULL, remember_token = NULL, updated_at = now()
         WHERE email = {email} AND two_factor IS NOT NULL
         RETURNING id"
    )
    .scalar()
    .await?;
    let Some(user_id) = user_id else {
        return Err(laravel::Error::msg(format!(
            "{email} has no account with two-factor sign-in."
        )));
    };
    db::query!("DELETE FROM sessions WHERE user_id = {user_id}")
        .delete()
        .await?;
    if let Some(user) = User::find(user_id as u64).await? {
        tell_owner(&user, TwoFactorChange::TurnedOff).await;
    }
    console.success(format!(
        "Two-factor sign-in is off for {email}, and the account is signed out everywhere."
    ));
    Ok(())
}
