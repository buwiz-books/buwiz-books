use laravel::db::{self, Transaction};

/// The language is empty until the person picks one, and the business until the person opens one.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE users ADD COLUMN locale TEXT NULL CHECK (locale ~ '^[a-z]{{2,3}}$'),
                           ADD COLUMN last_workspace_id UUID NULL REFERENCES workspaces(id) ON DELETE SET NULL"
    )
    .statement()
    .await?;

    Ok(())
}
