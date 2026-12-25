use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(tx, "REVOKE UPDATE, DELETE ON activity_logs FROM app_runtime")
        .statement()
        .await?;

    Ok(())
}
