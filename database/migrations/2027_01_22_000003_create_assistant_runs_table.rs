use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE TABLE assistant_runs (
            id UUID NOT NULL PRIMARY KEY,
            workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            actor_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            parent_thread_id UUID REFERENCES assistant_threads(id) ON DELETE SET NULL,
            parent_turn_id UUID,
            child_thread_id UUID REFERENCES assistant_threads(id) ON DELETE SET NULL,
            kind TEXT NOT NULL CHECK (kind IN ('month_end_check')),
            title TEXT NOT NULL CHECK (length(trim(title)) BETWEEN 1 AND 120),
            status TEXT NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'running', 'completed', 'failed', 'cancelled')),
            params JSONB NOT NULL DEFAULT '{{}}'::jsonb,
            steps JSONB NOT NULL DEFAULT '[]'::jsonb,
            error TEXT,
            attempt_count INTEGER NOT NULL DEFAULT 0 CHECK (attempt_count >= 0),
            max_attempts INTEGER NOT NULL DEFAULT 3 CHECK (max_attempts BETWEEN 1 AND 5),
            cancel_requested_at TIMESTAMPTZ,
            started_at TIMESTAMPTZ,
            finished_at TIMESTAMPTZ,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
        )"
    )
    .statement()
    .await?;

    db::query!(tx, "ALTER TABLE assistant_runs ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(tx, "ALTER TABLE assistant_runs FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(
        tx,
        "CREATE POLICY assistant_run_owner ON assistant_runs FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)
         WITH CHECK (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX idx_assistant_runs_owner ON assistant_runs (workspace_id, actor_id, created_at DESC)"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "CREATE INDEX idx_assistant_runs_stale ON assistant_runs (status, updated_at) WHERE status = 'running'"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "GRANT SELECT, INSERT, UPDATE, DELETE ON assistant_runs TO app_runtime"
    )
    .statement()
    .await?;

    Ok(())
}
