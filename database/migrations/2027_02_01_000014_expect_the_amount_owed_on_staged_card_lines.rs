use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // The line of a card statement holds what is owed, so its amount is the staged amount with the other sign.
    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION assert_staged_statement_line_linkage_truthful(
            p_workspace_id UUID,
            p_extraction_id UUID,
            p_external_line_id TEXT,
            p_transaction_date DATE,
            p_description TEXT,
            p_reference TEXT,
            p_amount NUMERIC,
            p_confidence NUMERIC,
            p_page INTEGER,
            p_bbox JSONB,
            p_statement_line_id UUID,
            p_reconciliation_id UUID
        ) RETURNS void
        VOLATILE
        SET search_path = public
        AS $$
        DECLARE
            actual RECORD;
        BEGIN
            SELECT line.reconciliation_id, line.extraction_id, line.external_id, line.transaction_date,
                   line.description, line.reference, line.amount, line.confidence, line.page, line.bbox,
                   CASE WHEN account.account_kind = 'credit_card' THEN -p_amount ELSE p_amount END AS expected_amount
              INTO actual
              FROM public.statement_lines line
              JOIN public.reconciliations reconciliation
                ON reconciliation.workspace_id = line.workspace_id
               AND reconciliation.id = line.reconciliation_id
              JOIN public.financial_accounts account
                ON account.workspace_id = reconciliation.workspace_id
               AND account.id = reconciliation.financial_account_id
             WHERE line.workspace_id = p_workspace_id
               AND line.id = p_statement_line_id;

            IF NOT FOUND
               OR actual.reconciliation_id IS DISTINCT FROM p_reconciliation_id
               OR actual.extraction_id IS DISTINCT FROM p_extraction_id
               OR actual.external_id IS DISTINCT FROM p_external_line_id
               OR actual.transaction_date IS DISTINCT FROM p_transaction_date
               OR actual.description IS DISTINCT FROM public.books_staged_statement_trim_text(p_description)
               OR actual.reference IS DISTINCT FROM p_reference
               OR actual.amount IS DISTINCT FROM actual.expected_amount
               OR actual.confidence IS DISTINCT FROM p_confidence
               OR actual.page IS DISTINCT FROM p_page
               OR actual.bbox IS DISTINCT FROM p_bbox THEN
                RAISE EXCEPTION 'untruthful_staged_statement_line_linkage';
            END IF;
        END;
        $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    Ok(())
}
