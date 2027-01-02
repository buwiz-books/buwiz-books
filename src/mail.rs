use laravel::lang;
use laravel::mail::{Mailable, Message};

use crate::knock::Knock;
use crate::models::EmailOtpCode;

#[derive(Debug, Clone)]
pub struct EmailOtpMailable {
    pub code: String,
    pub expires_in_minutes: i32,
}

impl EmailOtpMailable {
    pub(crate) fn new(code: String) -> Self {
        Self {
            code,
            expires_in_minutes: EmailOtpCode::LIFETIME_MINUTES,
        }
    }
}

impl Mailable for EmailOtpMailable {
    fn build(&self) -> laravel::Result<Message> {
        Ok(Message::new()
            .subject("Your Books sign-in code")
            .text(format!(
                "Your one-time sign-in code is: {}\n\nThis code expires in {} minutes and can only be used once.\n\nIf you didn't try to sign in to Books, ignore this email and don't share the code.",
                self.code, self.expires_in_minutes
            ))
            .tag("category", "auth_otp"))
    }
}

#[derive(Debug, Clone)]
pub struct EmailVerificationMailable {
    pub code: String,
    pub expires_in_minutes: i32,
}

impl Mailable for EmailVerificationMailable {
    fn build(&self) -> laravel::Result<Message> {
        Ok(Message::new()
            .subject("Confirm your email for Books")
            .text(format!(
                "Enter this code in Books to confirm your email address: {}\n\nThis code expires in {} minutes and can only be used once.\n\nIf you didn't sign up for Books, ignore this email and don't share the code.",
                self.code, self.expires_in_minutes
            ))
            .tag("category", "auth_email_verification"))
    }
}

#[derive(Debug, Clone)]
pub struct PasswordLinkMailable {
    pub url: String,
}

impl Mailable for PasswordLinkMailable {
    fn build(&self) -> laravel::Result<Message> {
        Ok(Message::new()
            .subject("Set your password for Books")
            .text(format!(
                "Set a new password for your Books account: {}\n\nThis link works for 60 minutes and can only be used once. If you asked for more than one, use the link in the newest email.\n\nIf you didn't ask for this link, ignore this email. Your account stays as it is.",
                self.url
            ))
            .tag("category", "auth_password_link"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TwoFactorChange {
    TurnedOn,
    TurnedOff,
    CodesReplaced,
}

/// Tells the owner, in case somebody else who knows the password changed it.
#[derive(Debug, Clone)]
pub struct TwoFactorChangedMailable {
    pub change: TwoFactorChange,
}

impl Mailable for TwoFactorChangedMailable {
    fn build(&self) -> laravel::Result<Message> {
        let (subject, news, help) = match self.change {
            TwoFactorChange::TurnedOn => (
                "Two-factor sign-in is on for Books",
                "Signing in to your Books account now also asks for a code from an authenticator app. Your other devices are signed out.",
                "Then ask the people who run Books for you to turn two-factor sign-in off.",
            ),
            TwoFactorChange::TurnedOff => (
                "Two-factor sign-in is off for Books",
                "Signing in to your Books account no longer asks for a code from an authenticator app. Your other devices are signed out.",
                "Then turn two-factor sign-in on again.",
            ),
            TwoFactorChange::CodesReplaced => (
                "You have new recovery codes for Books",
                "The recovery codes of your Books account were replaced. The old ones no longer work.",
                "Then sign in and replace the recovery codes again.",
            ),
        };
        let password_page = format!("{}/forgot-password", laravel::config().app.url);
        Ok(Message::new()
            .subject(subject)
            .text(format!(
                "{news}\n\nIf this wasn't you, somebody else knows your password. Set a new one right away, which signs them out: {password_page}\n{help}"
            ))
            .tag("category", "auth_two_factor_changed"))
    }
}

#[derive(Debug, Clone)]
pub struct WorkspaceInvitationMailable {
    pub workspace_name: String,
    pub role: String,
    pub token: String,
    pub accept_url: String,
}

impl Mailable for WorkspaceInvitationMailable {
    fn build(&self) -> laravel::Result<Message> {
        Ok(Message::new()
            .subject(format!("You're invited to join {}", self.workspace_name))
            .text(format!(
                "You have been invited to join {0} as {1}.\n\nAccept your invitation: {2}\n\nIf {0} invited you more than once, use the link in the newest email.",
                self.workspace_name, self.role, self.accept_url
            ))
            .tag("category", "workspace_invitation"))
    }
}

/// Asks a person whom no phone asked how the day of their shop was.
#[derive(Debug, Clone)]
pub struct KnockMailable {
    pub shop_name: String,
    pub knock: Knock,
    pub url: String,
    /// Push is on, and no phone of the person is on the list. Only then does the page My account help them.
    pub can_add_phone: bool,
}

impl Mailable for KnockMailable {
    fn build(&self) -> laravel::Result<Message> {
        let words = self.knock.words();
        let mut text = format!("{words}\n\n{}", self.url);
        if self.can_add_phone {
            let help = lang::get!("Add your phone in your account, and it knocks instead.");
            text = format!("{text}\n\n{help}");
        }
        Ok(Message::new()
            .subject(format!("{}: {words}", self.shop_name))
            .text(text)
            .tag("category", "knock"))
    }
}
