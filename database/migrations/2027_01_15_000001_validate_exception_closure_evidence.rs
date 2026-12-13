use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE migration_verification_reports
         ADD COLUMN verification_sequence BIGINT GENERATED ALWAYS AS IDENTITY"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "GRANT USAGE, SELECT ON SEQUENCE migration_verification_reports_verification_sequence_seq TO app_runtime"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION migration_verification_acceptance_scope_shape_is_valid(p_scope JSONB)
         RETURNS BOOLEAN
         LANGUAGE plpgsql
         IMMUTABLE
         AS $$
         BEGIN
             IF jsonb_typeof(p_scope) IS DISTINCT FROM 'object' THEN
                 RETURN FALSE;
             END IF;
             RETURN (
             WITH scope_shape AS (
                 SELECT
                     (SELECT COUNT(*) FROM jsonb_object_keys(p_scope) AS keys(scope_key)
                      WHERE scope_key NOT IN ('scope', 'exception_ids', 'control_total_ids')) = 0 AS known_keys_only,
                     p_scope ? 'scope' AS has_scope,
                     p_scope ->> 'scope' AS scope_value,
                     p_scope ? 'exception_ids' AS has_exception_ids,
                     p_scope ? 'control_total_ids' AS has_control_total_ids,
                     p_scope -> 'exception_ids' AS exception_ids,
                     p_scope -> 'control_total_ids' AS control_total_ids
             ), array_shape AS (
                 SELECT
                     known_keys_only,
                     has_scope,
                     scope_value,
                     has_exception_ids,
                     has_control_total_ids,
                     CASE
                         WHEN jsonb_typeof(exception_ids) IS NULL THEN TRUE
                         WHEN jsonb_typeof(exception_ids) <> 'array' THEN FALSE
                         ELSE NOT EXISTS (
                             SELECT 1
                             FROM jsonb_array_elements(exception_ids) AS elements(value)
                             WHERE jsonb_typeof(elements.value) <> 'string'
                                OR elements.value #>> '{{}}' !~* '^[0-9a-f]{{8}}-[0-9a-f]{{4}}-[0-9a-f]{{4}}-[0-9a-f]{{4}}-[0-9a-f]{{12}}$'
                         )
                     END AS exception_ids_valid,
                     CASE
                         WHEN jsonb_typeof(control_total_ids) IS NULL THEN TRUE
                         WHEN jsonb_typeof(control_total_ids) <> 'array' THEN FALSE
                         ELSE NOT EXISTS (
                             SELECT 1
                             FROM jsonb_array_elements(control_total_ids) AS elements(value)
                             WHERE jsonb_typeof(elements.value) <> 'string'
                                OR elements.value #>> '{{}}' !~* '^[0-9a-f]{{8}}-[0-9a-f]{{4}}-[0-9a-f]{{4}}-[0-9a-f]{{4}}-[0-9a-f]{{12}}$'
                         )
                     END AS control_total_ids_valid,
                     CASE
                         WHEN jsonb_typeof(exception_ids) = 'array' THEN jsonb_array_length(exception_ids)
                         ELSE 0
                     END AS exception_id_count,
                     CASE
                         WHEN jsonb_typeof(control_total_ids) = 'array' THEN jsonb_array_length(control_total_ids)
                         ELSE 0
                     END AS control_total_id_count
                 FROM scope_shape
             )
             SELECT known_keys_only
                AND (
                    (
                        has_scope
                        AND scope_value = 'entire_exact_report'
                        AND NOT has_exception_ids
                        AND NOT has_control_total_ids
                    )
                    OR (
                        NOT has_scope
                        AND exception_ids_valid
                        AND control_total_ids_valid
                        AND exception_id_count + control_total_id_count > 0
                    )
                )
             FROM array_shape
             );
         END;
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION validate_migration_verification_acceptance()
         RETURNS trigger AS $$
         DECLARE
             report_hash TEXT;
             report_result TEXT;
             scoped_exception_id UUID;
             scoped_control_total_id UUID;
             control_report_id UUID;
             control_result TEXT;
         BEGIN
             SELECT report_sha256, overall_result INTO report_hash, report_result
             FROM migration_verification_reports
             WHERE workspace_id = NEW.workspace_id AND id = NEW.verification_report_id;
             IF NOT FOUND OR report_hash <> NEW.report_sha256 THEN
                 RAISE EXCEPTION 'verification acceptance must reference the exact report hash';
             END IF;
             IF report_result <> 'documented_difference' THEN
                 RAISE EXCEPTION 'verification acceptance is valid only for documented differences';
             END IF;
             IF NOT migration_verification_acceptance_scope_shape_is_valid(NEW.acceptance_scope_json) THEN
                 RAISE EXCEPTION 'verification acceptance scope must be the entire exact report or nonempty exact exception/control-total UUID arrays';
             END IF;
             IF NEW.acceptance_scope_json ->> 'scope' IS DISTINCT FROM 'entire_exact_report' THEN
                 IF jsonb_typeof(NEW.acceptance_scope_json -> 'exception_ids') = 'array' THEN
                     FOR scoped_exception_id IN
                         SELECT (elements.value #>> '{{}}')::uuid
                         FROM jsonb_array_elements(NEW.acceptance_scope_json -> 'exception_ids') AS elements(value)
                     LOOP
                         IF NOT EXISTS (
                             SELECT 1
                             FROM migration_exceptions exceptions
                             WHERE exceptions.workspace_id = NEW.workspace_id
                               AND exceptions.id = scoped_exception_id
                               AND exceptions.verification_report_id = NEW.verification_report_id
                         ) THEN
                             RAISE EXCEPTION 'verification acceptance exception scope must reference exceptions in the exact report';
                         END IF;
                     END LOOP;
                 END IF;
                 IF jsonb_typeof(NEW.acceptance_scope_json -> 'control_total_ids') = 'array' THEN
                     FOR scoped_control_total_id IN
                         SELECT (elements.value #>> '{{}}')::uuid
                         FROM jsonb_array_elements(NEW.acceptance_scope_json -> 'control_total_ids') AS elements(value)
                     LOOP
                         SELECT verification_report_id, result INTO control_report_id, control_result
                         FROM migration_control_totals
                         WHERE workspace_id = NEW.workspace_id AND id = scoped_control_total_id;
                         IF NOT FOUND
                            OR control_report_id IS DISTINCT FROM NEW.verification_report_id
                            OR control_result <> 'documented_difference' THEN
                             RAISE EXCEPTION 'verification acceptance control scope must reference documented-difference controls in the exact report';
                         END IF;
                     END LOOP;
                 END IF;
             END IF;
             IF NOT EXISTS (
                 SELECT 1
                 FROM workspace_members members
                 WHERE members.workspace_id = NEW.workspace_id
                   AND members.user_id = NEW.signer_user_id
                   AND members.role = NEW.signer_capability
             ) THEN
                 RAISE EXCEPTION 'verification acceptance signer capability must match workspace membership role';
             END IF;
             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION migration_text_uuid_or_null(p_text TEXT)
         RETURNS UUID
         LANGUAGE plpgsql
         IMMUTABLE
         AS $$
         BEGIN
             IF p_text IS NULL OR p_text !~* '^[0-9a-f]{{8}}-[0-9a-f]{{4}}-[0-9a-f]{{4}}-[0-9a-f]{{4}}-[0-9a-f]{{12}}$' THEN
                 RETURN NULL;
             END IF;
             RETURN p_text::uuid;
         END;
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION migration_exception_acceptance_evidence_is_valid(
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
                   AND migration_reason_code_acceptance_eligible(exceptions.reason_code)
                   AND (
                       EXISTS (
                           SELECT 1
                           FROM migration_parallel_comparison_exceptions links
                           JOIN migration_parallel_run_comparisons comparisons
                             ON comparisons.workspace_id = links.workspace_id
                            AND comparisons.id = links.comparison_id
                           WHERE links.workspace_id = exceptions.workspace_id
                             AND links.migration_exception_id = exceptions.id
                             AND comparisons.drift_classification IN ('source_change', 'target_correction')
                             AND COALESCE((comparisons.canonical_deltas_json -> 'coverage_completeness' -> 'object_families' ->> 'complete')::boolean, FALSE)
                             AND COALESCE((comparisons.canonical_deltas_json -> 'coverage_completeness' -> 'watermark' ->> 'complete')::boolean, FALSE)
                       )
                       OR EXISTS (
                           SELECT 1
                           FROM migration_verification_reports reports
                           WHERE reports.workspace_id = exceptions.workspace_id
                             AND reports.id = exceptions.verification_report_id
                             AND reports.overall_result <> 'unresolved'
                       )
                   )
             )
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION migration_parallel_linked_acceptance_evidence_is_valid(
             p_workspace_id UUID,
             p_exception_id UUID,
             p_parallel_evidence JSONB
         ) RETURNS BOOLEAN
         LANGUAGE plpgsql
         STABLE
         AS $$
         BEGIN
             IF jsonb_typeof(p_parallel_evidence) IS DISTINCT FROM 'array' THEN
                 RETURN FALSE;
             END IF;
             RETURN EXISTS (
                 SELECT 1
                 FROM migration_exceptions exceptions
                 JOIN jsonb_array_elements(p_parallel_evidence) needle
                   ON TRUE
                 JOIN migration_parallel_comparison_exceptions links
                   ON links.workspace_id = exceptions.workspace_id
                  AND links.migration_exception_id = exceptions.id
                  AND links.comparison_id = migration_text_uuid_or_null(needle.value ->> 'comparison_id')
                 JOIN migration_parallel_run_comparisons comparisons
                   ON comparisons.workspace_id = links.workspace_id
                  AND comparisons.id = links.comparison_id
                  AND comparisons.canonical_comparison_sha256 = needle.value ->> 'canonical_comparison_sha256'
                 WHERE exceptions.workspace_id = p_workspace_id
                   AND exceptions.id = p_exception_id
                   AND comparisons.drift_classification IN ('source_change', 'target_correction')
                   AND COALESCE((comparisons.canonical_deltas_json -> 'coverage_completeness' -> 'object_families' ->> 'complete')::boolean, FALSE)
                   AND COALESCE((comparisons.canonical_deltas_json -> 'coverage_completeness' -> 'watermark' ->> 'complete')::boolean, FALSE)
             );
         END;
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION migration_exception_linked_acceptance_evidence_is_valid(
             p_workspace_id UUID,
             p_exception_id UUID,
             p_linked_evidence JSONB
         ) RETURNS BOOLEAN
         LANGUAGE sql
         STABLE
         AS $$
             SELECT EXISTS (
                 SELECT 1
                 FROM migration_exceptions exceptions
                 WHERE exceptions.workspace_id = p_workspace_id
                   AND exceptions.id = p_exception_id
                   AND migration_reason_code_acceptance_eligible(exceptions.reason_code)
                   AND (
                       migration_parallel_linked_acceptance_evidence_is_valid(
                           exceptions.workspace_id,
                           exceptions.id,
                           p_linked_evidence -> 'parallel_comparisons'
                       )
                       OR (
                           jsonb_typeof(p_linked_evidence -> 'verification_report') = 'object'
                           AND EXISTS (
                               SELECT 1
                               FROM migration_verification_reports reports
                               WHERE reports.workspace_id = exceptions.workspace_id
                                 AND reports.id = exceptions.verification_report_id
                                 AND reports.id = migration_text_uuid_or_null(p_linked_evidence -> 'verification_report' ->> 'verification_report_id')
                                 AND reports.report_sha256 = p_linked_evidence -> 'verification_report' ->> 'report_sha256'
                                 AND reports.overall_result <> 'unresolved'
                           )
                       )
                   )
             )
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION migration_jsonb_uuid_array_contains(p_values JSONB, p_needle UUID)
         RETURNS BOOLEAN
         LANGUAGE plpgsql
         IMMUTABLE
         AS $$
         BEGIN
             IF p_needle IS NULL OR jsonb_typeof(p_values) IS DISTINCT FROM 'array' THEN
                 RETURN FALSE;
             END IF;
             RETURN EXISTS (
                 SELECT 1
                 FROM jsonb_array_elements(p_values) AS elements(value)
                 WHERE migration_text_uuid_or_null(elements.value #>> '{{}}') = p_needle
             );
         END;
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION migration_verification_acceptance_covers_exception(
             p_workspace_id UUID,
             p_exception_id UUID,
             p_acceptance_id UUID
         ) RETURNS BOOLEAN
         LANGUAGE sql
         STABLE
         AS $$
             SELECT EXISTS (
                 SELECT 1
                 FROM migration_exceptions exceptions
                 JOIN migration_verification_acceptances acceptances
                   ON acceptances.workspace_id = exceptions.workspace_id
                  AND acceptances.id = p_acceptance_id
                  AND acceptances.verification_report_id = exceptions.verification_report_id
                 WHERE exceptions.workspace_id = p_workspace_id
                   AND exceptions.id = p_exception_id
                   AND migration_verification_acceptance_scope_shape_is_valid(acceptances.acceptance_scope_json)
                   AND (
                       acceptances.acceptance_scope_json ->> 'scope' = 'entire_exact_report'
                       OR migration_jsonb_uuid_array_contains(
                           acceptances.acceptance_scope_json -> 'exception_ids',
                           exceptions.id
                       )
                       OR (
                           exceptions.control_total_id IS NOT NULL
                           AND migration_jsonb_uuid_array_contains(
                               acceptances.acceptance_scope_json -> 'control_total_ids',
                               exceptions.control_total_id
                           )
                           AND EXISTS (
                               SELECT 1
                               FROM migration_control_totals control_totals
                               WHERE control_totals.workspace_id = exceptions.workspace_id
                                 AND control_totals.id = exceptions.control_total_id
                                 AND control_totals.verification_report_id = exceptions.verification_report_id
                                 AND control_totals.result = 'documented_difference'
                           )
                       )
                   )
             )
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION migration_verification_supersession_is_valid(
             p_workspace_id UUID,
             p_exception_id UUID,
             p_resolution_report_id UUID
         ) RETURNS BOOLEAN
         LANGUAGE sql
         STABLE
         AS $$
             WITH exception_context AS (
                 SELECT exceptions.batch_id, exceptions.verification_report_id, exceptions.reason_code,
                        exceptions.object_identity_id, exceptions.migration_object_id
                 FROM migration_exceptions exceptions
                 WHERE exceptions.workspace_id = p_workspace_id AND exceptions.id = p_exception_id
             ), original_report AS (
                 SELECT reports.id, reports.verification_type, reports.verification_sequence
                 FROM exception_context context
                 JOIN migration_verification_reports reports
                   ON reports.workspace_id = p_workspace_id
                  AND reports.id = context.verification_report_id
                  AND reports.batch_id = context.batch_id
             ), resolution_report AS (
                 SELECT reports.id, reports.verification_type, reports.verification_sequence, reports.overall_result
                 FROM exception_context context
                 JOIN migration_verification_reports reports
                   ON reports.workspace_id = p_workspace_id
                  AND reports.id = p_resolution_report_id
                  AND reports.batch_id = context.batch_id
             )
             SELECT EXISTS (
                 SELECT 1
                 FROM exception_context context
                 JOIN original_report original ON true
                 JOIN resolution_report resolution ON true
                 WHERE resolution.id <> original.id
                   AND resolution.verification_type = original.verification_type
                   AND resolution.verification_sequence > original.verification_sequence
                   AND resolution.overall_result <> 'unresolved'
                   AND NOT EXISTS (
                       SELECT 1
                       FROM migration_exceptions resolution_exceptions
                       WHERE resolution_exceptions.workspace_id = p_workspace_id
                         AND resolution_exceptions.verification_report_id = resolution.id
                         AND resolution_exceptions.reason_code = context.reason_code
                         AND resolution_exceptions.object_identity_id IS NOT DISTINCT FROM context.object_identity_id
                         AND resolution_exceptions.migration_object_id IS NOT DISTINCT FROM context.migration_object_id
                   )
             )
         $$"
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
                             )
                       )
                       OR (
                           exceptions.status = 'accepted'
                           AND migration_reason_code_acceptance_eligible(exceptions.reason_code)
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

    Ok(())
}
