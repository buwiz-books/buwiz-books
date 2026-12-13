use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE migration_exceptions
         ADD COLUMN object_journal_group_key TEXT"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "ALTER TABLE migration_exceptions
         ADD CONSTRAINT migration_exceptions_object_journal_group_key_bounded
         CHECK (object_journal_group_key IS NULL OR (migration_object_id IS NOT NULL AND octet_length(object_journal_group_key) BETWEEN 1 AND 512))"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION protect_migration_exception_identity()
         RETURNS trigger AS $$
         BEGIN
             IF NEW.batch_id IS DISTINCT FROM OLD.batch_id
                OR NEW.verification_report_id IS DISTINCT FROM OLD.verification_report_id
                OR NEW.control_total_id IS DISTINCT FROM OLD.control_total_id
                OR NEW.object_identity_id IS DISTINCT FROM OLD.object_identity_id
                OR NEW.migration_object_id IS DISTINCT FROM OLD.migration_object_id
                OR NEW.object_journal_group_key IS DISTINCT FROM OLD.object_journal_group_key
                OR NEW.severity IS DISTINCT FROM OLD.severity
                OR NEW.reason_code IS DISTINCT FROM OLD.reason_code
                OR NEW.owner_explanation IS DISTINCT FROM OLD.owner_explanation
                OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
                 RAISE EXCEPTION 'migration exception identity and original evidence cannot change';
             END IF;
             IF NEW.version < OLD.version THEN
                 RAISE EXCEPTION 'migration exception version cannot regress';
             END IF;
             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;
    Ok(())
}
