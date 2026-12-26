use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "DO $$
         DECLARE
             mismatched BIGINT;
         BEGIN
             SELECT COUNT(*) INTO mismatched
             FROM journal_lines l
             WHERE EXISTS (SELECT 1 FROM journal_headers r WHERE r.id = l.journal_header_id AND r.workspace_id <> l.workspace_id)
                OR EXISTS (SELECT 1 FROM accounts r WHERE r.id = l.account_id AND r.workspace_id <> l.workspace_id)
                OR EXISTS (SELECT 1 FROM parties r WHERE r.id = l.party_id AND r.workspace_id <> l.workspace_id)
                OR EXISTS (SELECT 1 FROM tax_codes r WHERE r.id = l.tax_code_id AND r.workspace_id <> l.workspace_id)
                OR EXISTS (SELECT 1 FROM dimensions r WHERE r.id = l.dimension_id AND r.workspace_id <> l.workspace_id)
                OR EXISTS (SELECT 1 FROM dimensions r WHERE r.id = l.location_dimension_id AND r.workspace_id <> l.workspace_id);
             IF mismatched > 0 THEN
                 RAISE EXCEPTION '% journal lines name an entry, account, party, tax code or dimension of another business. Correct them, then migrate again. Nothing was changed.',
                     mismatched;
             END IF;
         END
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE journal_lines
         DROP CONSTRAINT journal_lines_journal_header_id_fkey,
         DROP CONSTRAINT journal_lines_account_id_fkey,
         DROP CONSTRAINT journal_lines_party_id_fkey,
         DROP CONSTRAINT journal_lines_tax_code_id_fkey,
         DROP CONSTRAINT journal_lines_dimension_id_fkey,
         DROP CONSTRAINT journal_lines_location_dimension_id_fkey,
         ADD CONSTRAINT journal_lines_journal_header_id_fkey
             FOREIGN KEY (workspace_id, journal_header_id) REFERENCES journal_headers (workspace_id, id) ON DELETE CASCADE,
         ADD CONSTRAINT journal_lines_account_id_fkey
             FOREIGN KEY (workspace_id, account_id) REFERENCES accounts (workspace_id, id) ON DELETE RESTRICT,
         ADD CONSTRAINT journal_lines_party_id_fkey
             FOREIGN KEY (workspace_id, party_id) REFERENCES parties (workspace_id, id) ON DELETE SET NULL (party_id),
         ADD CONSTRAINT journal_lines_tax_code_id_fkey
             FOREIGN KEY (workspace_id, tax_code_id) REFERENCES tax_codes (workspace_id, id) ON DELETE SET NULL (tax_code_id),
         ADD CONSTRAINT journal_lines_dimension_id_fkey
             FOREIGN KEY (workspace_id, dimension_id) REFERENCES dimensions (workspace_id, id) ON DELETE SET NULL (dimension_id),
         ADD CONSTRAINT journal_lines_location_dimension_id_fkey
             FOREIGN KEY (workspace_id, location_dimension_id) REFERENCES dimensions (workspace_id, id) ON DELETE SET NULL (location_dimension_id)"
    )
    .statement()
    .await?;

    Ok(())
}
