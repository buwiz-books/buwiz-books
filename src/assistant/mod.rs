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
