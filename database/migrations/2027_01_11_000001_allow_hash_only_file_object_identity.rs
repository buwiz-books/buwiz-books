use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE migration_object_identities
         DROP CONSTRAINT IF EXISTS migration_object_identities_identity_basis_check"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE migration_object_identities
         ADD CONSTRAINT migration_object_identities_identity_basis_check
         CHECK (identity_basis IN ('stable_source_id', 'heuristic_file_key', 'hash_only_file_row', 'provider_identity'))"
    )
    .statement()
    .await?;

    Ok(())
}
