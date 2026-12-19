use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION enforce_migration_batch_status_transition()
         RETURNS trigger AS $$
         DECLARE
             valid_transition BOOLEAN := FALSE;
         BEGIN
             IF NEW.status = OLD.status THEN
                 RETURN NEW;
             END IF;
             IF OLD.status IN ('quarantined', 'cancelled', 'cutover_committed') THEN
                 RAISE EXCEPTION 'terminal migration batch statuses cannot transition';
             END IF;
             IF OLD.status = 'failed' THEN
                 IF NEW.status = 'mapping_review' AND NEW.batch_kind NOT IN ('final_archive', 'cutover') THEN
                     RETURN NEW;
                 END IF;
                 RAISE EXCEPTION 'terminal migration batch statuses cannot transition';
             END IF;

             IF NEW.status IN ('failed', 'quarantined', 'cancelled') THEN
                 valid_transition := TRUE;
             ELSIF NEW.status = 'normalizing' THEN
                 valid_transition := OLD.status = 'received';
             ELSIF NEW.status = 'mapping_review' THEN
                 valid_transition := OLD.status = 'normalizing' AND NEW.batch_kind NOT IN ('final_archive', 'cutover');
             ELSIF NEW.status = 'validating' THEN
                 valid_transition := OLD.status = 'mapping_review' AND NEW.batch_kind NOT IN ('final_archive', 'cutover');
             ELSIF NEW.status = 'ready_for_commit' THEN
                 valid_transition := OLD.status = 'validating' AND NEW.batch_kind NOT IN ('final_archive', 'cutover');
             ELSIF NEW.status = 'committing' THEN
                 valid_transition := OLD.status = 'ready_for_commit' AND NEW.batch_kind NOT IN ('final_archive', 'cutover');
             ELSIF NEW.status = 'committed' THEN
                 valid_transition := OLD.status = 'committing' AND NEW.batch_kind NOT IN ('final_archive', 'cutover');
             ELSIF NEW.status = 'verifying' THEN
                 valid_transition := OLD.status IN ('committed', 'remediating')
                     OR (NEW.batch_kind = 'final_archive' AND OLD.status = 'normalizing')
                     OR (NEW.batch_kind = 'cutover' AND OLD.status = 'validating');
             ELSIF NEW.status = 'verified' THEN
                 valid_transition := OLD.status = 'verifying';
             ELSIF NEW.status = 'remediation_required' THEN
                 valid_transition := (OLD.status = 'verifying' OR OLD.status = 'remediating')
                     AND NEW.batch_kind NOT IN ('final_archive', 'cutover');
             ELSIF NEW.status = 'remediating' THEN
                 valid_transition := OLD.status = 'remediation_required' AND NEW.batch_kind NOT IN ('final_archive', 'cutover');
             ELSIF NEW.status = 'parallel_running' THEN
                 valid_transition := OLD.status = 'verified' AND NEW.batch_kind = 'initial_migration';
             ELSIF NEW.status = 'cutover_ready' THEN
                 valid_transition := OLD.status = 'verified' AND NEW.batch_kind = 'cutover';
             ELSIF NEW.status = 'cutover_committed' THEN
                 valid_transition := OLD.status = 'cutover_ready' AND NEW.batch_kind = 'cutover';
             END IF;

             IF NOT valid_transition THEN
                 RAISE EXCEPTION 'invalid migration batch status transition from % to % for %', OLD.status, NEW.status, NEW.batch_kind;
             END IF;
             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION validate_migration_no_effect_failed_recovery_transition()
         RETURNS trigger AS $$
         DECLARE
             has_recovery_event BOOLEAN := FALSE;
             committed_effect_count BIGINT := 0;
         BEGIN
             SELECT EXISTS (
                 SELECT 1
                 FROM migration_batch_events events
                 WHERE events.workspace_id = NEW.workspace_id
                   AND events.batch_id = NEW.id
                   AND events.event_type = 'status_transition'
                   AND events.previous_status = 'failed'
                   AND events.next_status = 'mapping_review'
                   AND events.batch_version = NEW.version
                   AND events.reason = 'recovered no-effect failed pre-commit batch to mapping_review'
             ) INTO has_recovery_event;
             IF NOT has_recovery_event THEN
                 RAISE EXCEPTION 'terminal migration batch statuses cannot transition';
             END IF;

             SELECT
                 (SELECT COUNT(*)
                  FROM migration_target_links links
                  JOIN migration_objects objects
                    ON objects.workspace_id = links.workspace_id
                   AND objects.id = links.migration_object_id
                  WHERE links.workspace_id = NEW.workspace_id
                    AND objects.batch_id = NEW.id) +
                 (SELECT COUNT(*)
                  FROM migration_operations operations
                  WHERE operations.workspace_id = NEW.workspace_id
                    AND operations.batch_id = NEW.id
                    AND operations.operation_type IN (
                        'apply_reference_data', 'commit_journal_history', 'stage_bank_transactions',
                        'reverse_committed_journal', 'remediate_committed_staging', 'apply_corrective_mapping'
                    )
                    AND operations.status IN ('running', 'succeeded'))
             INTO committed_effect_count;
             IF committed_effect_count <> 0 THEN
                 RAISE EXCEPTION 'terminal migration batch statuses cannot transition';
             END IF;

             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TRIGGER migration_batches_validate_no_effect_failed_recovery
         BEFORE UPDATE OF status ON migration_batches
         FOR EACH ROW
         WHEN (OLD.status = 'failed' AND NEW.status = 'mapping_review')
         EXECUTE FUNCTION validate_migration_no_effect_failed_recovery_transition()"
    )
    .statement()
    .await?;

    Ok(())
}
