use laravel::db::{self, Transaction};

/// A line stays in its entry once the entry is posted or void, and no line can be moved into such an entry.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION enforce_posted_journal_balance()
         RETURNS TRIGGER AS $$
         DECLARE
             changed_header_ids UUID[];
             target_header_id UUID;
             line_count INT;
             total_debit NUMERIC(20, 8);
             total_credit NUMERIC(20, 8);
         BEGIN
             IF TG_TABLE_NAME = 'journal_headers' THEN
                 changed_header_ids := ARRAY[NEW.id];
             ELSE
                 changed_header_ids := ARRAY[OLD.journal_header_id, NEW.journal_header_id];
             END IF;

             FOR target_header_id IN
                 SELECT id FROM journal_headers WHERE id = ANY(changed_header_ids) AND status = 'posted'
             LOOP
                 SELECT COUNT(*), COALESCE(SUM(debit), 0), COALESCE(SUM(credit), 0)
                 INTO line_count, total_debit, total_credit
                 FROM journal_lines
                 WHERE journal_header_id = target_header_id;

                 IF line_count < 2 THEN
                     RAISE EXCEPTION 'Posted journal % must contain at least two lines (found %)',
                         target_header_id, line_count
                         USING ERRCODE = 'check_violation';
                 END IF;

                 IF total_debit <= 0 OR total_debit <> total_credit THEN
                     RAISE EXCEPTION 'Posted journal % is unbalanced in functional currency: debit % != credit %',
                         target_header_id, total_debit, total_credit
                         USING ERRCODE = 'check_violation';
                 END IF;
             END LOOP;

             RETURN NULL;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION enforce_journal_line_immutability()
         RETURNS TRIGGER AS $$
         DECLARE
             header_status TEXT;
         BEGIN
             SELECT status INTO header_status
             FROM journal_headers
             WHERE id IN (OLD.journal_header_id, NEW.journal_header_id)
               AND status IN ('posted', 'void')
             ORDER BY status DESC
             LIMIT 1;

             IF header_status = 'void' THEN
                 RAISE EXCEPTION 'Cannot modify lines of a void journal entry'
                     USING ERRCODE = 'check_violation';
             END IF;

             IF header_status = 'posted' THEN
                 IF TG_OP = 'INSERT' OR TG_OP = 'DELETE' THEN
                     RAISE EXCEPTION 'Cannot modify lines of a posted journal entry'
                         USING ERRCODE = 'check_violation';
                 END IF;

                 IF NEW.id IS DISTINCT FROM OLD.id
                    OR NEW.workspace_id IS DISTINCT FROM OLD.workspace_id
                    OR NEW.journal_header_id IS DISTINCT FROM OLD.journal_header_id
                    OR NEW.line_number IS DISTINCT FROM OLD.line_number
                    OR NEW.account_id IS DISTINCT FROM OLD.account_id
                    OR NEW.debit IS DISTINCT FROM OLD.debit
                    OR NEW.credit IS DISTINCT FROM OLD.credit
                    OR NEW.currency_code IS DISTINCT FROM OLD.currency_code
                    OR NEW.exchange_rate IS DISTINCT FROM OLD.exchange_rate
                    OR NEW.foreign_debit IS DISTINCT FROM OLD.foreign_debit
                    OR NEW.foreign_credit IS DISTINCT FROM OLD.foreign_credit
                    OR NEW.party_id IS DISTINCT FROM OLD.party_id
                    OR NEW.tax_code_id IS DISTINCT FROM OLD.tax_code_id
                 THEN
                     RAISE EXCEPTION 'Posted journal line financial fields are immutable; amend by reversal'
                         USING ERRCODE = 'check_violation';
                 END IF;

                 RETURN NEW;
             END IF;

             RETURN COALESCE(NEW, OLD);
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    Ok(())
}
