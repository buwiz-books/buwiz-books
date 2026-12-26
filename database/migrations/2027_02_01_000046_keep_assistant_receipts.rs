use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "REVOKE UPDATE, DELETE ON assistant_write_receipts, assistant_reconciliation_receipts FROM app_runtime"
    )
    .statement()
    .await?;

    Ok(())
}
