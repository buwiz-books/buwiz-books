use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE INDEX idx_ingestion_items_committed_journal
         ON ingestion_items (workspace_id, committed_journal_id)
         WHERE committed_journal_id IS NOT NULL"
    )
    .statement()
    .await?;
    Ok(())
}
