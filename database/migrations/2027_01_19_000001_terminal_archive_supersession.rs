use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE workspace_migration_state_events
         DROP CONSTRAINT workspace_migration_state_events_event_type_check"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "ALTER TABLE workspace_migration_state_events
         ADD CONSTRAINT workspace_migration_state_events_event_type_check CHECK (event_type IN (
             'authority_transition', 'write_policy_change', 'candidate_selected', 'candidate_cancelled',
             'read_only_enforcement_changed', 'incident_exception', 'cutover_acknowledgment', 'archive_completed',
             'verification_completed', 'terminal_archive_superseded'
         ))"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION enforce_workspace_migration_transition_events_at_commit()
         RETURNS trigger AS $$
         BEGIN
             IF OLD.final_archive_batch_id IS NOT NULL
                AND NEW.final_archive_batch_id IS DISTINCT FROM OLD.final_archive_batch_id
                AND NOT EXISTS (
                    SELECT 1
                    FROM workspace_migration_state_events events
                    WHERE events.workspace_id = NEW.workspace_id
                      AND events.workspace_migration_state_id = NEW.id
                      AND events.event_type = 'terminal_archive_superseded'
                      AND events.previous_final_archive_batch_id IS NOT DISTINCT FROM OLD.final_archive_batch_id
                      AND events.next_final_archive_batch_id = NEW.final_archive_batch_id
                      AND EXISTS (
                          SELECT 1
                          FROM migration_final_archive_supersessions supersessions
                          WHERE supersessions.workspace_id = NEW.workspace_id
                            AND supersessions.workspace_state_event_id = events.id
                            AND supersessions.superseded_final_archive_batch_id = OLD.final_archive_batch_id
                            AND supersessions.replacement_final_archive_batch_id = NEW.final_archive_batch_id
                      )
                ) THEN
                 RAISE EXCEPTION 'final archive batch reference can move only through exact terminal-archive supersession evidence';
             END IF;
             IF OLD.cutover_batch_id IS NOT NULL
                AND NEW.cutover_batch_id IS DISTINCT FROM OLD.cutover_batch_id THEN
                 RAISE EXCEPTION 'cutover batch reference is forward-only and immutable once recorded';
             END IF;
             IF OLD.last_verification_report_id IS NOT NULL
                AND NEW.last_verification_report_id IS NULL THEN
                 RAISE EXCEPTION 'last verification report reference cannot be cleared once recorded';
             END IF;
             IF OLD.last_verification_report_id IS NOT NULL
                AND NEW.last_verification_report_id IS NOT NULL
                AND NEW.last_verification_report_id IS DISTINCT FROM OLD.last_verification_report_id
                AND EXISTS (
                    SELECT 1
                    FROM migration_verification_reports old_report
                    JOIN migration_verification_reports new_report
                      ON new_report.workspace_id = old_report.workspace_id
                     AND new_report.id = NEW.last_verification_report_id
                    WHERE old_report.workspace_id = NEW.workspace_id
                      AND old_report.id = OLD.last_verification_report_id
                      AND new_report.created_at < old_report.created_at
                ) THEN
                 RAISE EXCEPTION 'last verification report reference is forward-only and cannot move to an older report';
             END IF;
             IF (
                 NEW.current_authoritative_system IS DISTINCT FROM OLD.current_authoritative_system
                 OR NEW.migration_interaction_mode IS DISTINCT FROM OLD.migration_interaction_mode
                 OR NEW.parallel_run_write_policy IS DISTINCT FROM OLD.parallel_run_write_policy
                 OR NEW.comparison_epoch IS DISTINCT FROM OLD.comparison_epoch
                 OR NEW.active_cutover_candidate_batch_id IS DISTINCT FROM OLD.active_cutover_candidate_batch_id
                 OR NEW.final_archive_batch_id IS DISTINCT FROM OLD.final_archive_batch_id
                 OR NEW.cutover_batch_id IS DISTINCT FROM OLD.cutover_batch_id
                 OR NEW.last_verification_report_id IS DISTINCT FROM OLD.last_verification_report_id
             ) AND NOT EXISTS (
                 SELECT 1
                 FROM workspace_migration_state_events events
                 WHERE events.workspace_id = NEW.workspace_id
                   AND events.workspace_migration_state_id = NEW.id
                   AND events.event_type IN (
                       'authority_transition', 'write_policy_change', 'candidate_selected',
                       'candidate_cancelled', 'read_only_enforcement_changed', 'cutover_acknowledgment', 'archive_completed',
                       'verification_completed', 'terminal_archive_superseded'
                   )
                   AND events.previous_authoritative_system IS NOT DISTINCT FROM OLD.current_authoritative_system
                   AND events.next_authoritative_system IS NOT DISTINCT FROM NEW.current_authoritative_system
                   AND events.previous_interaction_mode IS NOT DISTINCT FROM OLD.migration_interaction_mode
                   AND events.next_interaction_mode IS NOT DISTINCT FROM NEW.migration_interaction_mode
                   AND events.previous_write_policy IS NOT DISTINCT FROM OLD.parallel_run_write_policy
                   AND events.next_write_policy IS NOT DISTINCT FROM NEW.parallel_run_write_policy
                   AND events.comparison_epoch = NEW.comparison_epoch
                   AND events.previous_cutover_candidate_batch_id IS NOT DISTINCT FROM OLD.active_cutover_candidate_batch_id
                   AND events.next_cutover_candidate_batch_id IS NOT DISTINCT FROM NEW.active_cutover_candidate_batch_id
                   AND events.previous_final_archive_batch_id IS NOT DISTINCT FROM OLD.final_archive_batch_id
                   AND events.next_final_archive_batch_id IS NOT DISTINCT FROM NEW.final_archive_batch_id
                   AND events.previous_cutover_batch_id IS NOT DISTINCT FROM OLD.cutover_batch_id
                   AND events.next_cutover_batch_id IS NOT DISTINCT FROM NEW.cutover_batch_id
                   AND events.previous_verification_report_id IS NOT DISTINCT FROM OLD.last_verification_report_id
                   AND events.next_verification_report_id IS NOT DISTINCT FROM NEW.last_verification_report_id
             ) THEN
                 RAISE EXCEPTION 'workspace authority and cutover reference transitions require exact append-only event evidence by commit';
             END IF;
             RETURN NULL;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TABLE migration_final_archive_supersessions (
            id UUID PRIMARY KEY,
            workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            root_batch_id UUID NOT NULL,
            superseded_final_archive_batch_id UUID NOT NULL,
            replacement_final_archive_batch_id UUID NOT NULL,
            superseded_artifact_id UUID NOT NULL,
            replacement_artifact_id UUID NOT NULL,
            superseded_payload_sha256 TEXT NOT NULL CHECK (superseded_payload_sha256 ~ '^[0-9a-f]{{64}}$'),
            replacement_payload_sha256 TEXT NOT NULL CHECK (replacement_payload_sha256 ~ '^[0-9a-f]{{64}}$'),
            superseded_canonical_snapshot_sha256 TEXT NOT NULL CHECK (superseded_canonical_snapshot_sha256 ~ '^[0-9a-f]{{64}}$'),
            replacement_canonical_snapshot_sha256 TEXT NOT NULL CHECK (replacement_canonical_snapshot_sha256 ~ '^[0-9a-f]{{64}}$'),
            failure_verification_report_id UUID NOT NULL,
            failure_verification_report_sha256 TEXT NOT NULL CHECK (failure_verification_report_sha256 ~ '^[0-9a-f]{{64}}$'),
            workspace_state_event_id UUID NOT NULL,
            idempotency_key TEXT NOT NULL CHECK (octet_length(idempotency_key) BETWEEN 1 AND 256),
            request_sha256 TEXT NOT NULL CHECK (request_sha256 ~ '^[0-9a-f]{{64}}$'),
            actor_type TEXT NOT NULL CHECK (actor_type IN ('user', 'system', 'agent', 'job')),
            actor_user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
            actor_capability TEXT NOT NULL CHECK (actor_capability IN ('owner', 'accountant')),
            correlation_id UUID NOT NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            UNIQUE (workspace_id, id),
            UNIQUE (workspace_id, idempotency_key),
            UNIQUE (workspace_id, superseded_final_archive_batch_id),
            UNIQUE (workspace_id, replacement_final_archive_batch_id),
            UNIQUE (workspace_id, workspace_state_event_id),
            CHECK (superseded_final_archive_batch_id <> replacement_final_archive_batch_id),
            FOREIGN KEY (workspace_id, root_batch_id)
                REFERENCES migration_batches (workspace_id, id) ON DELETE RESTRICT,
            FOREIGN KEY (workspace_id, superseded_final_archive_batch_id)
                REFERENCES migration_batches (workspace_id, id) ON DELETE RESTRICT,
            FOREIGN KEY (workspace_id, replacement_final_archive_batch_id)
                REFERENCES migration_batches (workspace_id, id) ON DELETE RESTRICT,
            FOREIGN KEY (workspace_id, superseded_artifact_id)
                REFERENCES migration_source_artifacts (workspace_id, id) ON DELETE RESTRICT,
            FOREIGN KEY (workspace_id, replacement_artifact_id)
                REFERENCES migration_source_artifacts (workspace_id, id) ON DELETE RESTRICT,
            FOREIGN KEY (workspace_id, failure_verification_report_id)
                REFERENCES migration_verification_reports (workspace_id, id) ON DELETE RESTRICT,
            FOREIGN KEY (workspace_id, workspace_state_event_id)
                REFERENCES workspace_migration_state_events (workspace_id, id) ON DELETE RESTRICT
        )"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION validate_migration_final_archive_supersession()
         RETURNS trigger AS $$
         DECLARE
             superseded_kind TEXT;
             superseded_root UUID;
             superseded_snapshot TEXT;
             superseded_status TEXT;
             replacement_kind TEXT;
             replacement_root UUID;
             replacement_snapshot TEXT;
             replacement_status TEXT;
             superseded_artifact_batch UUID;
             superseded_artifact_hash TEXT;
             superseded_artifact_terminal BOOLEAN;
             replacement_artifact_batch UUID;
             replacement_artifact_hash TEXT;
             replacement_artifact_terminal BOOLEAN;
             report_batch UUID;
             report_type TEXT;
             report_result TEXT;
             report_hash TEXT;
             state_event_type TEXT;
             state_previous_archive UUID;
             state_next_archive UUID;
             state_actor_type TEXT;
             state_actor_user_id BIGINT;
             state_actor_capability TEXT;
             state_correlation_id UUID;
         BEGIN
             SELECT batch_kind, root_batch_id, source_snapshot_sha256, status
               INTO superseded_kind, superseded_root, superseded_snapshot, superseded_status
             FROM migration_batches
             WHERE workspace_id = NEW.workspace_id AND id = NEW.superseded_final_archive_batch_id;
             IF NOT FOUND OR superseded_kind <> 'final_archive' OR superseded_root <> NEW.root_batch_id
                OR superseded_status <> 'verifying' THEN
                 RAISE EXCEPTION 'superseded terminal archive evidence must be a verifying final-archive batch in the exact root chain';
             END IF;
             SELECT batch_kind, root_batch_id, source_snapshot_sha256, status
               INTO replacement_kind, replacement_root, replacement_snapshot, replacement_status
             FROM migration_batches
             WHERE workspace_id = NEW.workspace_id AND id = NEW.replacement_final_archive_batch_id;
             IF NOT FOUND OR replacement_kind <> 'final_archive' OR replacement_root <> NEW.root_batch_id
                OR replacement_status <> 'verifying' THEN
                 RAISE EXCEPTION 'replacement terminal archive evidence must be a verifying final-archive batch in the exact root chain';
             END IF;
             IF superseded_snapshot IS NULL OR superseded_snapshot <> NEW.superseded_canonical_snapshot_sha256
                OR replacement_snapshot IS NULL OR replacement_snapshot <> NEW.replacement_canonical_snapshot_sha256 THEN
                 RAISE EXCEPTION 'terminal archive supersession canonical snapshot hashes must match immutable batch evidence';
             END IF;

             SELECT batch_id, payload_sha256, COALESCE((metadata ->> 'terminal_archive') = 'true', FALSE)
               INTO superseded_artifact_batch, superseded_artifact_hash, superseded_artifact_terminal
             FROM migration_source_artifacts
             WHERE workspace_id = NEW.workspace_id AND id = NEW.superseded_artifact_id;
             IF NOT FOUND OR superseded_artifact_batch <> NEW.superseded_final_archive_batch_id
                OR NOT superseded_artifact_terminal OR superseded_artifact_hash <> NEW.superseded_payload_sha256 THEN
                 RAISE EXCEPTION 'superseded terminal archive artifact/hash evidence must match immutable artifact evidence';
             END IF;
             SELECT batch_id, payload_sha256, COALESCE((metadata ->> 'terminal_archive') = 'true', FALSE)
               INTO replacement_artifact_batch, replacement_artifact_hash, replacement_artifact_terminal
             FROM migration_source_artifacts
             WHERE workspace_id = NEW.workspace_id AND id = NEW.replacement_artifact_id;
             IF NOT FOUND OR replacement_artifact_batch <> NEW.replacement_final_archive_batch_id
                OR NOT replacement_artifact_terminal OR replacement_artifact_hash <> NEW.replacement_payload_sha256 THEN
                 RAISE EXCEPTION 'replacement terminal archive artifact/hash evidence must match immutable artifact evidence';
             END IF;

             SELECT batch_id, verification_type, overall_result, report_sha256
               INTO report_batch, report_type, report_result, report_hash
             FROM migration_verification_reports
             WHERE workspace_id = NEW.workspace_id AND id = NEW.failure_verification_report_id;
             IF NOT FOUND OR report_batch <> NEW.superseded_final_archive_batch_id
                OR report_type <> 'final_cutover_verification'
                OR report_result NOT IN ('failed', 'unresolved')
                OR report_hash <> NEW.failure_verification_report_sha256 THEN
                 RAISE EXCEPTION 'terminal archive supersession must bind exact failed or unresolved prior verification evidence';
             END IF;
             IF NOT EXISTS (
                 SELECT 1
                 FROM migration_exceptions exceptions
                 WHERE exceptions.workspace_id = NEW.workspace_id
                   AND exceptions.batch_id = NEW.superseded_final_archive_batch_id
                   AND exceptions.verification_report_id = NEW.failure_verification_report_id
                   AND exceptions.severity = 'critical'
                   AND exceptions.status IN ('open', 'acknowledged')
             ) THEN
                 RAISE EXCEPTION 'terminal archive supersession requires active critical prior failure evidence';
             END IF;

             SELECT event_type, previous_final_archive_batch_id, next_final_archive_batch_id,
                    actor_type, actor_user_id, metadata ->> 'actor_capability', correlation_id
               INTO state_event_type, state_previous_archive, state_next_archive,
                    state_actor_type, state_actor_user_id, state_actor_capability, state_correlation_id
             FROM workspace_migration_state_events
             WHERE workspace_id = NEW.workspace_id
               AND id = NEW.workspace_state_event_id
               AND metadata ->> 'supersession_id' = NEW.id::text
               AND metadata ->> 'actor_capability' = NEW.actor_capability
               AND metadata ->> 'superseded_final_archive_batch_id' = NEW.superseded_final_archive_batch_id::text
               AND metadata ->> 'superseded_artifact_id' = NEW.superseded_artifact_id::text
               AND metadata ->> 'superseded_payload_sha256' = NEW.superseded_payload_sha256
               AND metadata ->> 'superseded_canonical_snapshot_sha256' = NEW.superseded_canonical_snapshot_sha256
               AND metadata ->> 'failure_verification_report_id' = NEW.failure_verification_report_id::text
               AND metadata ->> 'failure_verification_report_sha256' = NEW.failure_verification_report_sha256
               AND metadata ->> 'replacement_final_archive_batch_id' = NEW.replacement_final_archive_batch_id::text
               AND metadata ->> 'replacement_artifact_id' = NEW.replacement_artifact_id::text
               AND metadata ->> 'replacement_payload_sha256' = NEW.replacement_payload_sha256
               AND metadata ->> 'replacement_canonical_snapshot_sha256' = NEW.replacement_canonical_snapshot_sha256;
             IF NOT FOUND OR state_event_type <> 'terminal_archive_superseded'
                OR state_previous_archive IS DISTINCT FROM NEW.superseded_final_archive_batch_id
                OR state_next_archive IS DISTINCT FROM NEW.replacement_final_archive_batch_id
                OR state_actor_type IS DISTINCT FROM NEW.actor_type
                OR state_actor_user_id IS DISTINCT FROM NEW.actor_user_id
                OR state_actor_capability IS DISTINCT FROM NEW.actor_capability
                OR state_correlation_id IS DISTINCT FROM NEW.correlation_id THEN
                 RAISE EXCEPTION 'terminal archive supersession requires exact workspace-state supersession event evidence';
             END IF;
             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TRIGGER migration_final_archive_supersessions_validate_scope
         BEFORE INSERT ON migration_final_archive_supersessions
         FOR EACH ROW EXECUTE FUNCTION validate_migration_final_archive_supersession()"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION enforce_migration_final_archive_supersession_truth_at_commit()
         RETURNS trigger AS $$
         BEGIN
             IF NOT EXISTS (
                 SELECT 1
                 FROM workspace_migration_states states
                 WHERE states.workspace_id = NEW.workspace_id
                   AND states.final_archive_batch_id = NEW.replacement_final_archive_batch_id
                   AND states.current_authoritative_system = 'quickbooks_online'
                   AND states.migration_interaction_mode = 'cutover_frozen'
                   AND states.parallel_run_write_policy = 'hard_read_only'
             ) THEN
                 RAISE EXCEPTION 'terminal archive supersession requires the exact serialized pre-commit workspace archive rebinding';
             END IF;
             RETURN NULL;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE CONSTRAINT TRIGGER migration_final_archive_supersessions_require_workspace_rebinding
         AFTER INSERT ON migration_final_archive_supersessions
         DEFERRABLE INITIALLY DEFERRED
         FOR EACH ROW EXECUTE FUNCTION enforce_migration_final_archive_supersession_truth_at_commit()"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TRIGGER migration_final_archive_supersessions_append_only
         BEFORE UPDATE OR DELETE ON migration_final_archive_supersessions
         FOR EACH ROW EXECUTE FUNCTION enforce_migration_append_only()"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "GRANT SELECT, INSERT ON migration_final_archive_supersessions TO app_runtime"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "REVOKE UPDATE, DELETE ON migration_final_archive_supersessions FROM app_runtime"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "ALTER TABLE migration_final_archive_supersessions ENABLE ROW LEVEL SECURITY"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "ALTER TABLE migration_final_archive_supersessions FORCE ROW LEVEL SECURITY"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "CREATE POLICY tenant_isolation_migration_final_archive_supersessions
         ON migration_final_archive_supersessions FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id())
         WITH CHECK (workspace_id = current_workspace_id())"
    )
    .statement()
    .await?;

    Ok(())
}
