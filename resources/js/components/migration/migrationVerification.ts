export interface MigrationCorrectiveChild {
    id: string;
    status: string;
    remediates_verification_report_id: string | null;
    created_at: string;
}

export interface MigrationBatchEvent {
    id: string;
    event_type: string;
    previous_status: string | null;
    next_status: string | null;
    previous_terminal_chain_effect: string | null;
    next_terminal_chain_effect: string | null;
    verification_report_id: string | null;
    reason: string | null;
    metadata: Record<string, unknown>;
    actor_type: string;
    actor_user_id: number | null;
    batch_version: number;
    created_at: string;
}

export interface VerificationReportSummary {
    id: string;
    batch_id: string;
    operation_id: string | null;
    verification_type: string;
    overall_result: string;
    critical_count: number;
    blocking_count: number;
    report_sha256: string;
}

export interface VerificationControlTotal {
    id: string;
    report_kind: string;
    subject_type: string;
    subject_key: string;
    measure: string;
    period_start: string | null;
    period_end: string | null;
    currency_code: string | null;
    accounting_basis: string | null;
    expected_value: string | number | null;
    actual_value: string | number | null;
    delta_value: string | number | null;
    expected_count: number | null;
    actual_count: number | null;
    count_delta: number | null;
    canonical_comparison_sha256: string;
    tolerance_policy: Record<string, unknown>;
    result: string;
}

export interface VerificationLinkedComparison {
    comparison_id: string;
    canonical_comparison_sha256: string;
    root_chain_sequence: number;
    comparison_period_start: string;
    comparison_period_end: string;
    currency_code: string;
    financial_account_id: string | null;
    drift_classification: string;
    coverage_object_families_complete?: boolean;
    coverage_watermark_complete?: boolean;
    acceptance_evidence_eligible?: boolean;
}

export interface VerificationLinkedExactEvidence {
    parallel_comparisons: VerificationLinkedComparison[];
    verification_report: {
        verification_report_id: string;
        report_sha256: string;
        overall_result?: string;
    } | null;
}

export interface ExceptionAcceptanceEligibility {
    eligible: boolean;
    blocking_reasons: string[];
}

export interface ExceptionResolutionCandidate {
    comparison_id: string;
    canonical_comparison_sha256: string;
    root_chain_sequence: number;
    comparison_period_start: string;
    comparison_period_end: string;
    currency_code: string;
    financial_account_id: string | null;
    drift_classification: string;
    coverage_object_families_complete: boolean;
    coverage_watermark_complete: boolean;
    non_acceptance_eligible_exception_reasons: string[];
    eligible: boolean;
    blocking_reasons: string[];
}

export interface ExceptionRecoveryTarget {
    id: string;
    batch_id: string;
    root_batch_id: string;
    verification_report_id: string | null;
    verification_report_sha256: string | null;
    version: number;
    resolution_evidence: Record<string, unknown> | null;
    closure_valid?: boolean;
    linked_exact_evidence: VerificationLinkedExactEvidence;
    acceptance_eligibility?: ExceptionAcceptanceEligibility | null;
    resolution_candidates?: ExceptionResolutionCandidate[] | null;
    object_identity_id: string | null;
    migration_object_id: string | null;
    severity: string;
    reason_code: string;
    status: string;
    owner_explanation: string;
}

export interface VerificationException extends ExceptionRecoveryTarget {
    verification_report_id: string;
    verification_report_sha256: string;
    control_total_id: string | null;
    object_source_type: string | null;
    object_source_identity_key: string | null;
    object_identity_basis: string | null;
    object_journal_group_key: string | null;
}

export interface VerificationAcceptance {
    id: string;
    acceptance_scope: Record<string, unknown>;
    reason: string;
    corrective_fallback_expectation: string | null;
    signer_user_id: number;
    signer_capability: string;
}

export interface CorrectiveRemediationEligibility {
    create_allowed: boolean;
    recovery_required: boolean;
}

export function correctiveRemediationCreationEnabled(
    remediationReport: boolean,
    eligibility: CorrectiveRemediationEligibility | null | undefined,
    canManage: boolean,
    detailLoading: boolean,
    detailLoaded: boolean,
): boolean {
    return Boolean(remediationReport && eligibility?.create_allowed && canManage && !detailLoading && detailLoaded);
}

