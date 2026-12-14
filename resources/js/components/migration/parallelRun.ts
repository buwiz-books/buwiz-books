export interface ParallelWorkspaceAuthority {
    current_authoritative_system: string;
    migration_interaction_mode: string;
    parallel_run_write_policy: string | null;
    comparison_epoch: number;
}

import type { ExceptionRecoveryTarget } from '@/components/migration/migrationVerification';

export interface ParallelComparisonSummary {
    id: string;
    delta_batch_id: string;
    operation_scope_key: string;
    comparison_period_start: string;
    comparison_period_end: string;
    currency_code: string;
    financial_account_id: string | null;
    comparison_epoch: number;
    root_chain_sequence: number;
    parallel_run_write_policy: string;
    drift_classification: string;
    journal_count_delta: number | null;
    bank_transaction_count_delta: number | null;
    canonical_comparison_sha256: string;
    coverage_completeness: Record<string, any> | null;
    exception_count: number;
    authoritative_system: string;
    books_system_role: string;
}

export interface ParallelComparisonException extends ExceptionRecoveryTarget {
    created_at: string;
    age_seconds: number;
}

export interface ParallelComparisonDetail {
    id: string;
    root_batch_id: string;
    delta_batch_id: string;
    operation_scope_key: string;
    comparison_period_start: string;
    comparison_period_end: string;
    currency_code: string;
    financial_account_id: string | null;
    root_chain_sequence: number;
    drift_classification: string;
    canonical_comparison_sha256: string;
    canonical_deltas_json: Record<string, any>;
    exceptions: ParallelComparisonException[];
    authoritative_system: string;
    books_system_role: string;
}

export interface CoverageAssessment {
    state: 'complete' | 'incomplete' | 'unknown';
    objectFamiliesComplete: boolean | null;
    watermarkComplete: boolean | null;
    requiredTransactionObjectTypes: string[];
    recognizedObjectTypes: string[];
    missingTransactionObjectTypes: string[];
    memberMetadataPresent: boolean | null;
    memberMetadataComplete: boolean | null;
    declaredMemberCount: number | null;
    invalidCoreSchemaMemberCount: number | null;
    watermarkWindowCount: number | null;
    watermarkGapCount: number | null;
    watermarkOverlapCount: number | null;
    firstWindowStart: string | null;
    latestWindowEnd: string | null;
    evidenceProblemCount: number;
}

function objectValue(value: unknown): Record<string, any> | null {
    return value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, any>) : null;
}

function booleanOrNull(value: unknown): boolean | null {
    return typeof value === 'boolean' ? value : null;
}

function numberOrNull(value: unknown): number | null {
    return typeof value === 'number' && Number.isFinite(value) ? value : null;
}

export function stringList(value: unknown): string[] {
    return Array.isArray(value) ? value.filter((item): item is string => typeof item === 'string') : [];
}

export function coverageAssessment(canonical: Record<string, any> | null | undefined): CoverageAssessment {
    const coverage = objectValue(canonical?.coverage_completeness);
    const objectFamilies = objectValue(coverage?.object_families);
    const watermark = objectValue(coverage?.watermark);
    const drift = objectValue(canonical?.drift);
    const objectFamiliesComplete = booleanOrNull(objectFamilies?.complete);
    const watermarkComplete = booleanOrNull(watermark?.complete);
    const state =
        objectFamiliesComplete === true && watermarkComplete === true
            ? 'complete'
            : objectFamiliesComplete === false || watermarkComplete === false
              ? 'incomplete'
              : 'unknown';
    return {
        state,
        objectFamiliesComplete,
        watermarkComplete,
        requiredTransactionObjectTypes: stringList(objectFamilies?.required_transaction_object_types),
        recognizedObjectTypes: stringList(objectFamilies?.recognized_object_types),
        missingTransactionObjectTypes: stringList(objectFamilies?.missing_transaction_object_types),
        memberMetadataPresent: booleanOrNull(objectFamilies?.member_metadata_present),
        memberMetadataComplete: booleanOrNull(objectFamilies?.member_metadata_complete),
        declaredMemberCount: numberOrNull(objectFamilies?.declared_member_count),
        invalidCoreSchemaMemberCount: numberOrNull(objectFamilies?.invalid_core_schema_member_count),
        watermarkWindowCount: numberOrNull(watermark?.window_count),
        watermarkGapCount: numberOrNull(watermark?.gap_count),
        watermarkOverlapCount: numberOrNull(watermark?.overlap_count),
        firstWindowStart: typeof watermark?.first_window_start === 'string' ? watermark.first_window_start : null,
        latestWindowEnd: typeof watermark?.latest_window_end === 'string' ? watermark.latest_window_end : null,
        evidenceProblemCount: Array.isArray(drift?.oracle_or_evidence_problems)
            ? drift.oracle_or_evidence_problems.length
            : 0,
    };
}

export type EffectiveDriftState =
    | 'none'
    | 'source_change'
    | 'target_correction'
    | 'unresolved'
    | 'operational_write_drift'
    | 'coverage_incomplete'
    | 'coverage_unknown'
    | 'unknown';

