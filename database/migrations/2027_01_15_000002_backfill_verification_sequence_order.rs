use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE migration_verification_reports
         ALTER COLUMN verification_sequence DROP IDENTITY"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE SEQUENCE migration_verification_report_sequences"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE migration_verification_reports
         DISABLE TRIGGER migration_verification_reports_append_only"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "WITH ordered AS (
             SELECT id, row_number() OVER (ORDER BY created_at, id) AS sequence
             FROM migration_verification_reports
         )
         UPDATE migration_verification_reports reports
         SET verification_sequence = ordered.sequence
         FROM ordered
         WHERE reports.id = ordered.id"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE migration_verification_reports
         ENABLE TRIGGER migration_verification_reports_append_only"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "SELECT setval(
             'migration_verification_report_sequences'::regclass,
             COALESCE((SELECT max(verification_sequence) FROM migration_verification_reports), 1)
         )"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE migration_verification_reports
         ALTER COLUMN verification_sequence SET DEFAULT nextval('migration_verification_report_sequences'::regclass),
         ALTER COLUMN verification_sequence SET NOT NULL,
         ADD CONSTRAINT migration_verification_reports_verification_sequence_unique UNIQUE (verification_sequence)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER SEQUENCE migration_verification_report_sequences
         OWNED BY migration_verification_reports.verification_sequence"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "GRANT USAGE, SELECT ON SEQUENCE migration_verification_report_sequences TO app_runtime"
    )
    .statement()
    .await?;

    Ok(())
}