export function correctiveSelectionsForReport(selected: ReadonlySet<string>, candidates: readonly string[]): string[] {
    const valid = new Set(candidates);
    return [...selected].filter((value) => valid.has(value)).sort();
}

export interface CorrectiveDecisionSelectionScope {
    parent_batch_id: string;
    report_id: string;
}

export type CorrectiveDecisionSelectionMap = Record<string, CorrectiveDecisionSelectionScope>;

export function correctiveDecisionIsCurrentCandidate(
    mapping: { status: string; mapping_version: number },
    decision: {
        mapping_version: number;
        decision_type: string;
        target_diff_json: Record<string, unknown> | null | undefined;
    },
    parentBatchId: string,
    reportId: string,
): boolean {
    return (
        mapping.status === 'approved' &&
        decision.mapping_version === mapping.mapping_version &&
        ['create_new', 'reuse_existing'].includes(decision.decision_type) &&
        correctiveDecisionMatches(decision.target_diff_json, parentBatchId, reportId)
    );
}

export function correctiveDecisionSelectionsForReport(
    selections: CorrectiveDecisionSelectionMap,
    parentBatchId: string,
    reportId: string | null,
    loadedDecisionEligibility?: ReadonlyMap<string, boolean>,
): string[] {
    if (!reportId) return [];
    return Object.entries(selections)
        .filter(
            ([decisionId, scope]) =>
                scope.parent_batch_id === parentBatchId &&
                scope.report_id === reportId &&
                loadedDecisionEligibility?.get(decisionId) !== false,
        )
        .map(([decisionId]) => decisionId)
        .sort();
}

export interface VerificationReportDetail {
    report: VerificationReportSummary & {
        input_snapshot_id: string | null;
        verifier_version: string;
        rules_version: string;
        summary: Record<string, unknown>;
    };
    corrective_remediation_eligibility: CorrectiveRemediationEligibility;
    control_totals: VerificationControlTotal[];
    exceptions: VerificationException[];
    acceptances: VerificationAcceptance[];
}

export interface MigrationOperationEvidence {
    id: string;
    operation_key: string;
    operation_type: string;
    status: string;
    attempt_count: number;
    failure_reason: string | null;
    request_sha256: string;
    result_sha256: string | null;
    created_at: string;
    updated_at: string;
}

export interface MigrationTargetLinkEvidence {
    id: string;
    object_identity_id: string;
    migration_object_id: string;
    link_kind: string;
    target_type: string;
    link_role: string;
    link_version: number;
    supersedes_link_id: string | null;
    journal_header_id: string | null;
    ingestion_item_id: string | null;
    migration_exception_id: string | null;
    target_hash_sha256: string | null;
    target_version: number | null;
    action: string;
    assertion_state: string;
    reason: string | null;
    approved_mapping_decision_id: string | null;
    approved_mapping_version: number | null;
    approved_mapping_sha256: string | null;
    approved_mapping_dependency_sha256: string | null;
    operation_id: string | null;
    created_at: string;
    [key: string]: unknown;
}

export interface VerificationInventoryObject {
    id: string;
    object_identity_id: string;
    source_object_type: string;
    source_object_id: string | null;
    presence_state: string;
    disposition: string;
    exception_reason_code: string | null;
    payload_sha256: string;
    summary?: {
        source?: Record<string, unknown> | null;
        fields?: Record<string, unknown>;
        journal_group_key?: string | null;
    };
}

export const verificationResultLabels: Record<string, string> = {
    passed: 'Passed',
    passed_with_remediation: 'Passed with remediation',
    documented_difference: 'Documented difference',
    failed: 'Failed',
    unresolved: 'Unresolved',
};

export function verificationResultLabel(result: string): string {
    return verificationResultLabels[result] ?? result.replaceAll('_', ' ');
}

export function acceptanceScopePayload(
    mode: 'entire' | 'exceptions' | 'controls',
    exceptionIds: string[],
    controlTotalIds: string[],
): Record<string, unknown> | null {
    if (mode === 'entire') return { scope: 'entire_exact_report' };
    if (mode === 'exceptions' && exceptionIds.length > 0) {
        return { exception_ids: [...exceptionIds].sort() };
    }
    if (mode === 'controls' && controlTotalIds.length > 0) {
        return { control_total_ids: [...controlTotalIds].sort() };
    }
    return null;
}

