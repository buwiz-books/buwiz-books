use laravel::db::{self, Transaction};

/// Empty until the person picks a language.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE users ADD COLUMN locale TEXT NULL CHECK (locale ~ '^[a-z]{{2,3}}$')"
    )
    .statement()
    .await?;

    Ok(())
}
