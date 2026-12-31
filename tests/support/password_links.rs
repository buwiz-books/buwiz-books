use std::time::Duration;

use app::mail::PasswordLinkMailable;
use laravel::mail::MailFake;
use laravel::task;
use laravel::time::ToSpan;

/// Waits for the background work until at least `count` emails with a password link are queued.
pub async fn wait_for_links(mail: &MailFake, count: usize) {
    task::timeout(30.seconds(), async {
        while mail.queued::<PasswordLinkMailable>().len() < count {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("an email with a link");
}
