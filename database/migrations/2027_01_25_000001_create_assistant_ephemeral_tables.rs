use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE TABLE assistant_ephemeral_refs (
            id UUID PRIMARY KEY,
            workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            actor_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            thread_id UUID NOT NULL,
            turn_id UUID NOT NULL,
            role TEXT NOT NULL,
            purpose TEXT NOT NULL CHECK (purpose IN ('picker', 'scope', 'review')),
            missing_fields JSONB NOT NULL DEFAULT '[]'::jsonb,
            draft JSONB NOT NULL,
            expires_at TIMESTAMPTZ NOT NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        )"
    )
    .statement()
    .await?;

    db::query!(tx, "ALTER TABLE assistant_ephemeral_refs ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(tx, "ALTER TABLE assistant_ephemeral_refs FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(
        tx,
        "CREATE POLICY assistant_ephemeral_refs_owner ON assistant_ephemeral_refs FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)
         WITH CHECK (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "CREATE INDEX assistant_ephemeral_refs_expiry
         ON assistant_ephemeral_refs (workspace_id, actor_id, expires_at)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TABLE assistant_cancelled_turns (
            workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            actor_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            thread_id UUID NOT NULL,
            turn_id UUID NOT NULL,
            expires_at TIMESTAMPTZ NOT NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            PRIMARY KEY (workspace_id, actor_id, thread_id, turn_id)
        )"
    )
    .statement()
    .await?;

    db::query!(tx, "ALTER TABLE assistant_cancelled_turns ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(tx, "ALTER TABLE assistant_cancelled_turns FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(
        tx,
        "CREATE POLICY assistant_cancelled_turns_owner ON assistant_cancelled_turns FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)
         WITH CHECK (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "CREATE INDEX assistant_cancelled_turns_expiry
         ON assistant_cancelled_turns (workspace_id, actor_id, expires_at)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TABLE assistant_memory_proposals (
            id UUID PRIMARY KEY,
            workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            actor_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            nonce_hash TEXT NOT NULL CHECK (length(nonce_hash) = 64),
            key TEXT NOT NULL,
            value TEXT NOT NULL,
            kind TEXT NOT NULL CHECK (kind IN ('preference', 'note')),
            expires_at TIMESTAMPTZ NOT NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        )"
    )
    .statement()
    .await?;

    db::query!(tx, "ALTER TABLE assistant_memory_proposals ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(tx, "ALTER TABLE assistant_memory_proposals FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(
        tx,
        "CREATE POLICY assistant_memory_proposals_owner ON assistant_memory_proposals FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)
         WITH CHECK (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "CREATE INDEX assistant_memory_proposals_expiry
         ON assistant_memory_proposals (workspace_id, actor_id, expires_at)"
    )
    .statement()
    .await?;

    Ok(())
}
