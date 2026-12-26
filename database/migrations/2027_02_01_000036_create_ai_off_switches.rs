use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // A switch without a row is on, so every workspace starts with all of them on.
    db::query!(
        tx,
        "CREATE TABLE ai_off_switches (
            id UUID PRIMARY KEY,
            workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            switch TEXT NOT NULL CHECK (switch IN ('chat', 'statements', 'bank_categories', 'rule_notes')),
            turned_off_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            UNIQUE (workspace_id, switch)
        )"
    )
    .statement()
    .await?;

    db::query!(tx, "GRANT SELECT, INSERT, DELETE ON ai_off_switches TO app_runtime")
        .statement()
        .await?;
    db::query!(tx, "ALTER TABLE ai_off_switches ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(tx, "ALTER TABLE ai_off_switches FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(
        tx,
        "CREATE POLICY tenant_isolation_ai_off_switches ON ai_off_switches FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id())
         WITH CHECK (workspace_id = current_workspace_id())"
    )
    .statement()
    .await?;

    Ok(())
}
