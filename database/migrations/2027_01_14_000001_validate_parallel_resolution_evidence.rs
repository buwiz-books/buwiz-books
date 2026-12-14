use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE FUNCTION migration_reason_code_acceptance_eligible(p_reason_code TEXT)
         RETURNS BOOLEAN
         LANGUAGE sql
         IMMUTABLE
         AS $$
             SELECT p_reason_code IN (
                 'parallel_hash_rows_missing',
                 'parallel_hash_rows_new',
                 'parallel_target_correction_drift',
                 'parallel_control_total_drift',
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
        "CREATE FUNCTION migration_parallel_resolution_evidence_is_valid(
             p_workspace_id UUID,
             p_exception_id UUID,
             p_comparison_id UUID,
             p_canonical_hash TEXT
         ) RETURNS BOOLEAN
         LANGUAGE sql
         STABLE
         AS $$
             WITH exception_context AS (
                 SELECT exceptions.batch_id, exceptions.reason_code, batches.root_batch_id
                 FROM migration_exceptions exceptions
                 JOIN migration_batches batches
                   ON batches.workspace_id = exceptions.workspace_id AND batches.id = exceptions.batch_id
                 WHERE exceptions.workspace_id = p_workspace_id AND exceptions.id = p_exception_id
             ), resolution AS (
                 SELECT comparisons.id, comparisons.comparison_sequence, comparisons.drift_classification,
                        comparisons.canonical_deltas_json, comparisons.comparison_period_start,
                        comparisons.comparison_period_end, comparisons.currency_code, comparisons.financial_account_id
                 FROM exception_context context
                 JOIN migration_parallel_run_comparisons comparisons
                   ON comparisons.workspace_id = p_workspace_id
                  AND comparisons.root_batch_id = context.root_batch_id
                  AND comparisons.id = p_comparison_id
                  AND comparisons.canonical_comparison_sha256 = p_canonical_hash
             ), original_ordered AS (
                 SELECT comparisons.comparison_period_start, comparisons.comparison_period_end,
                        comparisons.currency_code, comparisons.financial_account_id, comparisons.comparison_sequence,
                        row_number() OVER (ORDER BY comparisons.created_at ASC, comparisons.id ASC) AS original_position
                 FROM migration_parallel_comparison_exceptions links
                 JOIN migration_parallel_run_comparisons comparisons
                   ON comparisons.workspace_id = links.workspace_id AND comparisons.id = links.comparison_id
                 WHERE links.workspace_id = p_workspace_id AND links.migration_exception_id = p_exception_id
             ), original AS (
                 SELECT max(comparison_sequence) AS comparison_sequence,
                        max(comparison_period_start) FILTER (WHERE original_position = 1) AS comparison_period_start,
                        max(comparison_period_end) FILTER (WHERE original_position = 1) AS comparison_period_end,
                        max(currency_code) FILTER (WHERE original_position = 1) AS currency_code,
                        (array_agg(financial_account_id) FILTER (WHERE original_position = 1))[1] AS financial_account_id
                 FROM original_ordered
             )
             SELECT EXISTS (
                 SELECT 1
                 FROM exception_context context
                 JOIN resolution resolution_comparison ON true
                 JOIN original original_comparison ON true
                 WHERE NOT EXISTS (
                     SELECT 1 FROM migration_parallel_comparison_exceptions original_links
                     WHERE original_links.workspace_id = p_workspace_id
                       AND original_links.migration_exception_id = p_exception_id
                       AND original_links.comparison_id = resolution_comparison.id
                 )
                   AND original_comparison.comparison_sequence IS NOT NULL
                   AND resolution_comparison.comparison_sequence > original_comparison.comparison_sequence
                   AND resolution_comparison.comparison_period_start = original_comparison.comparison_period_start
                   AND resolution_comparison.comparison_period_end = original_comparison.comparison_period_end
                   AND resolution_comparison.currency_code = original_comparison.currency_code
                   AND resolution_comparison.financial_account_id IS NOT DISTINCT FROM original_comparison.financial_account_id
                   AND COALESCE((resolution_comparison.canonical_deltas_json -> 'coverage_completeness' -> 'object_families' ->> 'complete')::boolean, FALSE)
                   AND COALESCE((resolution_comparison.canonical_deltas_json -> 'coverage_completeness' -> 'watermark' ->> 'complete')::boolean, FALSE)
                   AND NOT EXISTS (
                       SELECT 1
                       FROM migration_parallel_comparison_exceptions resolution_links
                       JOIN migration_exceptions resolution_exceptions
                         ON resolution_exceptions.workspace_id = resolution_links.workspace_id
                        AND resolution_exceptions.id = resolution_links.migration_exception_id
                       WHERE resolution_links.workspace_id = p_workspace_id
                         AND resolution_links.comparison_id = resolution_comparison.id
                         AND resolution_exceptions.severity IN ('critical', 'warning')
                         AND NOT migration_reason_code_acceptance_eligible(resolution_exceptions.reason_code)
                   )
                   AND (
                       (
                           context.reason_code IN ('parallel_comparison_unresolved', 'parallel_hash_ordering_instability')
                           AND resolution_comparison.drift_classification NOT IN ('unresolved', 'operational_write_drift')
                       )
                       OR (
                           context.reason_code NOT IN ('parallel_comparison_unresolved', 'parallel_hash_ordering_instability')
                           AND resolution_comparison.drift_classification = 'none'
                       )
                   )
             )
         $$"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE FUNCTION migration_exception_closure_is_valid(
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
                                 (exceptions.status = 'accepted' AND migration_reason_code_acceptance_eligible(exceptions.reason_code))
                                 OR (
                                     exceptions.status = 'resolved'
                                     AND migration_parallel_resolution_postdates_drift(
                                         exceptions.workspace_id,
                                         exceptions.id,
                                         resolutions.evidence_json -> 'validated_resolution_evidence'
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
                                 AND acceptances.id = (exceptions.resolution_evidence_json ->> 'acceptance_id')::uuid
                                 AND acceptances.verification_report_id = exceptions.verification_report_id
                                 AND acceptances.verification_report_id = (exceptions.resolution_evidence_json ->> 'verification_report_id')::uuid
                                 AND acceptances.report_sha256 = reports.report_sha256
                                 AND reports.report_sha256 = exceptions.resolution_evidence_json ->> 'report_sha256'
                           )
                       )
                       OR (
                           exceptions.status = 'resolved'
                           AND exceptions.resolution_evidence_json ->> 'resolution' = 'superseded_verification_passed_or_no_longer_raises_this_exception'
                           AND EXISTS (
                               SELECT 1
                               FROM migration_verification_reports reports
                               JOIN migration_verification_reports original_reports
                                 ON original_reports.workspace_id = reports.workspace_id
                                AND original_reports.id = exceptions.verification_report_id
                                AND original_reports.verification_type = reports.verification_type
                               WHERE reports.workspace_id = exceptions.workspace_id
                                 AND reports.id = (exceptions.resolution_evidence_json ->> 'resolution_verification_report_id')::uuid
                                 AND reports.batch_id = exceptions.batch_id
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
             linked_ok BOOLEAN := FALSE;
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
