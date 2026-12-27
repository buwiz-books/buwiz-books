//! Limits for what people can do with an email address, whatever network they use.

use laravel::http::Request;
use laravel::rate_limit::{self, Limit};

use crate::http::middleware::known_mark;

#[derive(Clone, Copy)]
pub enum AccountAction {
    TryPassword,
    TryTwoFactorCode,
    SendCode,
    SendPasswordLink,
    SendInvitation,
}

/// Browsers that were signed in to the account share a count of their own. Otherwise, a stranger could keep the
/// account's owner out by using up the tries.
///
/// In a new browser, the owner can still use the last link that a stranger asked for: it works for 60 minutes, and a
/// limit of 30 a day lets the next one through after 48.
pub struct AccountLimit {
    hourly: String,
    daily: String,
}

impl AccountLimit {
    pub async fn count(action: AccountAction, email: &str, request: &Request) -> laravel::Result<Self> {
        let known_mark = match action {
            // The browser is the sender's here, and the limit is about the address that gets the email.
            AccountAction::SendInvitation => None,
            _ => known_mark(request, email).await?,
        };
        let limit = Self::new(action, email, known_mark.as_deref());
        // A refused request must not count for the hour, or the hourly limit's shorter wait would hide the real one.
        rate_limit::check(&limit.daily, Limit::per_day(30)).await??;
        rate_limit::attempt(&limit.hourly, Limit::per_hour(10)).await??;
        rate_limit::attempt(&limit.daily, Limit::per_day(30)).await??;
        Ok(limit)
    }

    fn new(action: AccountAction, email: &str, known_mark: Option<&str>) -> Self {
        let action = match action {
            AccountAction::TryPassword => "password-tries",
            AccountAction::TryTwoFactorCode => "two-factor-codes",
            AccountAction::SendCode => "email-codes",
            AccountAction::SendPasswordLink => "password-links",
            AccountAction::SendInvitation => "invitations",
        };
        let browser = known_mark.unwrap_or("other");
        Self {
            hourly: format!("{action}:hour:{browser}:{email}"),
            daily: format!("{action}:day:{browser}:{email}"),
        }
    }

    pub async fn clear(&self) -> laravel::Result<()> {
        rate_limit::clear(&self.hourly).await?;
        rate_limit::clear(&self.daily).await
    }

    /// Forgets the tries of this browser once the code of the authenticator app completes the sign-in.
    pub async fn forget_password_tries(email: &str, request: &Request) -> laravel::Result<()> {
        let known_mark = known_mark(request, email).await?;
        Self::new(AccountAction::TryPassword, email, known_mark.as_deref())
            .clear()
            .await
    }

    /// Lets the owner sign in from any browser with a new password. Known browsers get a new mark with it, and so a new
    /// count.
    pub async fn clear_password_tries(email: &str) -> laravel::Result<()> {
        Self::new(AccountAction::TryPassword, email, None).clear().await
    }
}
