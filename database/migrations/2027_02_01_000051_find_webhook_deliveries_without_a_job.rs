use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE webhook_deliveries ADD COLUMN queue_again_at TIMESTAMPTZ"
    )
    .statement()
    .await?;

    // The waits between the tries of a job take less than two hours together, so an older delivery has no job left. News
    // that old is not sent by itself: someone can replay it.
    db::query!(
        tx,
        "UPDATE webhook_deliveries
         SET status = 'failed',
             last_error = COALESCE(last_error, 'This delivery did not finish. Replay it to try again.'),
             next_retry_at = NULL, updated_at = now()
         WHERE status = 'pending' AND updated_at < now() - interval '1 day'"
    )
    .update()
    .await?;

    db::query!(
        tx,
        "UPDATE webhook_deliveries SET queue_again_at = now() + interval '5 minutes'
         WHERE status = 'pending' AND attempt_count = 0"
    )
    .update()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX idx_webhook_deliveries_queue_again ON webhook_deliveries (queue_again_at)
         WHERE status = 'pending' AND queue_again_at IS NOT NULL"
    )
    .statement()
    .await?;

    Ok(())
}
