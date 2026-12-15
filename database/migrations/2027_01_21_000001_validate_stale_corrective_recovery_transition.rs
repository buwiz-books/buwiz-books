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
             IF OLD.status IN ('failed', 'quarantined', 'cancelled', 'cutover_committed') THEN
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
        "CREATE FUNCTION validate_migration_stale_corrective_recovery_transition()
         RETURNS trigger AS $$
         DECLARE
             recovery_report_id UUID;
             recovery_report_type TEXT;
             recovery_report_result TEXT;
             recovery_report_sequence BIGINT;
             active_corrective_count BIGINT;
             stale_binding_count BIGINT;
             current_or_malformed_binding_count BIGINT;
         BEGIN
             SELECT events.verification_report_id
               INTO recovery_report_id
             FROM migration_batch_events events
             WHERE events.workspace_id = NEW.workspace_id
               AND events.batch_id = NEW.id
               AND events.event_type = 'status_transition'
               AND events.previous_status = 'remediating'
               AND events.next_status = 'remediation_required'
               AND events.batch_version = NEW.version
               AND events.reason = 'stale corrective binding superseded by newer post-commit report'
               AND events.metadata ? 'stale_corrective_binding_recovery'
               AND jsonb_typeof(events.metadata #> '{{stale_corrective_binding_recovery,stale_corrective_batch_ids}}') = 'array'
             ORDER BY events.created_at DESC, events.id DESC
             LIMIT 1;
             IF recovery_report_id IS NULL THEN
                 RAISE EXCEPTION 'remediating-to-remediation-required recovery requires exact stale corrective recovery event evidence';
             END IF;

             SELECT verification_type, overall_result, verification_sequence
               INTO recovery_report_type, recovery_report_result, recovery_report_sequence
             FROM migration_verification_reports
             WHERE workspace_id = NEW.workspace_id AND id = recovery_report_id;
             IF recovery_report_type IS DISTINCT FROM 'post_commit_verification'
                OR recovery_report_result NOT IN ('failed', 'unresolved') THEN
                 RAISE EXCEPTION 'stale corrective recovery must bind a failed or unresolved post-commit report';
             END IF;
             IF EXISTS (
                 SELECT 1
                 FROM migration_verification_reports newer
                 WHERE newer.workspace_id = NEW.workspace_id
                   AND newer.batch_id = NEW.id
                   AND newer.verification_type = 'post_commit_verification'
                   AND newer.verification_sequence > recovery_report_sequence
             ) THEN
                 RAISE EXCEPTION 'stale corrective recovery must bind the latest post-commit report';
             END IF;

             SELECT COUNT(*)::bigint
               INTO active_corrective_count
             FROM migration_batches corrective
             WHERE corrective.workspace_id = NEW.workspace_id
               AND corrective.parent_batch_id = NEW.id
               AND corrective.batch_kind = 'corrective_remediation'
               AND corrective.status NOT IN ('verified', 'failed', 'quarantined', 'cancelled');
             IF active_corrective_count <> 0 THEN
                 RAISE EXCEPTION 'stale corrective recovery requires every active corrective child to be complete';
             END IF;

             SELECT COUNT(*) FILTER (
                        WHERE binding_text ~ '^[0-9a-fA-F]{{8}}-[0-9a-fA-F]{{4}}-[0-9a-fA-F]{{4}}-[0-9a-fA-F]{{4}}-[0-9a-fA-F]{{12}}$'
                          AND binding_text <> recovery_report_id::text
                    )::bigint,
                    COUNT(*) FILTER (
                        WHERE binding_text IS NULL
                           OR binding_text !~ '^[0-9a-fA-F]{{8}}-[0-9a-fA-F]{{4}}-[0-9a-fA-F]{{4}}-[0-9a-fA-F]{{4}}-[0-9a-fA-F]{{12}}$'
                           OR binding_text = recovery_report_id::text
                    )::bigint
               INTO stale_binding_count, current_or_malformed_binding_count
             FROM (
                 SELECT corrective.batch_config_json #>> '{{inventory,remediates_verification_report_id}}' AS binding_text
                 FROM migration_batches corrective
                 WHERE corrective.workspace_id = NEW.workspace_id
                   AND corrective.parent_batch_id = NEW.id
                   AND corrective.batch_kind = 'corrective_remediation'
                   AND corrective.status = 'verified'
             ) bindings;
             IF stale_binding_count = 0 OR current_or_malformed_binding_count <> 0 THEN
                 RAISE EXCEPTION 'stale corrective recovery requires only exactly stale verified corrective bindings';
             END IF;

             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TRIGGER migration_batches_validate_stale_corrective_recovery
         BEFORE UPDATE OF status ON migration_batches
         FOR EACH ROW
         WHEN (OLD.status = 'remediating' AND NEW.status = 'remediation_required')
         EXECUTE FUNCTION validate_migration_stale_corrective_recovery_transition()"
    )
    .statement()
    .await?;

    Ok(())
}
