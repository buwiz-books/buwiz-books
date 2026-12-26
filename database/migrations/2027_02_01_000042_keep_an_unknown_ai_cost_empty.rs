use laravel::db::{self, Transaction};

/// A call without token counts has an unknown cost. These rows held 0, so no total changes.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "UPDATE ai_invocations SET cost_usd = NULL
         WHERE cost_usd = 0 AND (tokens_in IS NULL OR tokens_out IS NULL)"
    )
    .update()
    .await?;

    Ok(())
}
