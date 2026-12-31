pub mod activity;
mod approval;
pub mod attachments;
pub mod codemode_query;
pub mod draft_preview;
pub mod exceptions;
pub mod memories;
pub mod periods;
pub mod plan;
pub mod reconciliation_preview;
pub mod runs;
pub mod threads;
pub mod tmp;
pub mod tokens;

use laravel::config::app::Environment;

use crate::config::services::Assistant;

pub(crate) const CHAT_CLOSED: &str = "The chat is not open on this server.";

/// A live server never opens the chat by accident: without a setting it is only open on a local machine and in tests.
fn chat_opens(environment: &Environment, setting: Option<bool>) -> bool {
    setting.unwrap_or(matches!(environment, Environment::Local | Environment::Testing))
}

/// Whether this server offers the chat at all. Each workspace can also turn off its own.
pub(crate) fn chat_is_open() -> bool {
    let config = laravel::config();
    chat_opens(&config.app.env, config.section::<Assistant>().chat)
}

/// Lets each query of the open transaction run for ten seconds. A read whose size the user chooses can take longer.
pub(crate) async fn limit_reads_in_context() -> laravel::Result<()> {
    laravel::db::query!("SELECT set_config('statement_timeout', '10s', true)")
        .statement()
        .await?;
    Ok(())
}

/// Whether a read was stopped by its time limit or by its limit for waiting on a lock.
pub(crate) fn took_too_long(error: &laravel::Error) -> bool {
    error
        .downcast_ref::<laravel::db::DatabaseError>()
        .and_then(|error| error.as_server_error())
        .is_some_and(|stopped| matches!(stopped.code.as_deref(), Some("57014" | "55P03")))
}

pub(crate) async fn limit_inference(workspace: laravel::str::Uuid, actor: i64) -> laravel::Result<()> {
    use laravel::rate_limit::{self, Limit};

    rate_limit::attempt(&format!("assistant:user:{actor}"), Limit::per_minute(20)).await??;
    rate_limit::attempt(&format!("assistant:workspace:{workspace}"), Limit::per_minute(60)).await??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chat_is_closed_on_a_live_server_without_any_setting() {
        let live = [
            Environment::Production,
            Environment::Staging,
            Environment::Other("preview".into()),
        ];
        for environment in &live {
            assert!(!chat_opens(environment, None));
            assert!(chat_opens(environment, Some(true)));
        }
        for environment in [Environment::Local, Environment::Testing] {
            assert!(chat_opens(&environment, None));
            assert!(!chat_opens(&environment, Some(false)));
        }
    }
}
