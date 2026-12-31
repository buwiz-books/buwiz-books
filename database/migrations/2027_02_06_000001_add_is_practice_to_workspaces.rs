use laravel::db::{self, Transaction};

/// A practice business sends nothing out. Every business that is there already is a real one.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE workspaces ADD COLUMN is_practice BOOLEAN NOT NULL DEFAULT FALSE"
    )
    .statement()
    .await?;

    Ok(())
}