export function effectiveDriftState(
    classification: string | null | undefined,
    canonical: Record<string, any> | null | undefined,
): EffectiveDriftState {
    const coverage = coverageAssessment(canonical);
    if (classification === 'none' && coverage.state === 'incomplete') return 'coverage_incomplete';
    if (classification === 'none' && coverage.state === 'unknown') return 'coverage_unknown';
    if (
        classification === 'none' ||
        classification === 'source_change' ||
        classification === 'target_correction' ||
        classification === 'unresolved' ||
        classification === 'operational_write_drift'
    ) {
        return classification;
    }
    return 'unknown';
}

export function driftLabel(state: EffectiveDriftState): string {
    switch (state) {
        case 'none':
            return 'No drift proven';
        case 'source_change':
            return 'QuickBooks source change';
        case 'target_correction':
            return 'Books target correction';
        case 'unresolved':
            return 'Unresolved comparison evidence';
        case 'operational_write_drift':
            return 'Operational write incident';
        case 'coverage_incomplete':
            return 'Coverage incomplete — unresolved';
        case 'coverage_unknown':
            return 'Coverage unknown — unresolved';
        default:
            return 'Unknown drift evidence';
    }
}

export function driftDescription(state: EffectiveDriftState): string {
    switch (state) {
        case 'none':
            return 'The immutable comparison reports exact zero drift only after required coverage evidence is complete.';
        case 'source_change':
            return 'QuickBooks-authoritative row/control evidence changed; this is source drift, not a Books write-back workflow.';
        case 'target_correction':
            return 'Differences are associated with explicit corrective-remediation evidence in the migration chain.';
        case 'unresolved':
            return 'Input or oracle evidence is incomplete, so the comparison cannot be treated as clean.';
        case 'operational_write_drift':
            return 'Operational writes or unauthorized target mutation were detected during hard read-only shadow mode; treat as an incident.';
        case 'coverage_incomplete':
            return 'Coverage evidence is incomplete, so a none classification cannot be shown as a clean state.';
        case 'coverage_unknown':
            return 'Coverage evidence is unavailable in the loaded report, so drift remains unresolved rather than none.';
        default:
            return 'The report does not provide a recognized drift classification.';
    }
}

export function parallelAuthorityActive(authority: ParallelWorkspaceAuthority | null | undefined): boolean {
    return (
        authority?.current_authoritative_system === 'quickbooks_online' &&
        authority.migration_interaction_mode === 'quickbooks_authoritative_shadow' &&
        authority.parallel_run_write_policy === 'hard_read_only'
    );
}

export function parallelAuthorityPostFlip(authority: ParallelWorkspaceAuthority | null | undefined): boolean {
    return (
        authority?.current_authoritative_system === 'books' &&
        authority.migration_interaction_mode === 'books_authoritative'
    );
}

export function exactCountDelta(value: number | null | undefined): string {
    return value === null || value === undefined ? 'Not evaluable' : String(value);
}

export interface DecimalControlSummary {
    expected: string;
    actual: string;
    delta: string;
    result: string;
}

export function decimalControlSummary(value: unknown): DecimalControlSummary | null {
    const control = objectValue(value);
    if (!control) return null;
    return {
        expected: typeof control.expected === 'string' ? control.expected : 'Unavailable',
        actual: typeof control.actual === 'string' ? control.actual : 'Unavailable',
        delta: typeof control.delta === 'string' ? control.delta : 'Unavailable',
        result: typeof control.result === 'string' ? control.result : 'unresolved',
    };
}

export interface AgingSummary {
    openCount: number | null;
    acknowledgedCount: number | null;
    oldestOpenCreatedAt: string | null;
    agingBasis: string | null;
}

export function agingSummary(canonical: Record<string, any> | null | undefined): AgingSummary {
    const aging = objectValue(canonical?.unresolved_exception_aging);
    return {
        openCount: numberOrNull(aging?.open_count),
        acknowledgedCount: numberOrNull(aging?.acknowledged_count),
        oldestOpenCreatedAt: typeof aging?.oldest_open_created_at === 'string' ? aging.oldest_open_created_at : null,
        agingBasis: typeof aging?.basis === 'string' ? aging.basis : null,
    };
}

export interface RowHashSummary {
    unchangedCount: number | null;
    missingCount: number | null;
    newCount: number | null;
    orderingInstability: boolean | null;
    missingRowsAutoRemoved: boolean | null;
    changedObjectsSemantics: string | null;
}

export function rowHashSummary(canonical: Record<string, any> | null | undefined): RowHashSummary {
    const rows = objectValue(canonical?.row_hash_evidence);
    return {
        unchangedCount: numberOrNull(rows?.unchanged_count),
        missingCount: numberOrNull(rows?.missing_count),
        newCount: numberOrNull(rows?.new_count),
        orderingInstability: booleanOrNull(rows?.ordering_instability),
        missingRowsAutoRemoved: booleanOrNull(rows?.missing_rows_auto_removed),
        changedObjectsSemantics:
            typeof rows?.changed_objects_semantics === 'string' ? rows.changed_objects_semantics : null,
    };
}
