use laravel::db::{self, Transaction};

/// The names stay when the model is deleted, so they are copied and not looked up. Calls from before get the names of
/// the model they still point to, and one try each: how often they were really sent is not known.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE ai_invocations
             ADD COLUMN provider_kind TEXT,
             ADD COLUMN model_name TEXT,
             ADD COLUMN prompt_fingerprint TEXT,
             ADD COLUMN http_attempts INTEGER NOT NULL DEFAULT 1 CHECK (http_attempts >= 0)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "UPDATE ai_invocations i
         SET provider_kind = c.kind, model_name = m.model_id
         FROM ai_models m
         JOIN ai_connections c ON c.id = m.connection_id
         WHERE m.id = i.model_id"
    )
    .update()
    .await?;

    db::query!(
        tx,
        "UPDATE ai_invocations SET http_attempts = 0 WHERE status = 'rejected'"
    )
    .update()
    .await?;

    Ok(())
}
