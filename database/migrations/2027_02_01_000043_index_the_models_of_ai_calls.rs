use laravel::db::{self, Transaction};

/// Deleting a model or a connection looks for its calls.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE INDEX idx_ai_invocations_model ON ai_invocations (model_id) WHERE model_id IS NOT NULL"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX idx_ai_invocations_connection ON ai_invocations (connection_id) WHERE connection_id IS NOT NULL"
    )
    .statement()
    .await?;

    Ok(())
}
