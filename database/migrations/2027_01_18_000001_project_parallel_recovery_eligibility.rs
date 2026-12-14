use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE FUNCTION migration_parallel_acceptance_eligibility_projection(
             p_workspace_id UUID,
             p_exception_id UUID,
             p_linked_evidence JSONB
         ) RETURNS JSONB
         LANGUAGE sql
         STABLE
         AS $$
             WITH exception_context AS (
                 SELECT exceptions.reason_code
                 FROM migration_exceptions exceptions
                 WHERE exceptions.workspace_id = p_workspace_id
                   AND exceptions.id = p_exception_id
             ), evaluation AS (
                 SELECT
                     migration_reason_code_acceptance_eligible(exception_context.reason_code) AS reason_eligible,
                     migration_parallel_linked_acceptance_evidence_is_valid(
                         p_workspace_id,
                         p_exception_id,
                         p_linked_evidence -> 'parallel_comparisons'
                     ) AS parallel_evidence_valid,
                     migration_exception_linked_acceptance_evidence_is_valid(
                         p_workspace_id,
                         p_exception_id,
                         p_linked_evidence
                     ) AS eligible,
                     (
                         jsonb_typeof(p_linked_evidence -> 'parallel_comparisons') = 'array'
                         AND jsonb_array_length(p_linked_evidence -> 'parallel_comparisons') > 0
                     ) AS has_parallel_evidence,
                     jsonb_typeof(p_linked_evidence -> 'verification_report') = 'object' AS has_report_evidence,
                     EXISTS (
                         SELECT 1
                         FROM migration_exceptions exceptions
                         JOIN migration_verification_reports reports
                           ON reports.workspace_id = exceptions.workspace_id
                          AND reports.id = exceptions.verification_report_id
                         WHERE exceptions.workspace_id = p_workspace_id
                           AND exceptions.id = p_exception_id
                           AND reports.id = migration_text_uuid_or_null(p_linked_evidence -> 'verification_report' ->> 'verification_report_id')
                           AND reports.report_sha256 = p_linked_evidence -> 'verification_report' ->> 'report_sha256'
                           AND reports.overall_result <> 'unresolved'
                     ) AS report_evidence_valid
                 FROM exception_context
             ), blocking_reasons AS (
                 SELECT reason
                 FROM (
                     SELECT 'exception_reason_not_acceptance_eligible'::text AS reason
                     FROM evaluation
                     WHERE NOT evaluation.eligible AND NOT evaluation.reason_eligible
                     UNION ALL
                     SELECT 'exact_evidence_missing'::text
                     FROM evaluation
                     WHERE NOT evaluation.eligible
                       AND NOT evaluation.has_parallel_evidence
                       AND NOT evaluation.has_report_evidence
                     UNION ALL
                     SELECT 'linked_parallel_evidence_not_exactly_acceptable'::text
                     FROM evaluation
                     WHERE NOT evaluation.eligible
                       AND evaluation.has_parallel_evidence
                       AND NOT evaluation.parallel_evidence_valid
                     UNION ALL
                     SELECT 'verification_report_evidence_not_exactly_acceptable'::text
                     FROM evaluation
                     WHERE NOT evaluation.eligible
                       AND evaluation.has_report_evidence
                       AND NOT evaluation.report_evidence_valid
                 ) reasons
             )
             SELECT jsonb_build_object(
                 'eligible', COALESCE((SELECT eligible FROM evaluation), FALSE),
                 'blocking_reasons', COALESCE((SELECT jsonb_agg(reason ORDER BY reason) FROM blocking_reasons), '[]'::jsonb)
             )
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION migration_parallel_resolution_candidates_projection(
             p_workspace_id UUID,
             p_exception_id UUID
         ) RETURNS JSONB
         LANGUAGE sql
         STABLE
         AS $$
             WITH original_ordered AS (
                 SELECT comparisons.comparison_period_start,
                        comparisons.comparison_period_end,
                        comparisons.currency_code,
                        comparisons.financial_account_id,
                        comparisons.comparison_sequence,
                        row_number() OVER (ORDER BY comparisons.created_at ASC, comparisons.id ASC) AS original_position
                 FROM migration_parallel_comparison_exceptions original_links
                 JOIN migration_parallel_run_comparisons comparisons
                   ON comparisons.workspace_id = original_links.workspace_id
                  AND comparisons.id = original_links.comparison_id
                 WHERE original_links.workspace_id = p_workspace_id
                   AND original_links.migration_exception_id = p_exception_id
             ), original_context AS (
                 SELECT
                     (array_agg(comparison_period_start ORDER BY original_position))[1] AS comparison_period_start,
                     (array_agg(comparison_period_end ORDER BY original_position))[1] AS comparison_period_end,
                     (array_agg(currency_code ORDER BY original_position))[1] AS currency_code,
                     (array_agg(financial_account_id ORDER BY original_position))[1] AS financial_account_id,
                     max(comparison_sequence) AS latest_original_comparison_sequence
                 FROM original_ordered
             ), candidates AS (
                 SELECT exception_context.reason_code AS exception_reason_code,
                        candidates.id,
                        candidates.canonical_comparison_sha256,
                        candidate_ordinals.root_chain_sequence,
                        candidates.comparison_period_start,
                        candidates.comparison_period_end,
                        candidates.currency_code,
                        candidates.financial_account_id,
                        candidates.drift_classification,
                        COALESCE((candidates.canonical_deltas_json -> 'coverage_completeness' -> 'object_families' ->> 'complete')::boolean, FALSE) AS object_families_complete,
                        COALESCE((candidates.canonical_deltas_json -> 'coverage_completeness' -> 'watermark' ->> 'complete')::boolean, FALSE) AS watermark_complete,
                        migration_parallel_resolution_evidence_is_valid(
                            p_workspace_id,
                            p_exception_id,
                            candidates.id,
                            candidates.canonical_comparison_sha256
                        ) AS eligible,
                        COALESCE((
                            SELECT jsonb_agg(reason_code ORDER BY reason_code)
                            FROM (
                                SELECT DISTINCT resolution_exceptions.reason_code
                                FROM migration_parallel_comparison_exceptions candidate_links
                                JOIN migration_exceptions resolution_exceptions
                                  ON resolution_exceptions.workspace_id = candidate_links.workspace_id
                                 AND resolution_exceptions.id = candidate_links.migration_exception_id
                                WHERE candidate_links.workspace_id = candidates.workspace_id
                                  AND candidate_links.comparison_id = candidates.id
                                  AND resolution_exceptions.severity IN ('critical', 'warning')
                                  AND NOT migration_reason_code_acceptance_eligible(resolution_exceptions.reason_code)
                            ) reason_classes
                        ), '[]'::jsonb) AS non_acceptance_eligible_exception_reasons
                 FROM migration_exceptions exception_context
                 JOIN migration_batches exception_batches
                   ON exception_batches.workspace_id = exception_context.workspace_id
                  AND exception_batches.id = exception_context.batch_id
                 CROSS JOIN original_context original
                 JOIN migration_parallel_run_comparisons candidates
                   ON candidates.workspace_id = p_workspace_id
                  AND candidates.root_batch_id = exception_batches.root_batch_id
                 JOIN (
                     SELECT workspace_id, id,
                            row_number() OVER (
                                PARTITION BY workspace_id, root_batch_id
                                ORDER BY comparison_sequence ASC, id ASC
                            ) AS root_chain_sequence
                     FROM migration_parallel_run_comparisons
                 ) candidate_ordinals
                   ON candidate_ordinals.workspace_id = candidates.workspace_id
                  AND candidate_ordinals.id = candidates.id
                 WHERE exception_context.workspace_id = p_workspace_id
                   AND exception_context.id = p_exception_id
                   AND candidates.comparison_sequence > original.latest_original_comparison_sequence
                   AND candidates.comparison_period_start = original.comparison_period_start
                   AND candidates.comparison_period_end = original.comparison_period_end
                   AND candidates.currency_code = original.currency_code
                   AND candidates.financial_account_id IS NOT DISTINCT FROM original.financial_account_id
             ), evaluated_candidates AS (
                 SELECT candidates.*,
                        (NOT candidates.object_families_complete OR NOT candidates.watermark_complete) AS coverage_incomplete,
                        jsonb_array_length(candidates.non_acceptance_eligible_exception_reasons) > 0 AS non_acceptance_eligible_exceptions_present,
                        (
                            (
                                candidates.exception_reason_code IN ('parallel_comparison_unresolved', 'parallel_hash_ordering_instability')
                                AND candidates.drift_classification IN ('unresolved', 'operational_write_drift')
                            )
                            OR (
                                candidates.exception_reason_code NOT IN ('parallel_comparison_unresolved', 'parallel_hash_ordering_instability')
                                AND candidates.drift_classification <> 'none'
                            )
                        ) AS classification_blocked
                 FROM candidates
             )
             SELECT COALESCE(jsonb_agg(
                 jsonb_build_object(
                     'comparison_id', evaluated_candidates.id,
                     'canonical_comparison_sha256', evaluated_candidates.canonical_comparison_sha256,
                     'root_chain_sequence', evaluated_candidates.root_chain_sequence,
                     'comparison_period_start', evaluated_candidates.comparison_period_start,
                     'comparison_period_end', evaluated_candidates.comparison_period_end,
                     'currency_code', evaluated_candidates.currency_code,
                     'financial_account_id', evaluated_candidates.financial_account_id,
                     'drift_classification', evaluated_candidates.drift_classification,
                     'coverage_object_families_complete', evaluated_candidates.object_families_complete,
                     'coverage_watermark_complete', evaluated_candidates.watermark_complete,
                     'non_acceptance_eligible_exception_reasons', evaluated_candidates.non_acceptance_eligible_exception_reasons,
                     'eligible', evaluated_candidates.eligible,
                     'blocking_reasons', (
                         SELECT COALESCE(jsonb_agg(reason ORDER BY reason), '[]'::jsonb)
                         FROM (
                             SELECT 'coverage_incomplete'::text AS reason
                             WHERE NOT evaluated_candidates.eligible AND evaluated_candidates.coverage_incomplete
                             UNION ALL
                             SELECT 'non_acceptance_eligible_exception_present'::text
                             WHERE NOT evaluated_candidates.eligible AND evaluated_candidates.non_acceptance_eligible_exceptions_present
                             UNION ALL
                             SELECT 'resolution_classification_unresolved_or_operational'::text
                             WHERE NOT evaluated_candidates.eligible
                               AND evaluated_candidates.exception_reason_code IN ('parallel_comparison_unresolved', 'parallel_hash_ordering_instability')
                               AND evaluated_candidates.drift_classification IN ('unresolved', 'operational_write_drift')
                             UNION ALL
                             SELECT 'resolution_comparison_not_clean'::text
                             WHERE NOT evaluated_candidates.eligible
                               AND evaluated_candidates.exception_reason_code NOT IN ('parallel_comparison_unresolved', 'parallel_hash_ordering_instability')
                               AND evaluated_candidates.drift_classification <> 'none'
                             UNION ALL
                             SELECT 'exact_resolution_evidence_invalid'::text
                             WHERE NOT evaluated_candidates.eligible
                               AND NOT evaluated_candidates.coverage_incomplete
                               AND NOT evaluated_candidates.non_acceptance_eligible_exceptions_present
                               AND NOT evaluated_candidates.classification_blocked
                         ) reasons
                     )
                 ) ORDER BY evaluated_candidates.root_chain_sequence ASC, evaluated_candidates.id ASC
             ), '[]'::jsonb)
             FROM evaluated_candidates
         $$"
    )
    .statement()
    .await?;

    Ok(())
}
