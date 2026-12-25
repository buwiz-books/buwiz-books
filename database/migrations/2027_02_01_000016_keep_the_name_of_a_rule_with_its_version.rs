use laravel::db::{self, Transaction};

/// The name of an open revision stays with its version until the revision is enabled. Older versions have none.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE business_rule_versions
         ADD COLUMN provenance_summary JSONB CHECK (
             jsonb_typeof(provenance_summary) = 'object' AND octet_length(provenance_summary::text) <= 16384
         )"
    )
    .statement()
    .await?;
    Ok(())
}