export function controlsByFamily(controls: VerificationControlTotal[]): Array<[string, VerificationControlTotal[]]> {
    const grouped = new Map<string, VerificationControlTotal[]>();
    for (const control of controls) {
        const rows = grouped.get(control.report_kind) ?? [];
        rows.push(control);
        grouped.set(control.report_kind, rows);
    }
    return [...grouped.entries()].sort(([left], [right]) => left.localeCompare(right));
}

export function utf8ByteLength(value: string): number {
    return new TextEncoder().encode(value).length;
}

export type ExceptionResolutionAction = 'acknowledged' | 'resolved' | 'accepted';

function humanizeBlockingReasons(reasons: string[] | null | undefined): string {
    return (reasons ?? []).map((reason) => reason.replaceAll('_', ' ')).join(', ');
}

export function exceptionHasLinkedExactEvidence(exception: ExceptionRecoveryTarget): boolean {
    return (
        exception.linked_exact_evidence.parallel_comparisons.length > 0 ||
        exception.linked_exact_evidence.verification_report !== null
    );
}

export function exceptionResolutionEligibility(
    exception: ExceptionRecoveryTarget,
    action: ExceptionResolutionAction,
    canManage: boolean,
    ownerOrAccountant: boolean,
): { eligible: boolean; reason: string } {
    if (!canManage || !ownerOrAccountant) {
        return {
            eligible: false,
            reason: 'Only an owner or accountant with migration management access can record exception recovery.',
        };
    }
    if (exception.status !== 'open' && exception.status !== 'acknowledged') {
        return {
            eligible: false,
            reason: `This exception is already ${exception.status}; recorded recovery evidence is immutable.`,
        };
    }
    if (action === 'acknowledged' && exception.status !== 'open') {
        return { eligible: false, reason: 'Acknowledgment is only the first open-to-visible step and is not closure.' };
    }
    if (!Number.isInteger(exception.version) || exception.version < 1) {
        return {
            eligible: false,
            reason: 'Exact exception version evidence is unavailable; refresh before recording recovery.',
        };
    }
    if (action === 'resolved' && exception.linked_exact_evidence.parallel_comparisons.length === 0) {
        return {
            eligible: false,
            reason: 'Manual resolution requires exact linked parallel-comparison evidence; use backend-validated acceptance or the verification lifecycle instead.',
        };
    }
    if (action === 'resolved' && !Array.isArray(exception.resolution_candidates)) {
        return {
            eligible: false,
            reason: 'Backend-projected resolution candidates are unavailable; refresh exact evidence before recording recovery.',
        };
    }
    if (action === 'accepted') {
        const acceptance = exception.acceptance_eligibility;
        if (!acceptance) {
            return {
                eligible: false,
                reason: 'Backend acceptance eligibility evidence is unavailable; refresh exact evidence before signing.',
            };
        }
        if (acceptance.eligible !== true) {
            const blocking = humanizeBlockingReasons(acceptance.blocking_reasons);
            return {
                eligible: false,
                reason: `Backend acceptance validation rejects this evidence${blocking ? `: ${blocking}` : ''}.`,
            };
        }
    }
    return { eligible: true, reason: 'Exact backend-projected version and immutable evidence are available.' };
}

export interface TerminalArchiveSupersessionClosure {
    lifecycleClosure: string;
    closureValid: boolean;
    exactExceptionVersion: number | null;
    supersessionId: string | null;
    workspaceStateEventId: string | null;
    supersededFinalArchiveBatchId: string | null;
    replacementFinalArchiveBatchId: string | null;
    supersededArtifactId: string | null;
    replacementArtifactId: string | null;
    supersededPayloadSha256: string | null;
    replacementPayloadSha256: string | null;
    supersededCanonicalSnapshotSha256: string | null;
    replacementCanonicalSnapshotSha256: string | null;
    failureVerificationReportId: string | null;
    failureVerificationReportSha256: string | null;
    actorType: string | null;
    actorUserId: number | null;
    actorCapability: string | null;
    correlationId: string | null;
}

function objectValue(value: unknown): Record<string, unknown> {
    return value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, unknown>) : {};
}

function stringValue(value: unknown): string | null {
    return typeof value === 'string' ? value : null;
}

