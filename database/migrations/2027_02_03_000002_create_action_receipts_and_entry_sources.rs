use laravel::db::{self, Transaction};

/// Every save of an action leaves one receipt, and a bridge row for each entry that it posted. The app only adds rows
/// to both tables.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE TABLE action_receipts (
             id UUID PRIMARY KEY,
             workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
             action TEXT NOT NULL,
             action_version INTEGER NOT NULL CHECK (action_version > 0),
             effect TEXT NOT NULL CHECK (effect IN ('set', 'book', 'send')),
             repeat_key TEXT NOT NULL CHECK (length(repeat_key) BETWEEN 8 AND 120),
             request_hash TEXT NOT NULL CHECK (request_hash ~ '^[0-9a-f]{{64}}$'),
             blanks JSONB NOT NULL,
             before JSONB,
             records JSONB NOT NULL DEFAULT '[]',
             started_by TEXT NOT NULL DEFAULT 'person' CHECK (started_by IN ('person', 'job')),
             actor_id BIGINT NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
             why TEXT,
             undoes_receipt_id UUID,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             CHECK ((action = 'undo') = (undoes_receipt_id IS NOT NULL)),
             UNIQUE (workspace_id, id),
             UNIQUE (workspace_id, action, repeat_key),
             FOREIGN KEY (workspace_id, undoes_receipt_id)
                 REFERENCES action_receipts (workspace_id, id) ON DELETE RESTRICT
         )"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE UNIQUE INDEX idx_action_receipts_undoes_once
         ON action_receipts (workspace_id, undoes_receipt_id)
         WHERE undoes_receipt_id IS NOT NULL"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX idx_action_receipts_ws_created
         ON action_receipts (workspace_id, created_at DESC)"
    )
    .statement()
    .await?;

    // The receipt says how many entries were posted, so it is written after them, in the same transaction.
    db::query!(
        tx,
        "CREATE TABLE entry_sources (
             id UUID PRIMARY KEY,
             workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
             journal_id UUID NOT NULL,
             receipt_id UUID NOT NULL,
             record_type TEXT NOT NULL,
             record_id UUID NOT NULL,
             version INTEGER NOT NULL CHECK (version > 0),
             part TEXT NOT NULL,
             takes_back BOOLEAN NOT NULL DEFAULT false,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             UNIQUE (workspace_id, id),
             UNIQUE (journal_id),
             FOREIGN KEY (workspace_id, journal_id)
                 REFERENCES journal_headers (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, receipt_id)
                 REFERENCES action_receipts (workspace_id, id) ON DELETE RESTRICT
                 DEFERRABLE INITIALLY DEFERRED
         )"
    )
    .statement()
    .await?;

    // A version of a part has one new entry, next to the entries that take back the ones before it.
    db::query!(
        tx,
        "CREATE UNIQUE INDEX idx_entry_sources_one_new_entry
         ON entry_sources (workspace_id, record_type, record_id, version, part)
         WHERE NOT takes_back"
    )
    .statement()
    .await?;

    db::query!(tx, "ALTER TABLE action_receipts ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(tx, "ALTER TABLE action_receipts FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(
        tx,
        "CREATE POLICY tenant_isolation_action_receipts ON action_receipts
         FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id())
         WITH CHECK (workspace_id = current_workspace_id())"
    )
    .statement()
    .await?;

    db::query!(tx, "ALTER TABLE entry_sources ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(tx, "ALTER TABLE entry_sources FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(
        tx,
        "CREATE POLICY tenant_isolation_entry_sources ON entry_sources
         FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id())
         WITH CHECK (workspace_id = current_workspace_id())"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "REVOKE UPDATE, DELETE ON action_receipts, entry_sources FROM app_runtime"
    )
    .statement()
    .await?;

    Ok(())
}
