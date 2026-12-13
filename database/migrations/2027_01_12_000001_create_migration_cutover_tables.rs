use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE migration_operations
         DROP CONSTRAINT migration_operations_operation_type_check"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE migration_operations
         ADD CONSTRAINT migration_operations_operation_type_check CHECK (operation_type IN (
             'normalize', 'apply_reference_data', 'validate_pre_commit', 'commit_journal_history',
             'stage_bank_transactions', 'verify_post_commit', 'verify_final_cutover', 'refresh_delta',
             'compare_parallel_period', 'reverse_committed_journal', 'remediate_committed_staging',
             'apply_corrective_mapping', 'archive_final_export', 'cutover'
         ))"
    )
    .statement()
    .await?;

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
                 valid_transition := OLD.status = 'verifying' AND NEW.batch_kind NOT IN ('final_archive', 'cutover');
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
        "CREATE OR REPLACE FUNCTION enforce_migration_batch_transition_truth_at_commit()
         RETURNS trigger AS $$
         BEGIN
             IF NEW.status = 'ready_for_commit'
                AND NEW.batch_kind NOT IN ('final_archive', 'cutover')
                AND NOT EXISTS (
                    SELECT 1
                    FROM migration_batch_events events
                    JOIN migration_verification_reports vr
                      ON vr.workspace_id = events.workspace_id
                     AND vr.id = events.verification_report_id
                    WHERE events.workspace_id = NEW.workspace_id
                      AND events.batch_id = NEW.id
                      AND events.event_type = 'status_transition'
                      AND events.previous_status = OLD.status
                      AND events.next_status = NEW.status
                      AND events.batch_version = NEW.version
                      AND vr.batch_id = NEW.id
                      AND vr.verification_type = 'pre_commit_validation'
                      AND vr.overall_result = 'passed'
                ) THEN
                 RAISE EXCEPTION 'ready-for-commit migration batches require exact passed pre-commit validation transition evidence';
             END IF;

             IF NEW.status = 'committed'
                AND EXISTS (
                    SELECT 1
                    FROM migration_operations operations
                    WHERE operations.workspace_id = NEW.workspace_id
                      AND operations.batch_id = NEW.id
                      AND operations.status IN ('pending', 'running', 'failed', 'cancelled')
                ) THEN
                 RAISE EXCEPTION 'committed migration batches cannot have incomplete or failed operations';
             END IF;

             IF NEW.status = 'remediation_required'
                AND NOT EXISTS (
                    SELECT 1
                    FROM migration_verification_reports reports
                    WHERE reports.workspace_id = NEW.workspace_id
                      AND reports.batch_id = NEW.id
                      AND reports.verification_type = 'post_commit_verification'
                      AND reports.overall_result IN ('failed', 'unresolved')
                ) THEN
                 RAISE EXCEPTION 'remediation-required migration batches require failed or unresolved post-commit verification evidence';
             END IF;

             IF NEW.status = 'committed'
                AND NEW.batch_kind = 'corrective_remediation'
                AND NOT EXISTS (
                    SELECT 1
                    FROM migration_operations operations
                    WHERE operations.workspace_id = NEW.workspace_id
                      AND operations.batch_id = NEW.id
                      AND operations.operation_type IN (
                          'reverse_committed_journal', 'remediate_committed_staging', 'apply_corrective_mapping'
                      )
                      AND operations.status = 'succeeded'
                ) THEN
                 RAISE EXCEPTION 'committed corrective remediation batches require a succeeded corrective operation';
             END IF;

             IF NEW.status = 'remediating'
                AND NOT EXISTS (
                    SELECT 1
                    FROM migration_batches corrective
                    WHERE corrective.workspace_id = NEW.workspace_id
                      AND corrective.parent_batch_id = NEW.id
                      AND corrective.batch_kind = 'corrective_remediation'
                ) THEN
                 RAISE EXCEPTION 'remediating migration batches require a corrective child batch';
             END IF;

             IF NEW.status = 'verifying'
                AND OLD.status = 'remediating'
                AND NOT EXISTS (
                    SELECT 1
                    FROM migration_batches corrective
                    WHERE corrective.workspace_id = NEW.workspace_id
                      AND corrective.parent_batch_id = NEW.id
                      AND corrective.batch_kind = 'corrective_remediation'
                      AND corrective.status = 'verified'
                ) THEN
                 RAISE EXCEPTION 'remediating migration batches cannot re-enter verification before the corrective child is verified';
             END IF;

             IF NEW.status = 'verified' AND NEW.batch_kind IN ('final_archive', 'cutover') THEN
                 IF NOT EXISTS (
                     SELECT 1
                     FROM migration_batch_events events
                     JOIN migration_verification_reports vr
                       ON vr.workspace_id = events.workspace_id
                      AND vr.id = events.verification_report_id
                     WHERE events.workspace_id = NEW.workspace_id
                       AND events.batch_id = NEW.id
                       AND events.event_type = 'status_transition'
                       AND events.previous_status = OLD.status
                       AND events.next_status = NEW.status
                       AND events.batch_version = NEW.version
                       AND vr.batch_id = NEW.id
                       AND vr.verification_type = 'final_cutover_verification'
                       AND migration_verification_report_row_is_acceptable(vr.workspace_id, vr.id)
                 ) THEN
                     RAISE EXCEPTION 'verified archive/cutover batches require exact acceptable final-cutover verification transition evidence';
                 END IF;
             ELSIF NEW.status = 'verified'
                AND NOT EXISTS (
                    SELECT 1
                    FROM migration_batch_events events
                    JOIN migration_verification_reports vr
                      ON vr.workspace_id = events.workspace_id
                     AND vr.id = events.verification_report_id
                    WHERE events.workspace_id = NEW.workspace_id
                      AND events.batch_id = NEW.id
                      AND events.event_type = 'status_transition'
                      AND events.previous_status = OLD.status
                      AND events.next_status = NEW.status
                      AND events.batch_version = NEW.version
                      AND vr.batch_id = NEW.id
                      AND vr.verification_type = 'post_commit_verification'
                      AND migration_verification_report_row_is_acceptable(vr.workspace_id, vr.id)
                ) THEN
                 RAISE EXCEPTION 'verified migration batches require exact acceptable post-commit verification transition evidence';
             END IF;

             IF NEW.status = 'cutover_ready'
                AND NOT EXISTS (
                    SELECT 1
                    FROM migration_batch_events events
                    JOIN migration_verification_reports vr
                      ON vr.workspace_id = events.workspace_id
                     AND vr.id = events.verification_report_id
                    WHERE events.workspace_id = NEW.workspace_id
                      AND events.batch_id = NEW.id
                      AND events.event_type = 'status_transition'
                      AND events.previous_status = OLD.status
                      AND events.next_status = NEW.status
                      AND events.batch_version = NEW.version
                      AND vr.batch_id = NEW.id
                      AND vr.verification_type = 'final_cutover_verification'
                      AND migration_verification_report_row_is_acceptable(vr.workspace_id, vr.id)
                ) THEN
                 RAISE EXCEPTION 'cutover-ready migration batches require exact acceptable final-cutover verification transition evidence';
             END IF;

             IF NEW.status = 'cutover_committed' THEN
                 IF NOT EXISTS (
                     SELECT 1
                     FROM migration_batch_events events
                     JOIN migration_verification_reports vr
                       ON vr.workspace_id = events.workspace_id
                      AND vr.id = events.verification_report_id
                     WHERE events.workspace_id = NEW.workspace_id
                       AND events.batch_id = NEW.id
                       AND events.event_type = 'status_transition'
                       AND events.previous_status = OLD.status
                       AND events.next_status = NEW.status
                       AND events.batch_version = NEW.version
                       AND vr.batch_id = NEW.id
                       AND vr.verification_type = 'final_cutover_verification'
                       AND migration_verification_report_row_is_acceptable(vr.workspace_id, vr.id)
                 ) THEN
                     RAISE EXCEPTION 'cutover-committed migration batches require exact acceptable final-cutover verification transition evidence';
                 END IF;
                 IF NOT EXISTS (
                     SELECT 1
                     FROM migration_operations operations
                     WHERE operations.workspace_id = NEW.workspace_id
                       AND operations.batch_id = NEW.id
                       AND operations.operation_type = 'cutover'
                       AND operations.status = 'succeeded'
                 ) THEN
                     RAISE EXCEPTION 'cutover-committed migration batches require a succeeded cutover operation';
                 END IF;
                 IF NOT EXISTS (
                     SELECT 1
                     FROM workspace_migration_states states
                     WHERE states.workspace_id = NEW.workspace_id
                       AND states.cutover_batch_id = NEW.id
                       AND states.final_archive_batch_id IS NOT NULL
                       AND states.current_authoritative_system = 'books'
                       AND states.migration_interaction_mode = 'books_authoritative'
                       AND states.parallel_run_write_policy IS NULL
                 ) THEN
                     RAISE EXCEPTION 'cutover-committed migration batches require the exact books-authoritative workspace flip';
                 END IF;
             END IF;
             RETURN NULL;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE workspace_migration_state_events
         ADD COLUMN previous_final_archive_batch_id UUID,
         ADD COLUMN next_final_archive_batch_id UUID,
         ADD COLUMN previous_cutover_batch_id UUID,
         ADD COLUMN next_cutover_batch_id UUID,
         ADD COLUMN previous_verification_report_id UUID,
         ADD COLUMN next_verification_report_id UUID"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE workspace_migration_state_events
         ADD CONSTRAINT workspace_state_events_previous_final_archive_fk
         FOREIGN KEY (workspace_id, previous_final_archive_batch_id)
         REFERENCES migration_batches (workspace_id, id) ON DELETE RESTRICT"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "ALTER TABLE workspace_migration_state_events
         ADD CONSTRAINT workspace_state_events_next_final_archive_fk
         FOREIGN KEY (workspace_id, next_final_archive_batch_id)
         REFERENCES migration_batches (workspace_id, id) ON DELETE RESTRICT"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "ALTER TABLE workspace_migration_state_events
         ADD CONSTRAINT workspace_state_events_previous_cutover_fk
         FOREIGN KEY (workspace_id, previous_cutover_batch_id)
         REFERENCES migration_batches (workspace_id, id) ON DELETE RESTRICT"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "ALTER TABLE workspace_migration_state_events
         ADD CONSTRAINT workspace_state_events_next_cutover_fk
         FOREIGN KEY (workspace_id, next_cutover_batch_id)
         REFERENCES migration_batches (workspace_id, id) ON DELETE RESTRICT"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "ALTER TABLE workspace_migration_state_events
         ADD CONSTRAINT workspace_state_events_previous_verification_report_fk
         FOREIGN KEY (workspace_id, previous_verification_report_id)
         REFERENCES migration_verification_reports (workspace_id, id) ON DELETE RESTRICT"
    )
    .statement()
    .await?;
    db::query!(
        tx,
        "ALTER TABLE workspace_migration_state_events
         ADD CONSTRAINT workspace_state_events_next_verification_report_fk
         FOREIGN KEY (workspace_id, next_verification_report_id)
         REFERENCES migration_verification_reports (workspace_id, id) ON DELETE RESTRICT"
    )
    .statement()
    .await?;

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
             'verification_completed'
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
                AND NEW.final_archive_batch_id IS DISTINCT FROM OLD.final_archive_batch_id THEN
                 RAISE EXCEPTION 'final archive batch reference is forward-only and immutable once recorded';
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
                       'verification_completed'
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
        "CREATE TABLE migration_final_archive_members (
            id UUID PRIMARY KEY,
            workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            final_archive_batch_id UUID NOT NULL,
            artifact_id UUID NOT NULL,
            member_ordinal INTEGER NOT NULL CHECK (member_ordinal >= 1),
            member_name TEXT NOT NULL CHECK (octet_length(member_name) BETWEEN 1 AND 256),
            sheet_name TEXT CHECK (sheet_name IS NULL OR octet_length(sheet_name) BETWEEN 1 AND 256),
            byte_size BIGINT NOT NULL CHECK (byte_size >= 0),
            content_sha256 TEXT NOT NULL CHECK (content_sha256 ~ '^[0-9a-f]{{64}}$'),
            row_count BIGINT NOT NULL CHECK (row_count >= 0),
            canonical_headers_sha256 TEXT CHECK (
                canonical_headers_sha256 IS NULL OR canonical_headers_sha256 ~ '^[0-9a-f]{{64}}$'
            ),
            schema_status TEXT NOT NULL CHECK (schema_status IN ('valid', 'invalid', 'not_required', 'unavailable')),
            inferred_object_type TEXT NOT NULL CHECK (octet_length(inferred_object_type) BETWEEN 1 AND 128),
            object_type_basis TEXT NOT NULL CHECK (octet_length(object_type_basis) BETWEEN 1 AND 128),
            evidence_json JSONB NOT NULL CHECK (
                jsonb_typeof(evidence_json) = 'object' AND octet_length(evidence_json::text) <= 65536
            ),
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            UNIQUE (workspace_id, id),
            UNIQUE (workspace_id, final_archive_batch_id, member_ordinal),
            FOREIGN KEY (workspace_id, final_archive_batch_id)
                REFERENCES migration_batches (workspace_id, id) ON DELETE CASCADE,
            FOREIGN KEY (workspace_id, artifact_id)
                REFERENCES migration_source_artifacts (workspace_id, id) ON DELETE RESTRICT
        )"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION validate_migration_final_archive_member()
         RETURNS trigger AS $$
         DECLARE
             batch_kind TEXT;
             artifact_batch UUID;
         BEGIN
             SELECT migration_batches.batch_kind INTO batch_kind
             FROM migration_batches
             WHERE workspace_id = NEW.workspace_id AND id = NEW.final_archive_batch_id;
             IF NOT FOUND OR batch_kind <> 'final_archive' THEN
                 RAISE EXCEPTION 'final archive member evidence must belong to a final-archive batch';
             END IF;
             SELECT batch_id INTO artifact_batch
             FROM migration_source_artifacts
             WHERE workspace_id = NEW.workspace_id AND id = NEW.artifact_id;
             IF artifact_batch IS DISTINCT FROM NEW.final_archive_batch_id THEN
                 RAISE EXCEPTION 'final archive member evidence must reference an artifact in the same final-archive batch';
             END IF;
             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TRIGGER migration_final_archive_members_validate_scope
         BEFORE INSERT ON migration_final_archive_members
         FOR EACH ROW EXECUTE FUNCTION validate_migration_final_archive_member()"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TRIGGER migration_final_archive_members_append_only
         BEFORE UPDATE OR DELETE ON migration_final_archive_members
         FOR EACH ROW EXECUTE FUNCTION enforce_migration_append_only()"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TABLE migration_cutover_attestations (
            id UUID PRIMARY KEY,
            workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            batch_id UUID NOT NULL,
            attestation_type TEXT NOT NULL CHECK (attestation_type IN (
                'terminal_inventory_owner', 'archive_restore_runbook', 'cutoff_no_quickbooks_writes',
                'tax_bir_currency_signoff', 'bank_reconciliation_report_only_signoff'
            )),
            bound_artifact_id UUID,
            bound_verification_report_id UUID,
            exact_evidence_sha256 TEXT NOT NULL CHECK (exact_evidence_sha256 ~ '^[0-9a-f]{{64}}$'),
            statement TEXT NOT NULL CHECK (octet_length(statement) BETWEEN 1 AND 4096),
            evidence_json JSONB NOT NULL CHECK (
                jsonb_typeof(evidence_json) = 'object' AND octet_length(evidence_json::text) <= 65536
            ),
            idempotency_key TEXT NOT NULL CHECK (octet_length(idempotency_key) BETWEEN 1 AND 256),
            request_sha256 TEXT NOT NULL CHECK (request_sha256 ~ '^[0-9a-f]{{64}}$'),
            signer_user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
            signer_capability TEXT NOT NULL CHECK (signer_capability IN ('owner', 'accountant')),
            correlation_id UUID NOT NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            UNIQUE (workspace_id, id),
            UNIQUE (workspace_id, idempotency_key),
            FOREIGN KEY (workspace_id, batch_id)
                REFERENCES migration_batches (workspace_id, id) ON DELETE CASCADE,
            FOREIGN KEY (workspace_id, bound_artifact_id)
                REFERENCES migration_source_artifacts (workspace_id, id) ON DELETE RESTRICT,
            FOREIGN KEY (workspace_id, bound_verification_report_id)
                REFERENCES migration_verification_reports (workspace_id, id) ON DELETE RESTRICT
        )"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION validate_migration_cutover_attestation()
         RETURNS trigger AS $$
         DECLARE
             batch_kind TEXT;
             batch_root UUID;
             artifact_batch UUID;
             artifact_root UUID;
             report_root UUID;
             signer_role TEXT;
             artifact_payload_sha256 TEXT;
             report_batch UUID;
             report_type TEXT;
             report_result TEXT;
             report_batch_kind TEXT;
         BEGIN
             SELECT migration_batches.batch_kind, migration_batches.root_batch_id
               INTO batch_kind, batch_root
             FROM migration_batches
             WHERE workspace_id = NEW.workspace_id AND id = NEW.batch_id;
             IF NOT FOUND THEN
                 RAISE EXCEPTION 'cutover attestation batch is missing';
             END IF;
             IF NEW.attestation_type IN ('terminal_inventory_owner', 'archive_restore_runbook') THEN
                 IF batch_kind <> 'final_archive' THEN
                     RAISE EXCEPTION 'inventory and runbook attestations must bind a final-archive batch';
                 END IF;
             ELSIF batch_kind <> 'cutover' THEN
                 RAISE EXCEPTION 'cutoff, tax, and reconciliation attestations must bind a cutover batch';
             END IF;

             IF NEW.bound_artifact_id IS NOT NULL THEN
                 SELECT batch_id INTO artifact_batch
                 FROM migration_source_artifacts
                 WHERE workspace_id = NEW.workspace_id AND id = NEW.bound_artifact_id;
                 SELECT root_batch_id INTO artifact_root
                 FROM migration_batches
                 WHERE workspace_id = NEW.workspace_id AND id = artifact_batch;
                 IF artifact_root IS DISTINCT FROM batch_root THEN
                     RAISE EXCEPTION 'cutover attestation artifact evidence must belong to the same migration root chain';
                 END IF;
                 IF NEW.attestation_type IN ('terminal_inventory_owner', 'archive_restore_runbook')
                    AND artifact_batch IS DISTINCT FROM NEW.batch_id THEN
                     RAISE EXCEPTION 'inventory and runbook attestations must bind exact artifacts from their final-archive batch';
                 END IF;
             END IF;

             IF NEW.bound_verification_report_id IS NOT NULL THEN
                 SELECT batch_id, verification_type, overall_result INTO report_batch, report_type, report_result
                 FROM migration_verification_reports
                 WHERE workspace_id = NEW.workspace_id AND id = NEW.bound_verification_report_id;
                 SELECT migration_batches.root_batch_id, migration_batches.batch_kind INTO report_root, report_batch_kind
                 FROM migration_batches
                 WHERE workspace_id = NEW.workspace_id AND id = report_batch;
                 IF report_root IS DISTINCT FROM batch_root THEN
                     RAISE EXCEPTION 'cutover attestation report evidence must belong to the same migration root chain';
                 END IF;
             END IF;

             SELECT role INTO signer_role
             FROM workspace_members
             WHERE workspace_id = NEW.workspace_id AND user_id = NEW.signer_user_id;
             IF signer_role IS DISTINCT FROM NEW.signer_capability THEN
                 RAISE EXCEPTION 'cutover attestation signer capability must match exact workspace membership';
             END IF;
             IF NEW.attestation_type IN ('terminal_inventory_owner', 'cutoff_no_quickbooks_writes')
                AND NEW.signer_capability <> 'owner' THEN
                 RAISE EXCEPTION 'terminal inventory and cutoff attestations require owner capability';
             END IF;

             IF NEW.attestation_type IN ('terminal_inventory_owner', 'archive_restore_runbook') THEN
                 SELECT payload_sha256 INTO artifact_payload_sha256
                 FROM migration_source_artifacts
                 WHERE workspace_id = NEW.workspace_id AND id = NEW.bound_artifact_id;
                 IF NEW.evidence_json ->> 'archive_payload_sha256' IS DISTINCT FROM artifact_payload_sha256 THEN
                     RAISE EXCEPTION 'archive-scoped attestation evidence must bind the exact artifact payload hash';
                 END IF;
             END IF;
             IF NEW.attestation_type = 'cutoff_no_quickbooks_writes' THEN
                 IF NEW.bound_verification_report_id IS NULL
                    OR report_type IS DISTINCT FROM 'final_cutover_verification'
                    OR report_result IS DISTINCT FROM 'passed'
                    OR report_batch_kind IS DISTINCT FROM 'final_archive' THEN
                     RAISE EXCEPTION 'cutoff acknowledgment must bind a passed final-archive verification report';
                 END IF;
                 IF NEW.evidence_json ->> 'cutoff_at' IS NULL AND NEW.evidence_json ->> 'cutoff_date' IS NULL THEN
                     RAISE EXCEPTION 'cutoff acknowledgment evidence must include cutoff_at or cutoff_date';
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
        "CREATE TRIGGER migration_cutover_attestations_validate_scope
         BEFORE INSERT ON migration_cutover_attestations
         FOR EACH ROW EXECUTE FUNCTION validate_migration_cutover_attestation()"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TRIGGER migration_cutover_attestations_append_only
         BEFORE UPDATE OR DELETE ON migration_cutover_attestations
         FOR EACH ROW EXECUTE FUNCTION enforce_migration_append_only()"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TABLE migration_exception_resolutions (
            id UUID PRIMARY KEY,
            workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
            migration_exception_id UUID NOT NULL,
            batch_id UUID NOT NULL,
            action TEXT NOT NULL CHECK (action IN ('acknowledged', 'resolved', 'accepted')),
            previous_status TEXT NOT NULL CHECK (previous_status IN ('open', 'acknowledged', 'resolved', 'accepted', 'quarantined')),
            next_status TEXT NOT NULL CHECK (next_status IN ('acknowledged', 'resolved', 'accepted')),
            exact_exception_version BIGINT NOT NULL CHECK (exact_exception_version >= 1),
            reason TEXT NOT NULL CHECK (octet_length(reason) BETWEEN 1 AND 4096),
            evidence_json JSONB NOT NULL CHECK (
                jsonb_typeof(evidence_json) = 'object' AND octet_length(evidence_json::text) <= 65536
            ),
            idempotency_key TEXT NOT NULL CHECK (octet_length(idempotency_key) BETWEEN 1 AND 256),
            request_sha256 TEXT NOT NULL CHECK (request_sha256 ~ '^[0-9a-f]{{64}}$'),
            actor_type TEXT NOT NULL CHECK (actor_type IN ('user', 'system', 'agent', 'job')),
            actor_user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
            signer_capability TEXT NOT NULL CHECK (signer_capability IN ('owner', 'accountant')),
            correlation_id UUID NOT NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            UNIQUE (workspace_id, id),
            UNIQUE (workspace_id, idempotency_key),
            FOREIGN KEY (workspace_id, migration_exception_id)
                REFERENCES migration_exceptions (workspace_id, id) ON DELETE CASCADE,
            FOREIGN KEY (workspace_id, batch_id)
                REFERENCES migration_batches (workspace_id, id) ON DELETE CASCADE
        )"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION validate_migration_exception_resolution_scope()
         RETURNS trigger AS $$
         DECLARE
             exception_batch UUID;
             exception_status TEXT;
             exception_root UUID;
             linked_ok BOOLEAN := FALSE;
             validated jsonb;
             validated_kind TEXT;
             evidence_id UUID;
             evidence_hash TEXT;
             actual_hash TEXT;
             drift TEXT;
             canonical jsonb;
             original_start DATE;
             original_end DATE;
             original_scope UUID;
             resolution_start DATE;
             resolution_end DATE;
             resolution_scope UUID;
         BEGIN
             SELECT batch_id, status INTO exception_batch, exception_status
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
                 IF jsonb_typeof(NEW.evidence_json -> 'linked_exact_evidence' -> 'parallel_comparisons') = 'array' THEN
                     SELECT EXISTS (
                         SELECT 1
                         FROM jsonb_array_elements(NEW.evidence_json -> 'linked_exact_evidence' -> 'parallel_comparisons') needle
                         JOIN migration_parallel_comparison_exceptions links
                           ON links.workspace_id = NEW.workspace_id
                          AND links.migration_exception_id = NEW.migration_exception_id
                          AND links.comparison_id = (needle.value ->> 'comparison_id')::uuid
                         JOIN migration_parallel_run_comparisons comparisons
                           ON comparisons.workspace_id = links.workspace_id
                          AND comparisons.id = links.comparison_id
                          AND comparisons.canonical_comparison_sha256 = needle.value ->> 'canonical_comparison_sha256'
                     ) INTO linked_ok;
                 END IF;
                 IF NOT linked_ok
                    AND jsonb_typeof(NEW.evidence_json -> 'linked_exact_evidence' -> 'verification_report') = 'object' THEN
                     SELECT EXISTS (
                         SELECT 1
                         FROM migration_exceptions exceptions
                         JOIN migration_verification_reports reports
                           ON reports.workspace_id = exceptions.workspace_id
                          AND reports.id = exceptions.verification_report_id
                          AND reports.id = (NEW.evidence_json -> 'linked_exact_evidence' -> 'verification_report' ->> 'verification_report_id')::uuid
                          AND reports.report_sha256 = NEW.evidence_json -> 'linked_exact_evidence' -> 'verification_report' ->> 'report_sha256'
                         WHERE exceptions.workspace_id = NEW.workspace_id
                           AND exceptions.id = NEW.migration_exception_id
                     ) INTO linked_ok;
                 END IF;
                 IF NOT linked_ok THEN
                     RAISE EXCEPTION 'accepted exception evidence must bind exact immutable comparison or verification evidence';
                 END IF;
             END IF;

             IF NEW.next_status = 'resolved' THEN
                 validated := NEW.evidence_json -> 'validated_resolution_evidence';
                 validated_kind := validated ->> 'kind';
                 IF validated_kind = 'parallel_comparison' THEN
                     evidence_id := (validated ->> 'parallel_comparison_id')::uuid;
                     evidence_hash := validated ->> 'canonical_comparison_sha256';
                     SELECT comparisons.canonical_comparison_sha256, comparisons.drift_classification, comparisons.canonical_deltas_json,
                            comparisons.comparison_period_start, comparisons.comparison_period_end, comparisons.financial_account_id
                       INTO actual_hash, drift, canonical, resolution_start, resolution_end, resolution_scope
                     FROM migration_parallel_run_comparisons comparisons
                     WHERE comparisons.workspace_id = NEW.workspace_id
                       AND comparisons.id = evidence_id
                       AND comparisons.root_batch_id = exception_root;
                     IF actual_hash IS NULL OR actual_hash IS DISTINCT FROM evidence_hash THEN
                         RAISE EXCEPTION 'resolved exception comparison evidence must bind an exact immutable comparison in the same root chain';
                     END IF;
                     IF EXISTS (
                         SELECT 1 FROM migration_parallel_comparison_exceptions links
                         WHERE links.workspace_id = NEW.workspace_id
                           AND links.migration_exception_id = NEW.migration_exception_id
                           AND links.comparison_id = evidence_id
                     ) THEN
                         RAISE EXCEPTION 'the original drift comparison cannot prove its own resolution';
                     END IF;
                     SELECT comparisons.comparison_period_start, comparisons.comparison_period_end, comparisons.financial_account_id
                       INTO original_start, original_end, original_scope
                     FROM migration_parallel_comparison_exceptions links
                     JOIN migration_parallel_run_comparisons comparisons
                       ON comparisons.workspace_id = links.workspace_id AND comparisons.id = links.comparison_id
                     WHERE links.workspace_id = NEW.workspace_id
                       AND links.migration_exception_id = NEW.migration_exception_id
                     ORDER BY comparisons.created_at ASC, comparisons.id ASC LIMIT 1;
                     IF original_start IS NOT NULL
                        AND (original_start IS DISTINCT FROM resolution_start
                             OR original_end IS DISTINCT FROM resolution_end
                             OR original_scope IS DISTINCT FROM resolution_scope) THEN
                         RAISE EXCEPTION 'resolved exception comparison evidence must cover the exact original drift window and financial-account scope';
                     END IF;
                     IF drift IS DISTINCT FROM 'none'
                        OR COALESCE((canonical -> 'coverage_completeness' -> 'object_families' ->> 'complete')::boolean, FALSE) = FALSE
                        OR COALESCE((canonical -> 'coverage_completeness' -> 'watermark' ->> 'complete')::boolean, FALSE) = FALSE THEN
                         RAISE EXCEPTION 'resolved exception comparison evidence must be drift-free with complete object-family and watermark coverage';
                     END IF;
                 ELSE
                     RAISE EXCEPTION 'resolved exception evidence must include validated immutable parallel-comparison evidence';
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
        "CREATE TRIGGER migration_exception_resolutions_validate_scope
         BEFORE INSERT ON migration_exception_resolutions
         FOR EACH ROW EXECUTE FUNCTION validate_migration_exception_resolution_scope()"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION enforce_migration_exception_resolution_truth_at_commit()
         RETURNS trigger AS $$
         BEGIN
             IF NOT EXISTS (
                 SELECT 1
                 FROM migration_exceptions exceptions
                 WHERE exceptions.workspace_id = NEW.workspace_id
                   AND exceptions.id = NEW.migration_exception_id
                   AND exceptions.status = NEW.next_status
                   AND exceptions.version = NEW.exact_exception_version + 1
                   AND exceptions.resolution_evidence_json = NEW.evidence_json
             ) THEN
                 RAISE EXCEPTION 'exception resolution evidence requires the exact atomic exception status transition';
             END IF;
             IF NOT EXISTS (
                 SELECT 1
                 FROM migration_batch_events events
                 WHERE events.workspace_id = NEW.workspace_id
                   AND events.batch_id = NEW.batch_id
                   AND events.event_type = 'exception_state_change'
                   AND events.metadata ->> 'resolution_id' = NEW.id::text
                   AND events.metadata ->> 'migration_exception_id' = NEW.migration_exception_id::text
             ) THEN
                 RAISE EXCEPTION 'exception resolution evidence requires exact append-only batch event evidence';
             END IF;
             RETURN NULL;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE CONSTRAINT TRIGGER migration_exception_resolutions_require_transition_truth
         AFTER INSERT ON migration_exception_resolutions
         DEFERRABLE INITIALLY DEFERRED
         FOR EACH ROW EXECUTE FUNCTION enforce_migration_exception_resolution_truth_at_commit()"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TRIGGER migration_exception_resolutions_append_only
         BEFORE UPDATE OR DELETE ON migration_exception_resolutions
         FOR EACH ROW EXECUTE FUNCTION enforce_migration_append_only()"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "GRANT SELECT, INSERT ON migration_final_archive_members, migration_cutover_attestations,
         migration_exception_resolutions TO app_runtime"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "REVOKE UPDATE, DELETE ON migration_final_archive_members, migration_cutover_attestations,
         migration_exception_resolutions FROM app_runtime"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "DO $$
         DECLARE
             tbl TEXT;
         BEGIN
             FOREACH tbl IN ARRAY ARRAY[
                 'migration_final_archive_members', 'migration_cutover_attestations', 'migration_exception_resolutions'
             ] LOOP
                 EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', tbl);
                 EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', tbl);
                 EXECUTE format(
                     'CREATE POLICY %I ON %I FOR ALL TO app_runtime USING (workspace_id = current_workspace_id()) WITH CHECK (workspace_id = current_workspace_id())',
                     'tenant_isolation_' || tbl, tbl
                 );
             END LOOP;
         END
         $$"
    )
    .statement()
    .await?;

    Ok(())
}
