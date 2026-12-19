use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE assistant_write_reviews
         DROP CONSTRAINT IF EXISTS assistant_write_reviews_operation_check"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE assistant_write_reviews
         ADD CONSTRAINT assistant_write_reviews_operation_check
         CHECK (operation IN (
             'journals.create_draft',
             'journals.discard_draft',
             'reconciliation.confirm_match',
             'reconciliation.unmatch'
         ))"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TABLE assistant_reconciliation_receipts (
            receipt_id UUID PRIMARY KEY,
            review_id UUID NOT NULL,
            workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            actor_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            operation TEXT NOT NULL CHECK (operation IN ('reconciliation.confirm_match', 'reconciliation.unmatch')),
            nonce_hash TEXT NOT NULL CHECK (length(nonce_hash) = 64),
            binding_hash TEXT NOT NULL CHECK (length(binding_hash) = 64),
            reconciliation_id UUID NOT NULL,
            statement_line_id UUID NOT NULL,
            journal_line_ids JSONB NOT NULL,
            match_ids JSONB NOT NULL,
            status TEXT NOT NULL CHECK (status IN ('matched', 'unmatched')),
            snapshot_hash TEXT NOT NULL CHECK (length(snapshot_hash) = 64),
            reconciliation_difference_before TEXT NOT NULL,
            reconciliation_difference_after TEXT NOT NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            UNIQUE (workspace_id, actor_id, review_id)
        )"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE assistant_reconciliation_receipts ENABLE ROW LEVEL SECURITY"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "ALTER TABLE assistant_reconciliation_receipts FORCE ROW LEVEL SECURITY"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "CREATE POLICY assistant_reconciliation_receipts_owner
         ON assistant_reconciliation_receipts FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)
         WITH CHECK (workspace_id = current_workspace_id()
            AND actor_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint)"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "CREATE INDEX assistant_reconciliation_receipts_target
         ON assistant_reconciliation_receipts (workspace_id, actor_id, reconciliation_id, statement_line_id)"
    )
    .statement()
    .await?;

    Ok(())
}
