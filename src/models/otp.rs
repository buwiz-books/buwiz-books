use std::time::Duration;

use laravel::db;
use laravel::http::client;
use laravel::mail::{self, Mailable};
use laravel::model::model;
use laravel::str::{self, Uuid};
use laravel::task;
use laravel::time::Timestamp;
use rand::RngExt;
use sha2::{Digest, Sha256};

#[model]
pub struct EmailOtpCode {
    pub id: Uuid,
    pub email: String,
    pub user_id: Option<i64>,
    #[serde(skip)]
    pub code_hash: String,
    pub attempts: i32,
    pub max_attempts: i32,
    pub expires_at: Timestamp,
    pub consumed_at: Option<Timestamp>,
    pub created_at: Timestamp,
}

impl EmailOtpCode {
    pub const LIFETIME_MINUTES: i32 = 10;
    // The mail gets 10 seconds, and the lock of a send lasts 15: longer than the mail can take, and shorter than the 20
    // seconds that a stopping server waits for background work.
    pub const MAIL_LIMIT: Duration = Duration::from_secs(10);
    pub const SEND_LOCK: Duration = Duration::from_secs(15);
    pub const REFUSED: &str = "This code doesn't work. Use the newest code we sent, or ask for a new one.";

    /// Emails a new 6-digit code, which then replaces the one sent before. Only its hash is stored.
    ///
    /// Count it with an `AccountLimit` first. As each code allows five tries, that also limits how often someone can
    /// guess.
    pub async fn send<M: Mailable + 'static>(email: &str, mailable: impl FnOnce(String) -> M) -> laravel::Result<()> {
        Self::send_within(Self::MAIL_LIMIT, email, mailable).await
    }

    /// A mail that takes longer than `mail_limit` may still arrive, so its code is stored too. A mail that failed for
    /// sure stores no code. Storing a code has no limit.
    pub async fn send_within<M: Mailable + 'static>(
        mail_limit: Duration,
        email: &str,
        mailable: impl FnOnce(String) -> M,
    ) -> laravel::Result<()> {
        let code = format!("{:06}", rand::rng().random_range(0..1_000_000));
        let code_hash = hash_code(email, &code);
        let (email, mailable) = (email.to_owned(), mailable(code));
        // A spawned task finishes even when the person leaves the page, so a code that was sent is stored too.
        task::spawn(async move {
            let mailed = task::timeout(mail_limit, mail::to(&email).send(mailable)).await;
            if let Err(error) = mailed.and_then(|mailed| mailed) {
                if !ran_out_of_time(&error) {
                    return Err(error);
                }
                tracing::warn!(%error, "the email with a code is slow and may still arrive");
            }

            // Together, so the earlier code works until the new one is stored.
            db::transaction(async |_| {
                db::query!(
                    "UPDATE email_otp_codes
                     SET consumed_at = now()
                     WHERE email = {email} AND consumed_at IS NULL"
                )
                .update()
                .await?;

                let (id, lifetime) = (str::uuid(), Self::LIFETIME_MINUTES);
                // Only the last code counts. Each test runs in one transaction, where now() never changes.
                db::query!(
                    "INSERT INTO email_otp_codes (id, email, user_id, code_hash, expires_at, created_at)
                     VALUES ({id}, {email}, (SELECT id FROM users WHERE email = {email}), {code_hash},
                             now() + make_interval(mins => {lifetime}), clock_timestamp())"
                )
                .insert()
                .await?;
                Ok(())
            })
            .await
        })
        .await?
    }

    /// Whether the last code sent to `email` can still be used.
    pub async fn is_usable(email: &str) -> laravel::Result<bool> {
        let usable: Option<bool> = db::query!(
            "SELECT consumed_at IS NULL AND expires_at > now() AND attempts < max_attempts
             FROM email_otp_codes
             WHERE email = {email}
             ORDER BY created_at DESC
             LIMIT 1"
        )
        .scalar()
        .await?;
        Ok(usable.unwrap_or(false))
    }

    /// Uses up the last code sent to `email` when `code` matches it.
    pub async fn redeem(email: &str, code: &str) -> laravel::Result<bool> {
        let code_hash = hash_code(email, code);
        // One statement counts the try and compares the code, so tries sent at the same time can't pass the limit.
        let matched: Option<bool> = db::query!(
            "UPDATE email_otp_codes
             SET attempts = attempts + 1,
                 consumed_at = CASE WHEN code_hash = {code_hash} THEN now() END
             WHERE id = (
                 SELECT id FROM email_otp_codes WHERE email = {email} ORDER BY created_at DESC LIMIT 1
             )
               AND consumed_at IS NULL
               AND expires_at > now()
               AND attempts < max_attempts
             RETURNING consumed_at IS NOT NULL"
        )
        .update_returning_as()
        .await?;
        Ok(matched.unwrap_or(false))
    }

    /// Codes are also sent to people who never sign in, so their addresses must not stay.
    pub async fn purge_expired() -> laravel::Result<()> {
        db::query!("DELETE FROM email_otp_codes WHERE expires_at < now() - INTERVAL '1 day'")
            .delete()
            .await?;
        Ok(())
    }
}

/// The limit of the mailer's own request to the provider can also end the wait.
fn ran_out_of_time(error: &laravel::Error) -> bool {
    error.is::<task::TimedOut>()
        || error
            .chain()
            .filter_map(|cause| cause.downcast_ref::<client::Error>())
            .any(client::Error::is_timeout)
}

fn hash_code(email: &str, code: &str) -> String {
    hex::encode(Sha256::digest(format!("{email}:{code}")))
}
