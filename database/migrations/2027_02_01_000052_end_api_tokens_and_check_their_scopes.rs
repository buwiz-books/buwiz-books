use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(tx, "ALTER TABLE workspace_api_tokens ADD COLUMN expires_at TIMESTAMPTZ")
        .statement()
        .await?;

    db::query!(
        tx,
        "UPDATE workspace_api_tokens SET expires_at = now() + interval '1 year' WHERE revoked_at IS NULL"
    )
    .update()
    .await?;

    db::query!(
        tx,
        "UPDATE workspace_api_tokens
         SET scopes = CASE WHEN scopes && ARRAY['*', 'tax:read'] THEN ARRAY['tax:read'] ELSE ARRAY[]::text[] END
         WHERE NOT scopes <@ ARRAY['tax:read']"
    )
    .update()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE workspace_api_tokens
         ADD CONSTRAINT workspace_api_tokens_scopes_check CHECK (scopes <@ ARRAY['tax:read'])"
    )
    .statement()
    .await?;

    Ok(())
}
