use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // A page that stays as proof does not belong to the attached statement any more, so the next statement can have a
    // page with the same number.
    db::query!(
        tx,
        "ALTER TABLE reconciliation_statement_pages
             ADD COLUMN kept_as_proof BOOLEAN NOT NULL DEFAULT FALSE,
             ADD COLUMN file_sha256 TEXT,
             DROP CONSTRAINT reconciliation_statement_pages_reconciliation_id_page_index_key"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "CREATE UNIQUE INDEX reconciliation_statement_pages_attached
         ON reconciliation_statement_pages (reconciliation_id, page_index)
         WHERE NOT kept_as_proof"
    )
    .statement()
    .await?;
    Ok(())
}
