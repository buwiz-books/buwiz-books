use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE FUNCTION migration_jsonb_positive_integer_or_null(p_value JSONB)
         RETURNS BIGINT
         LANGUAGE plpgsql
         IMMUTABLE
         AS $$
         DECLARE
             text_value TEXT;
         BEGIN
             IF jsonb_typeof(p_value) IS DISTINCT FROM 'number' THEN
                 RETURN NULL;
             END IF;
             text_value := p_value::text;
             IF text_value !~ '^[0-9]+$' THEN
                 RETURN NULL;
             END IF;
             IF text_value::bigint <= 0 THEN
                 RETURN NULL;
             END IF;
             RETURN text_value::bigint;
         EXCEPTION
             WHEN others THEN RETURN NULL;
         END;
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION migration_verification_summary_operation_identity_is_malformed(p_summary_json JSONB)
         RETURNS BOOLEAN
         LANGUAGE sql
         IMMUTABLE
         AS $$
             SELECT COALESCE((p_summary_json ? 'operation_id'), FALSE)
                    AND migration_text_uuid_or_null(p_summary_json ->> 'operation_id') IS NULL
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION migration_verification_summary_attempt_count_is_malformed(p_summary_json JSONB)
         RETURNS BOOLEAN
         LANGUAGE sql
         IMMUTABLE
         AS $$
             SELECT COALESCE((p_summary_json ? 'attempt_count'), FALSE)
                    AND migration_jsonb_positive_integer_or_null(p_summary_json -> 'attempt_count') IS NULL
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION migration_reason_code_verification_control_acceptance_eligible(p_reason_code TEXT)
         RETURNS BOOLEAN
         LANGUAGE sql
         IMMUTABLE
         AS $$
             SELECT p_reason_code IN (
                 'journal_count_mismatch',
                 'journal_sum_mismatch',
                 'journal_exchange_rate_mismatch',
                 'trial_balance_account_mismatch',
                 'trial_balance_account_currency_mismatch',
                 'statement_total_mismatch',
                 'bank_transaction_count_mismatch',
                 'bank_transaction_amount_mismatch',
                 'cash_bank_closing_balance_mismatch',
                 'cash_bank_opening_balance_mismatch',
                 'tax_summary_mismatch',
                 'final_archive_hash_set_mismatch'
             )
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION migration_exception_control_shape_matches(
             p_reason_code TEXT,
             p_report_kind TEXT,
             p_subject_type TEXT,
             p_subject_key TEXT,
             p_measure TEXT
         ) RETURNS BOOLEAN
         LANGUAGE sql
         IMMUTABLE
         AS $$
             SELECT CASE p_reason_code
                 WHEN 'journal_count_mismatch' THEN
                     p_report_kind = 'journal_count' AND p_subject_type = 'batch' AND p_subject_key = 'batch' AND p_measure = 'count'
                 WHEN 'journal_sum_mismatch' THEN
                     p_report_kind = 'journal_count' AND p_subject_type = 'batch' AND p_subject_key = 'batch' AND p_measure IN ('debit_total', 'credit_total')
                 WHEN 'journal_exchange_rate_mismatch' THEN
                     p_report_kind = 'journal_count' AND p_subject_type = 'journal_group' AND p_measure = 'exchange_rate'
                 WHEN 'trial_balance_account_mismatch' THEN
                     p_report_kind = 'trial_balance' AND p_subject_type = 'account' AND position(':' in p_subject_key) = 0 AND p_measure = 'net_debit'
                 WHEN 'trial_balance_account_currency_mismatch' THEN
                     p_report_kind = 'trial_balance' AND p_subject_type = 'account' AND position(':' in p_subject_key) > 0 AND p_measure = 'net_debit'
                 WHEN 'statement_total_mismatch' THEN
                     p_report_kind IN ('balance_sheet', 'profit_and_loss') AND p_subject_type = 'report_total' AND p_measure = 'value'
                 WHEN 'bank_transaction_count_mismatch' THEN
                     p_report_kind = 'bank_transaction_count' AND p_subject_type = 'financial_account' AND p_measure = 'count'
                 WHEN 'bank_transaction_amount_mismatch' THEN
                     p_report_kind = 'bank_transaction_count' AND p_subject_type = 'financial_account' AND p_measure IN ('inflow_total', 'outflow_total')
                 WHEN 'cash_bank_closing_balance_mismatch' THEN
                     p_report_kind = 'cash_bank_balance' AND p_subject_type = 'financial_account' AND p_measure = 'closing_balance'
                 WHEN 'cash_bank_opening_balance_mismatch' THEN
                     p_report_kind = 'cash_bank_balance' AND p_subject_type = 'financial_account' AND p_measure = 'opening_balance'
                 WHEN 'tax_summary_mismatch' THEN
                     p_report_kind = 'tax_summary' AND p_subject_type = 'tax_code' AND p_measure = 'tax_amount'
                 WHEN 'final_archive_hash_set_mismatch' THEN
                     p_report_kind = 'custom_control' AND p_subject_type = 'batch'
                     AND p_subject_key = 'terminal_archive_hash_comparison' AND p_measure = 'value'
                 ELSE FALSE
             END
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION migration_exception_verification_acceptance_evidence_is_capable(
             p_workspace_id UUID,
             p_exception_id UUID
         ) RETURNS BOOLEAN
         LANGUAGE sql
         STABLE
         AS $$
             SELECT EXISTS (
                 SELECT 1
                 FROM migration_exceptions exceptions
                 JOIN migration_verification_reports reports
                   ON reports.workspace_id = exceptions.workspace_id
                  AND reports.id = exceptions.verification_report_id
                  AND reports.batch_id = exceptions.batch_id
                 JOIN migration_control_totals control_totals
                   ON control_totals.workspace_id = exceptions.workspace_id
                  AND control_totals.id = exceptions.control_total_id
                  AND control_totals.batch_id = reports.batch_id
                  AND control_totals.verification_report_id = reports.id
                 WHERE exceptions.workspace_id = p_workspace_id
                   AND exceptions.id = p_exception_id
                   AND migration_reason_code_acceptance_eligible(exceptions.reason_code)
                   AND migration_reason_code_verification_control_acceptance_eligible(exceptions.reason_code)
                   AND exceptions.control_total_id IS NOT NULL
                   AND reports.overall_result IN ('documented_difference', 'failed')
                   AND control_totals.result = 'documented_difference'
                   AND migration_exception_control_shape_matches(
                       exceptions.reason_code,
                       control_totals.report_kind,
                       control_totals.subject_type,
                       control_totals.subject_key,
                       control_totals.measure
                   )
             )
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION migration_exception_acceptance_evidence_is_valid(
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
                       OR migration_exception_verification_acceptance_evidence_is_capable(
                           exceptions.workspace_id,
                           exceptions.id
                       )
                   )
             )
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION migration_exception_linked_acceptance_evidence_is_valid(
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
                           AND migration_exception_verification_acceptance_evidence_is_capable(
                               exceptions.workspace_id,
                               exceptions.id
                           )
                           AND EXISTS (
                               SELECT 1
                               FROM migration_verification_reports reports
                               WHERE reports.workspace_id = exceptions.workspace_id
                                 AND reports.id = exceptions.verification_report_id
                                 AND reports.id = migration_text_uuid_or_null(p_linked_evidence -> 'verification_report' ->> 'verification_report_id')
                                 AND reports.report_sha256 = p_linked_evidence -> 'verification_report' ->> 'report_sha256'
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
        "CREATE FUNCTION migration_verification_report_causally_postdates(
             p_workspace_id UUID,
             p_original_report_id UUID,
             p_resolution_report_id UUID
         ) RETURNS BOOLEAN
         LANGUAGE sql
         STABLE
         AS $$
             WITH RECURSIVE normalized AS (
                 SELECT reports.id, reports.batch_id, reports.verification_type, reports.operation_id,
                        migration_text_uuid_or_null(reports.summary_json ->> 'operation_id') AS summary_operation_id,
                        migration_jsonb_positive_integer_or_null(reports.summary_json -> 'attempt_count') AS attempt_count,
                        migration_verification_summary_operation_identity_is_malformed(reports.summary_json) AS operation_identity_malformed,
                        migration_verification_summary_attempt_count_is_malformed(reports.summary_json) AS attempt_count_malformed,
                        reports.remediates_verification_report_id,
                        CASE
                            WHEN reports.operation_id IS NOT NULL
                              AND migration_text_uuid_or_null(reports.summary_json ->> 'operation_id') IS NOT NULL
                              AND reports.operation_id <> migration_text_uuid_or_null(reports.summary_json ->> 'operation_id')
                            THEN TRUE ELSE FALSE
                        END AS operation_identity_conflict,
                        COALESCE(reports.operation_id, migration_text_uuid_or_null(reports.summary_json ->> 'operation_id')) AS canonical_operation_id
                 FROM migration_verification_reports reports
                 WHERE reports.workspace_id = p_workspace_id
                   AND reports.id IN (p_original_report_id, p_resolution_report_id)
             ), remediation_chain(id) AS (
                 SELECT p_original_report_id
                 UNION
                 SELECT reports.id
                 FROM migration_verification_reports reports
                 JOIN remediation_chain chain
                   ON reports.remediates_verification_report_id = chain.id
                   OR EXISTS (
                       SELECT 1
                       FROM migration_batches corrective
                       JOIN migration_operations operations
                         ON operations.workspace_id = reports.workspace_id
                        AND operations.batch_id = reports.batch_id
                        AND operations.id = COALESCE(
                            reports.operation_id,
                            migration_text_uuid_or_null(reports.summary_json ->> 'operation_id')
                        )
                       WHERE corrective.workspace_id = reports.workspace_id
                         AND corrective.parent_batch_id = reports.batch_id
                         AND corrective.batch_kind = 'corrective_remediation'
                         AND corrective.status = 'verified'
                         AND corrective.batch_config_json ->> 'remediates_verification_report_id' = chain.id::text
                         AND operations.operation_type = 'verify_post_commit'
                         AND operations.operation_key = 'verify-post-commit-remediation-' || corrective.id::text
                   )
                 WHERE reports.workspace_id = p_workspace_id
                   AND NOT migration_verification_summary_operation_identity_is_malformed(reports.summary_json)
                   AND NOT migration_verification_summary_attempt_count_is_malformed(reports.summary_json)
                   AND NOT (
                       reports.operation_id IS NOT NULL
                       AND migration_text_uuid_or_null(reports.summary_json ->> 'operation_id') IS NOT NULL
                       AND reports.operation_id <> migration_text_uuid_or_null(reports.summary_json ->> 'operation_id')
                   )
             ), original_report AS (
                 SELECT * FROM normalized WHERE id = p_original_report_id
             ), resolution_report AS (
                 SELECT * FROM normalized WHERE id = p_resolution_report_id
             )
             SELECT EXISTS (
                 SELECT 1
                 FROM original_report original
                 JOIN resolution_report resolution ON TRUE
                 WHERE original.batch_id = resolution.batch_id
                   AND original.verification_type = resolution.verification_type
                   AND NOT original.operation_identity_conflict
                   AND NOT resolution.operation_identity_conflict
                   AND NOT original.operation_identity_malformed
                   AND NOT resolution.operation_identity_malformed
                   AND NOT original.attempt_count_malformed
                   AND NOT resolution.attempt_count_malformed
                   AND (
                       resolution.id IN (SELECT id FROM remediation_chain)
                       OR (
                           original.attempt_count IS NOT NULL
                           AND resolution.attempt_count IS NOT NULL
                           AND resolution.attempt_count > original.attempt_count
                           AND original.canonical_operation_id IS NOT NULL
                           AND original.canonical_operation_id = resolution.canonical_operation_id
                           AND EXISTS (
                               SELECT 1
                               FROM migration_operations operations
                               WHERE operations.workspace_id = p_workspace_id
                                 AND operations.batch_id = original.batch_id
                                 AND operations.id = original.canonical_operation_id
                                 AND operations.attempt_count >= resolution.attempt_count
                                 AND operations.operation_type = CASE original.verification_type
                                     WHEN 'pre_commit_validation' THEN 'validate_pre_commit'
                                     WHEN 'post_commit_verification' THEN 'verify_post_commit'
                                     WHEN 'final_cutover_verification' THEN 'verify_final_cutover'
                                     ELSE operations.operation_type
                                 END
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
        "CREATE OR REPLACE FUNCTION migration_verification_supersession_is_valid(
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
                 SELECT reports.id, reports.verification_type
                 FROM exception_context context
                 JOIN migration_verification_reports reports
                   ON reports.workspace_id = p_workspace_id
                  AND reports.id = context.verification_report_id
                  AND reports.batch_id = context.batch_id
             ), resolution_report AS (
                 SELECT reports.id, reports.verification_type, reports.overall_result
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
                   AND migration_verification_report_causally_postdates(
                       p_workspace_id,
                       original.id,
                       resolution.id
                   )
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

    db::query!(
        tx,
        "CREATE FUNCTION migration_verification_report_topology_order()
         RETURNS TABLE(id UUID, sequence BIGINT)
         LANGUAGE sql
         STABLE
         AS $$
             WITH normalized AS (
                 SELECT reports.id, reports.batch_id, reports.verification_type, reports.created_at,
                        migration_jsonb_positive_integer_or_null(reports.summary_json -> 'attempt_count') AS attempt_count,
                        CASE
                            WHEN migration_verification_summary_operation_identity_is_malformed(reports.summary_json)
                              OR migration_verification_summary_attempt_count_is_malformed(reports.summary_json)
                              OR (
                                  reports.operation_id IS NOT NULL
                                  AND migration_text_uuid_or_null(reports.summary_json ->> 'operation_id') IS NOT NULL
                                  AND reports.operation_id <> migration_text_uuid_or_null(reports.summary_json ->> 'operation_id')
                              )
                            THEN reports.id
                            ELSE COALESCE(
                                reports.operation_id,
                                migration_text_uuid_or_null(reports.summary_json ->> 'operation_id'),
                                '00000000-0000-0000-0000-000000000000'::uuid
                            )
                        END AS topology_operation_id
                 FROM migration_verification_reports reports
             )
             SELECT normalized.id, row_number() OVER (
                 ORDER BY normalized.batch_id, normalized.verification_type, normalized.topology_operation_id,
                          COALESCE(normalized.attempt_count, 9223372036854775807), normalized.created_at, normalized.id
             ) AS sequence
             FROM normalized
         $$"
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
        "UPDATE migration_verification_reports reports
         SET verification_sequence = -ordered.sequence
         FROM migration_verification_report_topology_order() ordered
         WHERE reports.id = ordered.id"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "UPDATE migration_verification_reports reports
         SET verification_sequence = ordered.sequence
         FROM migration_verification_report_topology_order() ordered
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

    Ok(())
}
