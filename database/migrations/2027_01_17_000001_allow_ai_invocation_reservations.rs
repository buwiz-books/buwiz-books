use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE ai_invocations DROP CONSTRAINT ai_invocations_status_check"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE ai_invocations
         ADD CONSTRAINT ai_invocations_status_check
         CHECK (status IN ('ok', 'error', 'rejected', 'reserved'))"
    )
    .statement()
    .await?;

    Ok(())
}
