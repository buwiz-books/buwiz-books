use laravel::db::{self, Transaction};

/// An entry has a number exactly when it was posted. A row that an import linked to a draft has no number either, and
/// takes the one of its entry when the draft is posted. The receipts of the assistant are all about drafts.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE journal_headers
         ALTER COLUMN entry_number DROP NOT NULL,
         DISABLE TRIGGER USER"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "UPDATE journal_headers SET entry_number = NULL WHERE status = 'draft'"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE journal_headers
         ADD CONSTRAINT journal_headers_number_when_posted
             CHECK ((entry_number IS NULL) = (status = 'draft')),
         ENABLE TRIGGER USER"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE ingestion_items
         DROP CONSTRAINT ingestion_items_check1,
         DISABLE TRIGGER USER"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "UPDATE ingestion_items SET committed_entry_number = NULL WHERE committed_journal_status = 'draft'"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE ingestion_items
         ADD CONSTRAINT ingestion_items_journal_linkage_complete
             CHECK (
                 commit_state NOT IN ('journal_draft_committed', 'journal_post_committed')
                 OR (
                     committed_journal_id IS NOT NULL
                     AND committed_journal_status IS NOT NULL
                     AND (committed_entry_number IS NULL) = (committed_journal_status = 'draft')
                 )
             ),
         ENABLE TRIGGER USER"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION enforce_ingestion_item_commit_linkage_coherence()
         RETURNS trigger
         SET search_path = public
         AS $$
         DECLARE
             envelope_target TEXT;
         BEGIN
             SELECT target_kind
               INTO envelope_target
               FROM public.ingestion_envelopes
              WHERE workspace_id = NEW.workspace_id
                AND id = NEW.envelope_id;

             IF NEW.committed_journal_id IS NULL AND (
                 NEW.committed_journal_status IS NOT NULL OR NEW.committed_entry_number IS NOT NULL
             ) THEN
                 RAISE EXCEPTION 'incoherent_ingestion_commit_linkage';
             END IF;

             IF NEW.committed_journal_id IS NOT NULL THEN
                 PERFORM public.assert_committed_journal_linkage_truthful(
                     NEW.workspace_id,
                     NEW.committed_journal_id,
                     NEW.committed_journal_status,
                     NEW.committed_entry_number
                 );
             END IF;

             IF (NEW.committed_statement_line_id IS NULL) <> (NEW.committed_reconciliation_id IS NULL) THEN
                 RAISE EXCEPTION 'incoherent_ingestion_commit_linkage';
             END IF;

             IF NEW.committed_statement_line_id IS NOT NULL THEN
                 PERFORM public.assert_committed_statement_linkage_truthful(
                     NEW.workspace_id,
                     NEW.committed_statement_line_id,
                     NEW.committed_reconciliation_id
                 );
             END IF;

             IF NEW.commit_state IN ('journal_draft_committed', 'journal_post_committed') THEN
                 IF envelope_target IS DISTINCT FROM 'ledger_transaction_candidate'
                    OR NEW.committed_journal_id IS NULL
                    OR NEW.committed_journal_status IS NULL
                    OR NEW.committed_statement_line_id IS NOT NULL
                    OR NEW.committed_reconciliation_id IS NOT NULL
                    OR NEW.commit_failure_reason IS NOT NULL
                    OR NEW.commit_applied_at IS NULL
                    OR NEW.commit_source IS NULL THEN
                     RAISE EXCEPTION 'incoherent_ingestion_commit_linkage';
                 END IF;
                 IF NEW.commit_state = 'journal_draft_committed' AND NEW.committed_journal_status <> 'draft' THEN
                     RAISE EXCEPTION 'incoherent_ingestion_commit_linkage';
                 END IF;
                 IF NEW.commit_state = 'journal_post_committed'
                    AND NEW.committed_journal_status NOT IN ('posted', 'void') THEN
                     RAISE EXCEPTION 'incoherent_ingestion_commit_linkage';
                 END IF;
             ELSIF NEW.commit_state = 'statement_line_committed' THEN
                 IF envelope_target IS DISTINCT FROM 'reconciliation_statement_candidate'
                    OR NEW.committed_journal_id IS NOT NULL
                    OR NEW.committed_journal_status IS NOT NULL
                    OR NEW.committed_entry_number IS NOT NULL
                    OR NEW.committed_statement_line_id IS NULL
                    OR NEW.committed_reconciliation_id IS NULL
                    OR NEW.commit_failure_reason IS NOT NULL
                    OR NEW.commit_applied_at IS NULL
                    OR NEW.commit_source IS NULL THEN
                     RAISE EXCEPTION 'incoherent_ingestion_commit_linkage';
                 END IF;
             ELSIF NEW.commit_state = 'commit_failed' THEN
                 IF NEW.committed_journal_id IS NOT NULL
                    OR NEW.committed_journal_status IS NOT NULL
                    OR NEW.committed_entry_number IS NOT NULL
                    OR NEW.committed_statement_line_id IS NOT NULL
                    OR NEW.committed_reconciliation_id IS NOT NULL
                    OR NEW.commit_failure_reason IS NULL
                    OR NEW.commit_applied_at IS NOT NULL THEN
                     RAISE EXCEPTION 'incoherent_ingestion_commit_linkage';
                 END IF;
             ELSE
                 IF NEW.committed_journal_id IS NOT NULL
                    OR NEW.committed_journal_status IS NOT NULL
                    OR NEW.committed_entry_number IS NOT NULL
                    OR NEW.committed_statement_line_id IS NOT NULL
                    OR NEW.committed_reconciliation_id IS NOT NULL
                    OR NEW.commit_applied_at IS NOT NULL THEN
                     RAISE EXCEPTION 'incoherent_ingestion_commit_linkage';
                 END IF;
             END IF;

             IF TG_OP = 'UPDATE' THEN
                 IF OLD.commit_state = 'journal_post_committed'
                    AND NEW.commit_state = 'journal_post_committed' THEN
                     IF NEW.committed_journal_id IS DISTINCT FROM OLD.committed_journal_id
                        OR NEW.committed_entry_number IS DISTINCT FROM OLD.committed_entry_number
                        OR NEW.commit_idempotency_key IS DISTINCT FROM OLD.commit_idempotency_key
                        OR NEW.commit_applied_at IS DISTINCT FROM OLD.commit_applied_at
                        OR NEW.commit_source IS DISTINCT FROM OLD.commit_source THEN
                         RAISE EXCEPTION 'terminal ingestion journal linkage is immutable';
                     END IF;
                     IF NEW.committed_journal_status IS DISTINCT FROM OLD.committed_journal_status
                        AND NOT (
                            OLD.committed_journal_status = 'posted'
                            AND NEW.committed_journal_status = 'void'
                        ) THEN
                         RAISE EXCEPTION 'terminal ingestion journal status can only follow posting to void';
                     END IF;
                 END IF;

                 IF OLD.commit_state = 'journal_draft_committed' THEN
                     IF NEW.commit_state = 'journal_draft_committed' AND (
                         NEW.committed_journal_id IS DISTINCT FROM OLD.committed_journal_id
                         OR NEW.committed_journal_status IS DISTINCT FROM OLD.committed_journal_status
                         OR NEW.committed_entry_number IS DISTINCT FROM OLD.committed_entry_number
                         OR NEW.commit_idempotency_key IS DISTINCT FROM OLD.commit_idempotency_key
                         OR NEW.commit_applied_at IS DISTINCT FROM OLD.commit_applied_at
                         OR NEW.commit_source IS DISTINCT FROM OLD.commit_source
                     ) THEN
                         RAISE EXCEPTION 'committed draft ingestion journal linkage is immutable';
                     END IF;
                     IF NEW.commit_state = 'journal_post_committed' AND (
                         NEW.committed_journal_id IS DISTINCT FROM OLD.committed_journal_id
                         OR OLD.committed_entry_number IS NOT NULL
                         OR NEW.commit_idempotency_key IS DISTINCT FROM OLD.commit_idempotency_key
                         OR NEW.commit_source IS DISTINCT FROM OLD.commit_source
                     ) THEN
                         RAISE EXCEPTION 'draft posting cannot re-target ingestion journal linkage';
                     END IF;
                 END IF;

                 IF OLD.commit_state = 'statement_line_committed'
                    AND NEW.commit_state = 'statement_line_committed' AND (
                     NEW.committed_statement_line_id IS DISTINCT FROM OLD.committed_statement_line_id
                     OR NEW.committed_reconciliation_id IS DISTINCT FROM OLD.committed_reconciliation_id
                     OR NEW.commit_idempotency_key IS DISTINCT FROM OLD.commit_idempotency_key
                     OR NEW.commit_applied_at IS DISTINCT FROM OLD.commit_applied_at
                     OR NEW.commit_source IS DISTINCT FROM OLD.commit_source
                 ) THEN
                     RAISE EXCEPTION 'terminal ingestion statement-line linkage is immutable';
                 END IF;
             END IF;

             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE assistant_write_receipts DROP COLUMN entry_number"
    )
    .statement()
    .await?;

    Ok(())
}
