use laravel::db::{self, Transaction};

/// The phones that may get a knock, and what the app sends to people.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // A phone belongs to a person and not to a business.
    db::query!(
        tx,
        "CREATE TABLE phones (
             id UUID PRIMARY KEY,
             user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
             address TEXT NOT NULL UNIQUE CHECK (length(address) <= 2048),
             keys TEXT NOT NULL,
             server_key TEXT NOT NULL,
             phone_name TEXT NOT NULL CHECK (length(phone_name) BETWEEN 1 AND 100),
             last_ok_at TIMESTAMPTZ,
             gone_at TIMESTAMPTZ,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
         )"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX idx_phones_user ON phones (user_id) WHERE gone_at IS NULL"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TABLE messages_out (
             id UUID PRIMARY KEY,
             workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
             question_id UUID,
             receipt_id UUID,
             to_user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
             way TEXT NOT NULL CHECK (way IN ('push', 'mail')),
             subject_key TEXT NOT NULL,
             state TEXT NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting', 'sent', 'not_needed', 'failed')),
             tries SMALLINT NOT NULL DEFAULT 0,
             next_try_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             no_use_after TIMESTAMPTZ NOT NULL,
             last_error TEXT,
             sent_at TIMESTAMPTZ,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             UNIQUE (workspace_id, id),
             UNIQUE (workspace_id, subject_key, to_user_id, way),
             FOREIGN KEY (workspace_id, question_id) REFERENCES questions (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, receipt_id) REFERENCES action_receipts (workspace_id, id) ON DELETE RESTRICT
         )"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX idx_messages_out_waiting ON messages_out (next_try_at) WHERE state = 'waiting'"
    )
    .statement()
    .await?;

    db::query!(tx, "ALTER TABLE phones ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(tx, "ALTER TABLE phones FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(
        tx,
        "CREATE POLICY person_isolation_phones ON phones
         FOR ALL TO app_runtime
         USING (user_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)
         WITH CHECK (user_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)"
    )
    .statement()
    .await?;

    db::query!(tx, "ALTER TABLE messages_out ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(tx, "ALTER TABLE messages_out FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(
        tx,
        "CREATE POLICY tenant_isolation_messages_out ON messages_out
         FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id())
         WITH CHECK (workspace_id = current_workspace_id())"
    )
    .statement()
    .await?;

    db::query!(tx, "REVOKE DELETE ON messages_out FROM app_runtime")
        .statement()
        .await?;

    Ok(())
}
