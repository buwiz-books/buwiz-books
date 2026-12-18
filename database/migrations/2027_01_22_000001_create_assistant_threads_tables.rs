use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE TABLE assistant_threads (
            id UUID NOT NULL PRIMARY KEY,
            workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            actor_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            title TEXT NOT NULL CHECK (length(trim(title)) BETWEEN 1 AND 120),
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            expires_at TIMESTAMPTZ NOT NULL DEFAULT (NOW() + INTERVAL '30 days')
        )"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TABLE assistant_turns (
            id UUID NOT NULL PRIMARY KEY,
            thread_id UUID NOT NULL REFERENCES assistant_threads(id) ON DELETE CASCADE,
            workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            actor_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            invocation_id UUID,
            question TEXT NOT NULL CHECK (length(question) <= 4000),
            operation TEXT,
            result_kind TEXT,
            tokens JSONB NOT NULL DEFAULT '{{}}'::jsonb,
            scope_ref UUID,
            scope_expires_at TIMESTAMPTZ,
            elapsed_ms INTEGER CHECK (elapsed_ms IS NULL OR elapsed_ms >= 0),
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
        )"
    )
    .statement()
    .await?;

    db::query!(tx, "ALTER TABLE assistant_threads ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(tx, "ALTER TABLE assistant_threads FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(
        tx,
        "CREATE POLICY assistant_thread_owner ON assistant_threads FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)
         WITH CHECK (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)"
    )
    .statement()
    .await?;

    db::query!(tx, "ALTER TABLE assistant_turns ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(tx, "ALTER TABLE assistant_turns FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(
        tx,
        "CREATE POLICY assistant_turn_owner ON assistant_turns FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)
         WITH CHECK (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX assistant_threads_owner_updated
         ON assistant_threads(workspace_id, actor_id, updated_at DESC)"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "CREATE INDEX assistant_threads_expires_at
         ON assistant_threads(expires_at)"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "CREATE INDEX assistant_turns_thread_order
         ON assistant_turns(workspace_id, actor_id, thread_id, created_at ASC)"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "CREATE INDEX assistant_turns_scope_ref
         ON assistant_turns(workspace_id, actor_id, scope_ref)
         WHERE scope_ref IS NOT NULL"
    )
    .statement()
    .await?;
    Ok(())
}
