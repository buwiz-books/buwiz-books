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

pub(crate) async fn limit_inference(workspace: laravel::str::Uuid, actor: i64) -> laravel::Result<()> {
    use laravel::rate_limit::{self, Limit};

    rate_limit::attempt(&format!("assistant:user:{actor}"), Limit::per_minute(20)).await??;
    rate_limit::attempt(&format!("assistant:workspace:{workspace}"), Limit::per_minute(60)).await??;
    Ok(())
}
