use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE reconciliations
             ADD COLUMN cancelled_at TIMESTAMPTZ,
             ADD COLUMN cancelled_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
             ADD CONSTRAINT reconciliations_cancelled_at_check
                 CHECK ((status = 'cancelled') = (cancelled_at IS NOT NULL))"
    )
    .statement()
    .await?;
    Ok(())
}