export function terminalArchiveSupersessionClosure(
    exception: ExceptionRecoveryTarget,
): TerminalArchiveSupersessionClosure | null {
    const evidence = exception.resolution_evidence;
    if (!evidence || evidence.lifecycle_closure !== 'system_terminal_archive_supersession') return null;
    const validated = objectValue(evidence.validated_resolution_evidence);
    return {
        lifecycleClosure: 'system_terminal_archive_supersession',
        closureValid: exception.closure_valid === true,
        exactExceptionVersion:
            typeof evidence.exact_exception_version === 'number' ? evidence.exact_exception_version : null,
        supersessionId: stringValue(validated.terminal_archive_supersession_id),
        workspaceStateEventId: stringValue(validated.workspace_state_event_id),
        supersededFinalArchiveBatchId: stringValue(validated.superseded_final_archive_batch_id),
        replacementFinalArchiveBatchId: stringValue(validated.replacement_final_archive_batch_id),
        supersededArtifactId: stringValue(validated.superseded_artifact_id),
        replacementArtifactId: stringValue(validated.replacement_artifact_id),
        supersededPayloadSha256: stringValue(validated.superseded_payload_sha256),
        replacementPayloadSha256: stringValue(validated.replacement_payload_sha256),
        supersededCanonicalSnapshotSha256: stringValue(validated.superseded_canonical_snapshot_sha256),
        replacementCanonicalSnapshotSha256: stringValue(validated.replacement_canonical_snapshot_sha256),
        failureVerificationReportId: stringValue(validated.failure_verification_report_id),
        failureVerificationReportSha256: stringValue(validated.failure_verification_report_sha256),
        actorType: stringValue(validated.terminal_archive_supersession_actor_type),
        actorUserId: typeof validated.actor_user_id === 'number' ? validated.actor_user_id : null,
        actorCapability: stringValue(validated.actor_capability),
        correlationId: stringValue(validated.correlation_id),
    };
}

export function correctiveComparisonCandidates(exception: ExceptionRecoveryTarget): ExceptionResolutionCandidate[] {
    return [...(exception.resolution_candidates ?? [])].sort(
        (left, right) => left.root_chain_sequence - right.root_chain_sequence,
    );
}

export function resolutionCandidateIsSelectable(candidate: ExceptionResolutionCandidate): boolean {
    return candidate.eligible === true;
}

export function resolutionCandidateBlockingText(candidate: ExceptionResolutionCandidate): string {
    return humanizeBlockingReasons(candidate.blocking_reasons);
}

export function canonicalJson(value: unknown): string {
    if (Array.isArray(value)) return `[${value.map(canonicalJson).join(',')}]`;
    if (value && typeof value === 'object') {
        const entries = Object.entries(value as Record<string, unknown>)
            .filter(([, item]) => item !== undefined)
            .sort(([left], [right]) => left.localeCompare(right))
            .map(([key, item]) => `${JSON.stringify(key)}:${canonicalJson(item)}`);
        return `{${entries.join(',')}}`;
    }
    return JSON.stringify(value);
}

function fallbackHash(value: string): string {
    const makeHash = (seed: number) => {
        let hash = seed;
        for (let index = 0; index < value.length; index += 1) {
            hash ^= value.charCodeAt(index);
            hash = Math.imul(hash, 16777619);
        }
        return (hash >>> 0).toString(16).padStart(8, '0');
    };
    return `${makeHash(0x811c9dc5)}${makeHash(0x01000193)}${makeHash(0x9e3779b9)}${makeHash(0x85ebca6b)}`;
}

export async function sha256Hex(value: string): Promise<string> {
    if (globalThis.crypto?.subtle) {
        const digest = await globalThis.crypto.subtle.digest('SHA-256', new TextEncoder().encode(value));
        return [...new Uint8Array(digest)].map((byte) => byte.toString(16).padStart(2, '0')).join('');
    }
    return fallbackHash(value).repeat(2).slice(0, 64);
}

export async function exceptionResolutionIdempotencyKey(input: {
    exceptionId: string;
    action: ExceptionResolutionAction;
    exactExceptionVersion: number;
    reason: string;
    evidenceJson: Record<string, unknown>;
}): Promise<string> {
    const digest = await sha256Hex(
        canonicalJson({
            action: input.action,
            evidence_json: input.evidenceJson,
            exact_exception_version: input.exactExceptionVersion,
            migration_exception_id: input.exceptionId,
            reason: input.reason,
        }),
    );
    return `exception-resolution-${input.exceptionId}-${input.action}-${digest}`.slice(0, 256);
}

