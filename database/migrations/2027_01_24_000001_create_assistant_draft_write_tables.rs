use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE TABLE assistant_write_reviews (
            review_id UUID PRIMARY KEY,
            workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            actor_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            operation TEXT NOT NULL CHECK (operation IN ('journals.create_draft', 'journals.discard_draft')),
            target_journal_id UUID NULL,
            nonce_hash TEXT NOT NULL CHECK (length(nonce_hash) = 64),
            binding_hash TEXT NOT NULL CHECK (length(binding_hash) = 64),
            payload JSONB NOT NULL,
            expires_at TIMESTAMPTZ NOT NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now()
        )"
    )
    .statement()
    .await?;

    db::query!(tx, "ALTER TABLE assistant_write_reviews ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(tx, "ALTER TABLE assistant_write_reviews FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(
        tx,
        "CREATE POLICY assistant_write_reviews_owner ON assistant_write_reviews FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)
         WITH CHECK (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "CREATE INDEX assistant_write_reviews_expiry
         ON assistant_write_reviews (workspace_id, actor_id, expires_at)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TABLE assistant_write_receipts (
            receipt_id UUID PRIMARY KEY,
            review_id UUID NOT NULL,
            workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            actor_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            operation TEXT NOT NULL CHECK (operation IN ('journals.create_draft', 'journals.discard_draft')),
            nonce_hash TEXT NOT NULL CHECK (length(nonce_hash) = 64),
            binding_hash TEXT NOT NULL CHECK (length(binding_hash) = 64),
            journal_id UUID NOT NULL,
            entry_number TEXT NOT NULL,
            status TEXT NOT NULL CHECK (status IN ('created_draft', 'discarded_draft')),
            posted_impact TEXT NOT NULL,
            snapshot_hash TEXT NOT NULL CHECK (length(snapshot_hash) = 64),
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            UNIQUE (workspace_id, actor_id, review_id)
        )"
    )
    .statement()
    .await?;

    db::query!(tx, "ALTER TABLE assistant_write_receipts ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(tx, "ALTER TABLE assistant_write_receipts FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(
        tx,
        "CREATE POLICY assistant_write_receipts_owner ON assistant_write_receipts FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)
         WITH CHECK (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "CREATE INDEX assistant_write_receipts_journal
         ON assistant_write_receipts (workspace_id, actor_id, journal_id)"
    )
    .statement()
    .await?;

    Ok(())
}
