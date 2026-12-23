use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // Revokes what is left over: invitations from before the person joined, invitations from people who are no longer
    // members, and all but the newest for the same address.
    db::query!(
        tx,
        "UPDATE workspace_invitations leftover
         SET revoked_at = now(), updated_at = now()
         WHERE leftover.accepted_at IS NULL
           AND leftover.revoked_at IS NULL
           AND (
               EXISTS (
                   SELECT 1 FROM workspace_invitations other
                   WHERE other.workspace_id = leftover.workspace_id
                     AND lower(other.email) = lower(leftover.email)
                     AND (
                         other.accepted_at > leftover.created_at
                         OR (
                             other.accepted_at IS NULL
                             AND other.revoked_at IS NULL
                             AND (other.created_at, other.id) > (leftover.created_at, leftover.id)
                         )
                     )
               )
               OR NOT EXISTS (
                   SELECT 1 FROM workspace_members sender
                   WHERE sender.workspace_id = leftover.workspace_id
                     AND sender.user_id = leftover.invited_by
               )
           )"
    )
    .update()
    .await?;

    db::query!(
        tx,
        "CREATE UNIQUE INDEX idx_workspace_invitations_one_open
         ON workspace_invitations (workspace_id, lower(email))
         WHERE accepted_at IS NULL AND revoked_at IS NULL"
    )
    .statement()
    .await?;

    Ok(())
}
