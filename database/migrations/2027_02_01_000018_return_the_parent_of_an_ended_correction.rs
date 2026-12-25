use laravel::db::{self, Transaction};

/// The end of the last corrective batch, before its commit, returns its parent to remediation_required. The events of
/// both batches name each other.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION validate_migration_stale_corrective_recovery_transition()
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
             IF EXISTS (
                 SELECT 1
                 FROM migration_batch_events events
                 JOIN migration_batches ended
                   ON ended.workspace_id = events.workspace_id
                  AND ended.id::text = events.metadata ->> 'ended_corrective_batch_id'
                 JOIN migration_batch_events ended_events
                   ON ended_events.workspace_id = ended.workspace_id
                  AND ended_events.batch_id = ended.id
                  AND ended_events.batch_version = ended.version
                  AND ended_events.correlation_id = events.correlation_id
                 WHERE events.workspace_id = NEW.workspace_id
                   AND events.batch_id = NEW.id
                   AND events.event_type = 'status_transition'
                   AND events.previous_status = 'remediating'
                   AND events.next_status = 'remediation_required'
                   AND events.batch_version = NEW.version
                   AND ended.parent_batch_id = NEW.id
                   AND ended.batch_kind = 'corrective_remediation'
                   AND ended.status = 'cancelled'
                   AND ended.terminal_chain_effect = 'non_authoritative'
                   AND ended_events.event_type = 'status_transition'
                   AND ended_events.previous_status IN ('mapping_review', 'validating', 'ready_for_commit')
                   AND ended_events.next_status = 'cancelled'
                   AND NOT EXISTS (
                       SELECT 1
                       FROM migration_batches later
                       WHERE later.workspace_id = ended.workspace_id
                         AND later.parent_batch_id = ended.parent_batch_id
                         AND later.batch_kind = 'corrective_remediation'
                         AND later.created_at > ended.created_at
                   )
             ) THEN
                 RETURN NEW;
             END IF;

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

    Ok(())
}
