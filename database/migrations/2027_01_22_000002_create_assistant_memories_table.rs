use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE TABLE assistant_memories (
            id UUID NOT NULL PRIMARY KEY,
            workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            actor_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            key TEXT NOT NULL CHECK (length(trim(key)) BETWEEN 1 AND 80),
            value TEXT NOT NULL CHECK (length(trim(value)) BETWEEN 1 AND 500),
            kind TEXT NOT NULL DEFAULT 'preference' CHECK (kind IN ('preference', 'note')),
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            UNIQUE (workspace_id, actor_id, kind, key)
        )"
    )
    .statement()
    .await?;

    db::query!(tx, "ALTER TABLE assistant_memories ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(tx, "ALTER TABLE assistant_memories FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(
        tx,
        "CREATE POLICY assistant_memory_owner ON assistant_memories FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)
         WITH CHECK (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX idx_assistant_memories_owner ON assistant_memories (workspace_id, actor_id, updated_at DESC)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "GRANT SELECT, INSERT, UPDATE, DELETE ON assistant_memories TO app_runtime"
    )
    .statement()
    .await?;

    Ok(())
}
