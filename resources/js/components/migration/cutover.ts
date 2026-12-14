import type {
    MigrationBatchEvent,
    VerificationControlTotal,
    VerificationReportDetail,
    VerificationReportSummary,
} from '@/components/migration/migrationVerification';

export const CUTOVER_CONFIRMATION_TEXT = 'MAKE BOOKS AUTHORITATIVE';

export interface CutoverBatchSummary {
    id: string;
    root_batch_id: string;
    batch_kind: string;
    status: string;
    migration_mode: string;
    cutoff_date: string;
    source_snapshot_sha256: string | null;
}

export interface CutoverWorkspaceAuthority {
    current_authoritative_system: string;
    migration_interaction_mode: string;
    parallel_run_write_policy: string | null;
    comparison_epoch: number;
}

export interface CutoverBatchDetail {
    batch: CutoverBatchSummary & {
        parent_batch_id: string | null;
        batch_config: Record<string, unknown> | null;
    };
    artifact: {
        id: string;
        filename: string | null;
        payload_sha256: string;
        metadata: Record<string, unknown>;
    } | null;
    operations: Array<{ operation_type: string; status: string }>;
    batch_events: MigrationBatchEvent[];
    workspace_authority: CutoverWorkspaceAuthority | null;
    cutover_evidence: {
        final_archive_members: Array<Record<string, unknown>>;
        attestations: Array<{
            id: string;
            attestation_type: string;
            bound_artifact_id: string | null;
            bound_verification_report_id: string | null;
            exact_evidence_sha256: string;
            statement: string;
            evidence_json: Record<string, unknown>;
            signer_capability: string;
            created_at: string;
        }>;
        exception_resolutions: Array<Record<string, unknown>>;
    } | null;
}

export interface ChainBatches {
    root: CutoverBatchSummary | null;
    finalArchive: CutoverBatchSummary | null;
    cutover: CutoverBatchSummary | null;
}

export function chainBatches(
    batches: CutoverBatchSummary[],
    rootBatchId: string,
    currentBatch?: CutoverBatchSummary,
): ChainBatches {
    const withCurrent = currentBatch
        ? [currentBatch, ...batches.filter((batch) => batch.id !== currentBatch.id)]
        : batches;
    const inChain = withCurrent.filter((batch) => batch.root_batch_id === rootBatchId);
    return {
        root: inChain.find((batch) => batch.id === rootBatchId) ?? null,
        finalArchive: inChain.find((batch) => batch.batch_kind === 'final_archive') ?? null,
        cutover: inChain.find((batch) => batch.batch_kind === 'cutover') ?? null,
    };
}

export function latestFinalVerification(reports: VerificationReportSummary[]): VerificationReportSummary | null {
    const finals = reports.filter((report) => report.verification_type === 'final_cutover_verification');
    return finals.at(-1) ?? null;
}

export function readyReportIdFromEvents(events: MigrationBatchEvent[]): string | null {
    const event = events.find(
        (row) => row.next_status === 'cutover_ready' && typeof row.verification_report_id === 'string',
    );
    return event?.verification_report_id ?? null;
}

export function attestationSigned(
    detail: Pick<CutoverBatchDetail, 'cutover_evidence'> | null | undefined,
    attestationType: string,
): boolean {
    return (
        detail?.cutover_evidence?.attestations.some(
            (attestation) => attestation.attestation_type === attestationType,
        ) ?? false
    );
}

export function attestationEvidenceHash(
    detail: Pick<CutoverBatchDetail, 'cutover_evidence'> | null | undefined,
    attestationType: string,
): string | null {
    return (
        detail?.cutover_evidence?.attestations.find((attestation) => attestation.attestation_type === attestationType)
            ?.exact_evidence_sha256 ?? null
    );
}

export interface ChecklistRow {
    key: string;
    label: string;
    result: string;
    detail: Record<string, unknown>;
    hash: string;
}

export function checklistRows(reportDetail: VerificationReportDetail | null): ChecklistRow[] {
    if (!reportDetail) return [];
    return [...reportDetail.control_totals]
        .sort((left, right) => left.subject_key.localeCompare(right.subject_key))
        .map((control: VerificationControlTotal) => {
            const tolerance = control.tolerance_policy as Record<string, unknown>;
            return {
                key: control.subject_key,
                label: typeof tolerance.label === 'string' ? tolerance.label : control.subject_key.replaceAll('_', ' '),
                result: control.result,
                detail:
                    tolerance.detail && typeof tolerance.detail === 'object' && !Array.isArray(tolerance.detail)
                        ? (tolerance.detail as Record<string, unknown>)
                        : {},
                hash: control.canonical_comparison_sha256,
            };
        });
}

export function typedConfirmationMatches(value: string): boolean {
    return value.trim() === CUTOVER_CONFIRMATION_TEXT;
}

export interface CommitEligibilityInput {
    batchStatus: string;
    readyReportId: string | null;
    report: VerificationReportSummary | null;
    reportDetailLoading: boolean;
    reportDetailError: string | null;
    evidenceLoading: boolean;
    evidenceError: string | null;
    isPostFlip: boolean;
}

export function commitEligibility(input: CommitEligibilityInput): { eligible: boolean; reason: string } {
    if (input.isPostFlip) return { eligible: false, reason: 'Cutover is already committed; Books is authoritative.' };
    if (input.evidenceLoading || input.reportDetailLoading) {
        return { eligible: false, reason: 'Exact evidence is still loading; signing is disabled.' };
    }
    if (input.evidenceError || input.reportDetailError) {
        return { eligible: false, reason: 'Exact evidence is unavailable; refresh before signing.' };
    }
    if (input.batchStatus !== 'cutover_ready') {
        return { eligible: false, reason: 'The cutover batch is not in exact cutover_ready state.' };
    }
    if (!input.readyReportId || !input.report || input.report.id !== input.readyReportId) {
        return { eligible: false, reason: 'The exact verification report that made this batch ready is unavailable.' };
    }
    if (input.report.overall_result !== 'passed') {
        return { eligible: false, reason: 'The exact ready report did not pass final cutover verification.' };
    }
    return { eligible: true, reason: 'Exact backend evidence is loaded and the batch is ready for explicit signoff.' };
}

export function archiveFileSupported(filename: string): boolean {
    return /\.(zip|xlsx)$/i.test(filename);
}

function truncateUtf8Bytes(value: string, maxBytes: number): string {
    const bytes = new TextEncoder().encode(value);
    if (bytes.length <= maxBytes) return value;
    let end = maxBytes;
    while (end > 0 && (bytes[end] & 0xc0) === 0x80) end -= 1;
    return new TextDecoder().decode(bytes.subarray(0, end));
}

export function idempotencyKey(prefix: string): string {
    const random =
        typeof crypto !== 'undefined' && 'randomUUID' in crypto
            ? crypto.randomUUID()
            : `${Date.now()}-${Math.random().toString(36).slice(2)}`;
    const randomBytes = new TextEncoder().encode(random).length;
    return `${truncateUtf8Bytes(prefix, 256 - randomBytes - 1)}-${random}`;
}

export function cutoverBatchActorRole(role: string | null | undefined): boolean {
    return role === 'owner' || role === 'admin' || role === 'accountant';
}

export function shortId(id: string | null | undefined): string {
    return id ? `${id.slice(0, 8)}…${id.slice(-4)}` : 'Unavailable';
}
