//! Limits for what people can do with the address of an account before they sign in, whatever network they use.

use laravel::http::Request;
use laravel::rate_limit::{self, Limit};

use crate::http::middleware::is_known_browser;

#[derive(Clone, Copy)]
pub enum AccountAction {
    TryPassword,
    SendCode,
    SendPasswordLink,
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
        let limit = Self::new(action, email, is_known_browser(request, email).await?);
        // A refused request must not count for the hour, or the hourly limit's shorter wait would hide the real one.
        rate_limit::check(&limit.daily, Limit::per_day(30)).await??;
        rate_limit::attempt(&limit.hourly, Limit::per_hour(10)).await??;
        rate_limit::attempt(&limit.daily, Limit::per_day(30)).await??;
        Ok(limit)
    }

    fn new(action: AccountAction, email: &str, is_known: bool) -> Self {
        let action = match action {
            AccountAction::TryPassword => "password-tries",
            AccountAction::SendCode => "email-codes",
            AccountAction::SendPasswordLink => "password-links",
        };
        let browser = if is_known { "known" } else { "other" };
        Self {
            hourly: format!("{action}:hour:{browser}:{email}"),
            daily: format!("{action}:day:{browser}:{email}"),
        }
    }

    pub async fn clear(&self) -> laravel::Result<()> {
        rate_limit::clear(&self.hourly).await?;
        rate_limit::clear(&self.daily).await
    }

    /// Forgets the tries in every browser, for an owner who has just set a new password.
    pub async fn clear_password_tries(email: &str) -> laravel::Result<()> {
        for is_known in [true, false] {
            Self::new(AccountAction::TryPassword, email, is_known).clear().await?;
        }
        Ok(())
    }
}
