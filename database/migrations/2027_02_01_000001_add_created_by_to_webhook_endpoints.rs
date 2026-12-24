use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE webhook_endpoints
         ADD COLUMN created_by BIGINT REFERENCES users(id) ON DELETE SET NULL"
    )
    .statement()
    .await?;

    // Until now, the tokens of a member kept working after the member was removed.
    db::query!(
        tx,
        "UPDATE workspace_api_tokens leftover
         SET revoked_at = now()
         WHERE leftover.revoked_at IS NULL
           AND leftover.created_by IS NOT NULL
           AND NOT EXISTS (
               SELECT 1 FROM workspace_members creator
               WHERE creator.workspace_id = leftover.workspace_id
                 AND creator.user_id = leftover.created_by
           )"
    )
    .update()
    .await?;

    Ok(())
}