export function openExceptions(exceptions: VerificationException[]): VerificationException[] {
    return exceptions.filter((exception) => exception.status === 'open' || exception.status === 'acknowledged');
}

export function remediationEvidenceTargetLinks(
    targetLinks: MigrationTargetLinkEvidence[],
    operations: MigrationOperationEvidence[],
) {
    const correctiveMappingOperationIds = new Set(
        operations
            .filter((operation) => operation.operation_type === 'apply_corrective_mapping')
            .map((operation) => operation.id),
    );
    return targetLinks.filter(
        (link) =>
            link.link_role.includes('remediat') ||
            link.link_role.includes('reversal') ||
            (link.approved_mapping_decision_id !== null &&
                link.operation_id !== null &&
                correctiveMappingOperationIds.has(link.operation_id) &&
                (link.link_kind === 'ownership' || link.assertion_state.startsWith('retracted'))),
    );
}

const openingBalancesJournalGroupKey = 'opening-balances';

const correctiveJournalExceptionReasons = new Set([
    'journal_effect_oracle_mismatch',
    'journal_reference_link_oracle_mismatch',
    'journal_fx_lineage_unresolved',
]);

const correctiveBankExceptionReasons = new Set(['bank_lineage_unresolved', 'bank_usage_link_oracle_mismatch']);

export function journalRemediationCandidates(
    controls: VerificationControlTotal[],
    exceptions: VerificationException[] = [],
): string[] {
    const candidates = new Set(
        controls
            .filter(
                (control) =>
                    control.subject_type === 'journal_group' &&
                    control.subject_key.trim().length > 0 &&
                    control.result !== 'matched' &&
                    control.result !== 'not_applicable',
            )
            .map((control) => control.subject_key),
    );
    for (const exception of openExceptions(exceptions)) {
        if (
            correctiveJournalExceptionReasons.has(exception.reason_code) &&
            typeof exception.object_identity_id === 'string' &&
            exception.object_identity_id.trim().length > 0 &&
            typeof exception.migration_object_id === 'string' &&
            exception.migration_object_id.trim().length > 0 &&
            typeof exception.object_journal_group_key === 'string' &&
            exception.object_journal_group_key.trim().length > 0 &&
            (exception.object_source_type === 'journal_entry' ||
                (exception.object_source_type === 'opening_balance' &&
                    exception.object_journal_group_key === openingBalancesJournalGroupKey))
        ) {
            candidates.add(exception.object_journal_group_key);
        }
    }
    return [...candidates].sort();
}

export function bankRemediationCandidates(exceptions: VerificationException[]): string[] {
    return [
        ...new Set(
            openExceptions(exceptions)
                .filter(
                    (exception) =>
                        correctiveBankExceptionReasons.has(exception.reason_code) &&
                        exception.object_source_type === 'bank_transaction' &&
                        typeof exception.object_identity_id === 'string' &&
                        exception.object_identity_id.trim().length > 0 &&
                        typeof exception.migration_object_id === 'string' &&
                        exception.migration_object_id.trim().length > 0,
                )
                .map((exception) => exception.object_identity_id as string),
        ),
    ].sort();
}

export function exceptionMatches(
    exception: VerificationException,
    severity: string,
    status: string,
    query: string,
): boolean {
    if (severity !== 'all' && exception.severity !== severity) return false;
    if (status !== 'all' && exception.status !== status) return false;
    const needle = query.trim().toLowerCase();
    if (!needle) return true;
    return [
        exception.reason_code,
        exception.owner_explanation,
        exception.id,
        exception.control_total_id,
        exception.object_identity_id,
        exception.migration_object_id,
    ]
        .filter(Boolean)
        .some((value) => String(value).toLowerCase().includes(needle));
}

export function correctiveDecisionMatches(
    targetDiff: Record<string, unknown> | null | undefined,
    parentBatchId: string,
    reportId: string,
): boolean {
    const evidence = targetDiff?.decision_evidence;
    if (!evidence || typeof evidence !== 'object') return false;
    const corrective = (evidence as Record<string, unknown>).corrective_remediation;
    if (!corrective || typeof corrective !== 'object') return false;
    const row = corrective as Record<string, unknown>;
    return row.parent_batch_id === parentBatchId && row.remediates_verification_report_id === reportId;
}
