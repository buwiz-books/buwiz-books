use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE TABLE assistant_approvals (
            workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            actor_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            thread_id UUID NOT NULL,
            turn_id UUID NOT NULL,
            action_id UUID NOT NULL,
            review_id UUID NOT NULL,
            operation TEXT NOT NULL,
            nonce_hash TEXT NOT NULL CHECK (length(nonce_hash) = 64),
            binding_hash TEXT NOT NULL CHECK (length(binding_hash) = 64),
            expires_at TIMESTAMPTZ NOT NULL,
            PRIMARY KEY (workspace_id, actor_id, action_id),
            UNIQUE (workspace_id, actor_id, thread_id, turn_id)
        )"
    )
    .statement()
    .await?;
    db::query!(tx, "ALTER TABLE assistant_approvals ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(tx, "ALTER TABLE assistant_approvals FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(
        tx,
        "CREATE POLICY assistant_approval_owner ON assistant_approvals FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "CREATE INDEX assistant_approvals_expiry ON assistant_approvals(workspace_id, actor_id, expires_at)"
    )
    .statement()
    .await?;
    Ok(())
}
