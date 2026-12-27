use laravel::mail::{Mailable, Message};

#[derive(Debug, Clone)]
pub struct EmailOtpMailable {
    pub code: String,
    pub expires_in_minutes: i32,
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

/// Tells the owner when somebody else who knows the password turns it on.
#[derive(Debug, Clone)]
pub struct TwoFactorEnabledMailable;

impl Mailable for TwoFactorEnabledMailable {
    fn build(&self) -> laravel::Result<Message> {
        Ok(Message::new()
            .subject("Two-factor sign-in is on for Books")
            .text(
                "Signing in to your Books account now also asks for a code from an authenticator app. Your other devices are signed out.\n\nIf you didn't turn this on, somebody else knows your password. Ask the people who run Books for you to turn it off, and then set a new password.",
            )
            .tag("category", "auth_two_factor_enabled"))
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
