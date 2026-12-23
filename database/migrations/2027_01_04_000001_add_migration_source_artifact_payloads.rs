use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE migration_source_artifacts
         ADD COLUMN data BYTEA"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE migration_source_artifacts
         ADD CONSTRAINT migration_source_artifacts_bounded_payload
         CHECK (data IS NULL OR octet_length(data) <= 26214400)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE migration_source_artifacts
         ADD CONSTRAINT migration_source_artifacts_file_payload_required
         CHECK (
             artifact_kind NOT IN ('zip_archive', 'csv', 'xlsx')
             OR (data IS NOT NULL AND byte_size = octet_length(data))
         )"
    )
    .statement()
    .await?;

    Ok(())
}
