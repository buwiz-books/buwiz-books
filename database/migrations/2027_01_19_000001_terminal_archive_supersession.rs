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

    db::query!(
        tx,
        "CREATE FUNCTION migration_terminal_archive_supersession_resolution_evidence_is_valid(
             p_workspace_id UUID,
             p_exception_id UUID,
             p_evidence JSONB,
             p_actor_user_id BIGINT,
             p_signer_capability TEXT,
             p_correlation_id UUID
         ) RETURNS BOOLEAN
         LANGUAGE sql
         STABLE
         AS $$
             SELECT EXISTS (
                 SELECT 1
                 FROM migration_exceptions exceptions
                 JOIN migration_batches superseded_batch
                   ON superseded_batch.workspace_id = exceptions.workspace_id
                  AND superseded_batch.id = exceptions.batch_id
                 JOIN migration_verification_reports exception_reports
                   ON exception_reports.workspace_id = exceptions.workspace_id
                  AND exception_reports.id = exceptions.verification_report_id
                  AND exception_reports.batch_id = exceptions.batch_id
                 JOIN migration_final_archive_supersessions supersessions
                   ON supersessions.workspace_id = exceptions.workspace_id
                  AND supersessions.id = migration_text_uuid_or_null(p_evidence ->> 'terminal_archive_supersession_id')
                 JOIN migration_batches replacement_batch
                   ON replacement_batch.workspace_id = supersessions.workspace_id
                  AND replacement_batch.id = supersessions.replacement_final_archive_batch_id
                 WHERE exceptions.workspace_id = p_workspace_id
                   AND exceptions.id = p_exception_id
                   AND migration_text_uuid_or_null(p_evidence ->> 'migration_exception_id') = exceptions.id
                   AND p_evidence ->> 'kind' = 'terminal_archive_supersession'
                   AND p_evidence ->> 'lifecycle_closure' = 'system_terminal_archive_supersession'
                   AND p_evidence ->> 'exception_reason_code' = exceptions.reason_code
                   AND migration_text_uuid_or_null(p_evidence ->> 'exception_verification_report_id') IS NOT DISTINCT FROM exceptions.verification_report_id
                   AND migration_text_uuid_or_null(p_evidence ->> 'exception_control_total_id') IS NOT DISTINCT FROM exceptions.control_total_id
                   AND exceptions.severity = 'critical'
                   AND superseded_batch.batch_kind = 'final_archive'
                   AND superseded_batch.root_batch_id = supersessions.root_batch_id
                   AND exception_reports.verification_type = 'final_cutover_verification'
                   AND exception_reports.overall_result IN ('failed', 'unresolved')
                   AND replacement_batch.batch_kind = 'final_archive'
                   AND replacement_batch.root_batch_id = supersessions.root_batch_id
                   AND supersessions.superseded_final_archive_batch_id = exceptions.batch_id
                   AND migration_text_uuid_or_null(p_evidence ->> 'superseded_final_archive_batch_id') = supersessions.superseded_final_archive_batch_id
                   AND migration_text_uuid_or_null(p_evidence ->> 'replacement_final_archive_batch_id') = supersessions.replacement_final_archive_batch_id
                   AND migration_text_uuid_or_null(p_evidence ->> 'superseded_artifact_id') = supersessions.superseded_artifact_id
                   AND migration_text_uuid_or_null(p_evidence ->> 'replacement_artifact_id') = supersessions.replacement_artifact_id
                   AND p_evidence ->> 'superseded_payload_sha256' = supersessions.superseded_payload_sha256
                   AND p_evidence ->> 'replacement_payload_sha256' = supersessions.replacement_payload_sha256
                   AND p_evidence ->> 'superseded_canonical_snapshot_sha256' = supersessions.superseded_canonical_snapshot_sha256
                   AND p_evidence ->> 'replacement_canonical_snapshot_sha256' = supersessions.replacement_canonical_snapshot_sha256
                   AND migration_text_uuid_or_null(p_evidence ->> 'failure_verification_report_id') = supersessions.failure_verification_report_id
                   AND p_evidence ->> 'failure_verification_report_sha256' = supersessions.failure_verification_report_sha256
                   AND migration_text_uuid_or_null(p_evidence ->> 'workspace_state_event_id') = supersessions.workspace_state_event_id
                   AND p_evidence ->> 'terminal_archive_supersession_actor_type' = supersessions.actor_type
                   AND p_evidence ->> 'actor_user_id' = supersessions.actor_user_id::text
                   AND p_evidence ->> 'actor_capability' = supersessions.actor_capability
                   AND migration_text_uuid_or_null(p_evidence ->> 'correlation_id') = supersessions.correlation_id
                   AND supersessions.actor_user_id = p_actor_user_id
                   AND supersessions.actor_capability = p_signer_capability
                   AND supersessions.correlation_id = p_correlation_id
             )
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION validate_migration_exception_resolution_supersession()
         RETURNS trigger AS $$
         BEGIN
             IF NEW.next_status = 'resolved'
                AND NEW.evidence_json -> 'validated_resolution_evidence' ->> 'kind' IS DISTINCT FROM 'terminal_archive_supersession'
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
        "CREATE OR REPLACE FUNCTION validate_migration_exception_resolution_scope()
         RETURNS trigger AS $$
         DECLARE
             exception_batch UUID;
             exception_status TEXT;
             exception_reason TEXT;
             exception_root UUID;
             validated jsonb;
             validated_kind TEXT;
             evidence_id UUID;
             evidence_hash TEXT;
         BEGIN
             SELECT batch_id, status, reason_code INTO exception_batch, exception_status, exception_reason
             FROM migration_exceptions
             WHERE workspace_id = NEW.workspace_id AND id = NEW.migration_exception_id
             FOR UPDATE;
             IF exception_batch IS DISTINCT FROM NEW.batch_id THEN
                 RAISE EXCEPTION 'exception resolution evidence must belong to the exception batch';
             END IF;
             IF exception_status IS DISTINCT FROM NEW.previous_status THEN
                 RAISE EXCEPTION 'exception resolution evidence must bind the exact current exception status';
             END IF;
             SELECT root_batch_id INTO exception_root
             FROM migration_batches
             WHERE workspace_id = NEW.workspace_id AND id = NEW.batch_id;
             IF NEW.action <> NEW.next_status THEN
                 RAISE EXCEPTION 'exception resolution action must match its next status';
             END IF;
             IF NEW.next_status = 'acknowledged' AND NEW.previous_status <> 'open' THEN
                 RAISE EXCEPTION 'acknowledgment requires an open exception and cannot reopen or repeat itself';
             END IF;
             IF NEW.next_status IN ('resolved', 'accepted') AND NEW.previous_status NOT IN ('open', 'acknowledged') THEN
                 RAISE EXCEPTION 'resolved and accepted exception evidence require an open or acknowledged exception';
             END IF;
             IF (NEW.evidence_json ->> 'exact_exception_version')::int IS DISTINCT FROM NEW.exact_exception_version
                OR NEW.evidence_json ->> 'reason' IS DISTINCT FROM NEW.reason THEN
                 RAISE EXCEPTION 'exception resolution evidence must bind the exact exception version and reason';
             END IF;
             IF NOT EXISTS (
                 SELECT 1 FROM workspace_members members
                 WHERE members.workspace_id = NEW.workspace_id
                   AND members.user_id = NEW.actor_user_id
                   AND members.role = NEW.signer_capability
             ) THEN
                 RAISE EXCEPTION 'exception resolution signer capability must match exact workspace membership';
             END IF;

             IF NEW.next_status = 'accepted' THEN
                 IF NOT migration_reason_code_acceptance_eligible(exception_reason) THEN
                     RAISE EXCEPTION 'accepted exception evidence is limited to genuine exact drift discrepancies';
                 END IF;
                 IF NOT migration_exception_linked_acceptance_evidence_is_valid(
                     NEW.workspace_id,
                     NEW.migration_exception_id,
                     NEW.evidence_json -> 'linked_exact_evidence'
                 ) THEN
                     RAISE EXCEPTION 'accepted exception evidence must bind complete, evaluable exact immutable drift evidence';
                 END IF;
             END IF;

             IF NEW.next_status = 'resolved' THEN
                 validated := NEW.evidence_json -> 'validated_resolution_evidence';
                 validated_kind := validated ->> 'kind';
                 IF validated_kind = 'parallel_comparison' THEN
                     evidence_id := (validated ->> 'parallel_comparison_id')::uuid;
                     evidence_hash := validated ->> 'canonical_comparison_sha256';
                     IF NOT migration_parallel_resolution_evidence_is_valid(
                         NEW.workspace_id,
                         NEW.migration_exception_id,
                         evidence_id,
                         evidence_hash
                     ) THEN
                         RAISE EXCEPTION 'resolved exception comparison evidence must be exact, complete, evaluable, and deterministically postdate the original evidence';
                     END IF;
                 ELSIF validated_kind = 'terminal_archive_supersession' THEN
                     IF NEW.actor_type <> 'system' THEN
                         RAISE EXCEPTION 'terminal archive supersession closure must be system lifecycle evidence';
                     END IF;
                     IF NOT migration_terminal_archive_supersession_resolution_evidence_is_valid(
                         NEW.workspace_id,
                         NEW.migration_exception_id,
                         validated,
                         NEW.actor_user_id,
                         NEW.signer_capability,
                         NEW.correlation_id
                     ) THEN
                         RAISE EXCEPTION 'terminal archive supersession closure must bind exact causal immutable replacement evidence';
                     END IF;
                 ELSE
                     RAISE EXCEPTION 'resolved exception evidence must include validated immutable parallel-comparison or terminal-archive-supersession evidence';
                 END IF;
             END IF;
             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION migration_exception_closure_is_valid(
             p_workspace_id UUID,
             p_exception_id UUID
         ) RETURNS BOOLEAN
         LANGUAGE sql
         STABLE
         AS $$
             SELECT EXISTS (
                 SELECT 1
                 FROM migration_exceptions exceptions
                 WHERE exceptions.workspace_id = p_workspace_id
                   AND exceptions.id = p_exception_id
                   AND exceptions.status IN ('resolved', 'accepted')
                   AND (
                       EXISTS (
                           SELECT 1 FROM migration_exception_resolutions resolutions
                           WHERE resolutions.workspace_id = exceptions.workspace_id
                             AND resolutions.migration_exception_id = exceptions.id
                             AND resolutions.batch_id = exceptions.batch_id
                             AND resolutions.action = exceptions.status
                             AND resolutions.next_status = exceptions.status
                             AND resolutions.exact_exception_version = exceptions.version - 1
                             AND (
                                 (
                                     exceptions.status = 'accepted'
                                     AND migration_reason_code_acceptance_eligible(exceptions.reason_code)
                                     AND migration_exception_linked_acceptance_evidence_is_valid(
                                         exceptions.workspace_id,
                                         exceptions.id,
                                         resolutions.evidence_json -> 'linked_exact_evidence'
                                     )
                                 )
                                 OR (
                                     exceptions.status = 'resolved'
                                     AND resolutions.evidence_json -> 'validated_resolution_evidence' ->> 'kind' = 'parallel_comparison'
                                     AND migration_parallel_resolution_evidence_is_valid(
                                         exceptions.workspace_id,
                                         exceptions.id,
                                         migration_text_uuid_or_null(resolutions.evidence_json -> 'validated_resolution_evidence' ->> 'parallel_comparison_id'),
                                         resolutions.evidence_json -> 'validated_resolution_evidence' ->> 'canonical_comparison_sha256'
                                     )
                                 )
                                 OR (
                                     exceptions.status = 'resolved'
                                     AND resolutions.evidence_json -> 'validated_resolution_evidence' ->> 'kind' = 'terminal_archive_supersession'
                                     AND migration_terminal_archive_supersession_resolution_evidence_is_valid(
                                         exceptions.workspace_id,
                                         exceptions.id,
                                         resolutions.evidence_json -> 'validated_resolution_evidence',
                                         resolutions.actor_user_id,
                                         resolutions.signer_capability,
                                         resolutions.correlation_id
                                     )
                                 )
                             )
                       )
                       OR (
                           exceptions.status = 'accepted'
                           AND migration_reason_code_acceptance_eligible(exceptions.reason_code)
                           AND migration_exception_verification_acceptance_evidence_is_capable(
                               exceptions.workspace_id,
                               exceptions.id
                           )
                           AND EXISTS (
                               SELECT 1
                               FROM migration_verification_acceptances acceptances
                               JOIN migration_verification_reports reports
                                 ON reports.workspace_id = acceptances.workspace_id
                                AND reports.id = acceptances.verification_report_id
                               WHERE acceptances.workspace_id = exceptions.workspace_id
                                 AND acceptances.id = migration_text_uuid_or_null(exceptions.resolution_evidence_json ->> 'acceptance_id')
                                 AND acceptances.verification_report_id = exceptions.verification_report_id
                                 AND acceptances.verification_report_id = migration_text_uuid_or_null(exceptions.resolution_evidence_json ->> 'verification_report_id')
                                 AND acceptances.report_sha256 = reports.report_sha256
                                 AND reports.report_sha256 = exceptions.resolution_evidence_json ->> 'report_sha256'
                                 AND migration_verification_acceptance_covers_exception(
                                     exceptions.workspace_id,
                                     exceptions.id,
                                     acceptances.id
                                 )
                           )
                       )
                       OR (
                           exceptions.status = 'resolved'
                           AND exceptions.resolution_evidence_json ->> 'resolution' = 'superseded_verification_passed_or_no_longer_raises_this_exception'
                           AND migration_verification_supersession_is_valid(
                               exceptions.workspace_id,
                               exceptions.id,
                               migration_text_uuid_or_null(exceptions.resolution_evidence_json ->> 'resolution_verification_report_id')
                           )
                       )
                   )
             )
         $$"
    )
    .statement()
    .await?;

    Ok(())
}
