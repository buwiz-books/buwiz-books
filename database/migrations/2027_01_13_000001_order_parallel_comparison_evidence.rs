use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE migration_parallel_run_comparisons
         ADD COLUMN comparison_sequence BIGINT"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE SEQUENCE migration_parallel_run_comparison_sequences"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE migration_parallel_run_comparisons
         DISABLE TRIGGER migration_parallel_run_comparisons_append_only"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "WITH ordered AS (
             SELECT id, row_number() OVER (ORDER BY created_at, id) AS sequence
             FROM migration_parallel_run_comparisons
         )
         UPDATE migration_parallel_run_comparisons comparisons
         SET comparison_sequence = ordered.sequence
         FROM ordered
         WHERE comparisons.id = ordered.id"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE migration_parallel_run_comparisons
         ENABLE TRIGGER migration_parallel_run_comparisons_append_only"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "SELECT setval(
             'migration_parallel_run_comparison_sequences'::regclass,
             COALESCE((SELECT max(comparison_sequence) FROM migration_parallel_run_comparisons), 1)
         )"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE migration_parallel_run_comparisons
         ALTER COLUMN comparison_sequence SET DEFAULT nextval('migration_parallel_run_comparison_sequences'::regclass),
         ALTER COLUMN comparison_sequence SET NOT NULL,
         ADD CONSTRAINT migration_parallel_run_comparisons_sequence_unique UNIQUE (comparison_sequence)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER SEQUENCE migration_parallel_run_comparison_sequences
         OWNED BY migration_parallel_run_comparisons.comparison_sequence"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "GRANT USAGE, SELECT ON SEQUENCE migration_parallel_run_comparison_sequences TO app_runtime"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION migration_parallel_resolution_postdates_drift(
             p_workspace_id UUID,
             p_exception_id UUID,
             p_validated_evidence JSONB
         ) RETURNS BOOLEAN
         LANGUAGE sql
         STABLE
         AS $$
             WITH evidence AS (
                 SELECT (p_validated_evidence ->> 'parallel_comparison_id')::uuid AS comparison_id,
                        p_validated_evidence ->> 'canonical_comparison_sha256' AS canonical_hash
             ), resolution AS (
                 SELECT comparisons.comparison_sequence
                 FROM evidence
                 JOIN migration_parallel_run_comparisons comparisons
                   ON comparisons.workspace_id = p_workspace_id
                  AND comparisons.id = evidence.comparison_id
                  AND comparisons.canonical_comparison_sha256 = evidence.canonical_hash
             ), original AS (
                 SELECT max(comparisons.comparison_sequence) AS comparison_sequence
                 FROM migration_parallel_comparison_exceptions links
                 JOIN migration_parallel_run_comparisons comparisons
                   ON comparisons.workspace_id = links.workspace_id
                  AND comparisons.id = links.comparison_id
                 WHERE links.workspace_id = p_workspace_id
                   AND links.migration_exception_id = p_exception_id
             )
             SELECT EXISTS (
                 SELECT 1
                 FROM resolution, original
                 WHERE resolution.comparison_sequence > original.comparison_sequence
             )
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION validate_migration_exception_resolution_supersession()
         RETURNS trigger AS $$
         BEGIN
             IF NEW.next_status = 'resolved'
                AND NOT migration_parallel_resolution_postdates_drift(
                    NEW.workspace_id,
                    NEW.migration_exception_id,
                    NEW.evidence_json -> 'validated_resolution_evidence'
                ) THEN
                 RAISE EXCEPTION 'resolved exception comparison evidence must deterministically postdate the original drift comparison evidence';
             END IF;
             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TRIGGER migration_exception_resolutions_validate_supersession
         BEFORE INSERT ON migration_exception_resolutions
         FOR EACH ROW EXECUTE FUNCTION validate_migration_exception_resolution_supersession()"
    )
    .statement()
    .await?;


    db::query!(
        tx,
        "ALTER TABLE migration_parallel_comparison_exceptions
         ADD CONSTRAINT migration_parallel_comparison_exceptions_exception_unique
         UNIQUE (workspace_id, migration_exception_id)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION validate_migration_parallel_comparison_exception_scope()
         RETURNS trigger AS $$
         DECLARE
             comparison_root UUID;
             exception_batch UUID;
             exception_root UUID;
             artifact_batch UUID;
         BEGIN
             SELECT root_batch_id INTO comparison_root
             FROM migration_parallel_run_comparisons
             WHERE workspace_id = NEW.workspace_id AND id = NEW.comparison_id;
             SELECT batch_id INTO exception_batch
             FROM migration_exceptions
             WHERE workspace_id = NEW.workspace_id AND id = NEW.migration_exception_id;
             SELECT root_batch_id INTO exception_root
             FROM migration_batches
             WHERE workspace_id = NEW.workspace_id AND id = exception_batch;
             IF comparison_root IS NULL OR exception_root IS NULL OR comparison_root <> exception_root THEN
                 RAISE EXCEPTION 'parallel comparison exceptions must belong to the comparison root chain';
             END IF;
             SELECT artifacts.batch_id INTO artifact_batch
             FROM migration_parallel_run_comparisons comparisons
             JOIN migration_source_artifacts artifacts
               ON artifacts.workspace_id = comparisons.workspace_id
              AND artifacts.id = comparisons.quickbooks_snapshot_artifact_id
             WHERE comparisons.workspace_id = NEW.workspace_id
               AND comparisons.id = NEW.comparison_id;
             IF artifact_batch IS DISTINCT FROM exception_batch THEN
                 RAISE EXCEPTION 'parallel comparison exceptions must bind the exact delta-evidence batch that created them';
             END IF;
             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    Ok(())
}
