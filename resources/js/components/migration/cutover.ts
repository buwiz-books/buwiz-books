import { canonicalJson, sha256Hex } from '@/components/migration/migrationVerification';
import type {
    MigrationBatchEvent,
    VerificationControlTotal,
    VerificationException,
    VerificationReportDetail,
    VerificationReportSummary,
} from '@/components/migration/migrationVerification';

export const CUTOVER_CONFIRMATION_TEXT = 'MAKE BOOKS AUTHORITATIVE';
export const TERMINAL_ARCHIVE_RECOVERY_CONFIRMATION_TEXT = 'REPLACE TERMINAL ARCHIVE';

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
    final_archive_batch_id: string | null;
}

export interface FinalArchiveMember {
    member_ordinal: number;
    member_name: string;
    sheet_name: string | null;
    byte_size: number;
    content_sha256: string;
    row_count: number;
    canonical_headers_sha256: string | null;
    schema_status: string;
    inferred_object_type: string;
    object_type_basis: string;
    evidence_json: Record<string, unknown>;
    created_at: string;
}

export interface FinalArchiveSupersession {
    id: string;
    root_batch_id: string;
    superseded_final_archive_batch_id: string;
    replacement_final_archive_batch_id: string;
    superseded_artifact_id: string;
    replacement_artifact_id: string;
    superseded_payload_sha256: string;
    replacement_payload_sha256: string;
    superseded_canonical_snapshot_sha256: string;
    replacement_canonical_snapshot_sha256: string;
    failure_verification_report_id: string;
    failure_verification_report_sha256: string;
    workspace_state_event_id: string;
    actor_type: string;
    actor_user_id: number | null;
    actor_capability: string;
    correlation_id: string;
    created_at: string;
}

export interface CutoverAttestation {
    id: string;
    attestation_type: string;
    bound_artifact_id: string | null;
    bound_verification_report_id: string | null;
    exact_evidence_sha256: string;
    statement: string;
    evidence_json: Record<string, unknown>;
    signer_capability: string;
    created_at: string;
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
        final_archive_members: FinalArchiveMember[];
        attestations: CutoverAttestation[];
        exception_resolutions: Array<Record<string, unknown>>;
        final_archive_supersessions: FinalArchiveSupersession[];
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
    currentFinalArchiveBatchId?: string | null,
): ChainBatches {
    const withCurrent = currentBatch
        ? [currentBatch, ...batches.filter((batch) => batch.id !== currentBatch.id)]
        : batches;
    const inChain = withCurrent.filter((batch) => batch.root_batch_id === rootBatchId);
    const archives = inChain.filter((batch) => batch.batch_kind === 'final_archive');
    const finalArchive =
        currentFinalArchiveBatchId !== undefined
            ? (archives.find((batch) => batch.id === currentFinalArchiveBatchId) ?? null)
            : archives.length === 1
              ? archives[0]
              : null;
    return {
        root: inChain.find((batch) => batch.id === rootBatchId) ?? null,
        finalArchive,
        cutover: inChain.find((batch) => batch.batch_kind === 'cutover') ?? null,
    };
}

export function finalArchiveBatches(
    batches: CutoverBatchSummary[],
    rootBatchId: string,
    currentBatch?: CutoverBatchSummary,
): CutoverBatchSummary[] {
    const withCurrent = currentBatch
        ? [currentBatch, ...batches.filter((batch) => batch.id !== currentBatch.id)]
        : batches;
    return withCurrent.filter((batch) => batch.root_batch_id === rootBatchId && batch.batch_kind === 'final_archive');
}

export function latestFinalVerification(reports: VerificationReportSummary[]): VerificationReportSummary | null {
    const finals = reports.filter((report) => report.verification_type === 'final_cutover_verification');
    return finals.at(-1) ?? null;
}

export function latestPassedFinalVerification(reports: VerificationReportSummary[]): VerificationReportSummary | null {
    return (
        reports
            .filter(
                (report) =>
                    report.verification_type === 'final_cutover_verification' && report.overall_result === 'passed',
            )
            .at(-1) ?? null
    );
}

export interface TerminalArchiveRecoveryEvidenceSelection {
    report: VerificationReportSummary;
    detail: VerificationReportDetail;
    activeCriticalExceptions: VerificationException[];
}

export function terminalArchiveRecoveryEvidence(
    reports: VerificationReportSummary[],
    reportDetails: Record<string, VerificationReportDetail | undefined>,
): TerminalArchiveRecoveryEvidenceSelection | null {
    const finals = reports.filter((report) => report.verification_type === 'final_cutover_verification');
    for (const report of [...finals].reverse()) {
        if (!['failed', 'unresolved'].includes(report.overall_result)) continue;
        const detail = reportDetails[report.id];
        if (!detail) continue;
        const activeCriticalExceptions = detail.exceptions.filter(
            (exception) => exception.severity === 'critical' && ['open', 'acknowledged'].includes(exception.status),
        );
        if (activeCriticalExceptions.length > 0) {
            return { report, detail, activeCriticalExceptions };
        }
    }
    return null;
}

export function readyReportIdFromEvents(events: MigrationBatchEvent[]): string | null {
    const event = events.find(
        (row) => row.next_status === 'cutover_ready' && typeof row.verification_report_id === 'string',
    );
    return event?.verification_report_id ?? null;
}

export function attestationEvidenceReportId(attestation: CutoverAttestation): string | null {
    const value = attestation.evidence_json.final_archive_verification_report_id;
    return typeof value === 'string' ? value : null;
}

export function attestationMatchesCurrentArchive(
    attestation: CutoverAttestation,
    attestationType: string,
    currentArtifactId: string | null,
    currentPayloadSha256: string | null,
    applicableReportIds: readonly string[],
): boolean {
    if (attestation.attestation_type !== attestationType || !currentArtifactId || !currentPayloadSha256) return false;
    if (attestation.bound_artifact_id !== currentArtifactId) return false;
    if (attestation.evidence_json.archive_payload_sha256 !== currentPayloadSha256) return false;
    if (attestationType === 'terminal_inventory_owner' || attestationType === 'archive_restore_runbook') return true;
    if (applicableReportIds.length === 0) return false;
    if (
        typeof attestation.bound_verification_report_id !== 'string' ||
        !applicableReportIds.includes(attestation.bound_verification_report_id)
    ) {
        return false;
    }
    if (!Object.prototype.hasOwnProperty.call(attestation.evidence_json, 'final_archive_verification_report_id')) {
        return true;
    }
    const evidenceReportId = attestationEvidenceReportId(attestation);
    return evidenceReportId !== null && evidenceReportId === attestation.bound_verification_report_id;
}

export function currentArchiveAttestation(
    detail: Pick<CutoverBatchDetail, 'cutover_evidence'> | null | undefined,
    attestationType: string,
    currentArtifactId: string | null,
    currentPayloadSha256: string | null,
    applicableReportIds: readonly string[],
): CutoverAttestation | null {
    const attestations = detail?.cutover_evidence?.attestations ?? [];
    return (
        [...attestations]
            .reverse()
            .find((attestation) =>
                attestationMatchesCurrentArchive(
                    attestation,
                    attestationType,
                    currentArtifactId,
                    currentPayloadSha256,
                    applicableReportIds,
                ),
            ) ?? null
    );
}

export function staleArchiveAttestations(
    detail: Pick<CutoverBatchDetail, 'cutover_evidence'> | null | undefined,
    attestationType: string,
    currentArtifactId: string | null,
    currentPayloadSha256: string | null,
    applicableReportIds: readonly string[],
): CutoverAttestation[] {
    return (detail?.cutover_evidence?.attestations ?? []).filter(
        (attestation) =>
            attestation.attestation_type === attestationType &&
            !attestationMatchesCurrentArchive(
                attestation,
                attestationType,
                currentArtifactId,
                currentPayloadSha256,
                applicableReportIds,
            ),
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

export function terminalArchiveRecoveryConfirmationMatches(value: string): boolean {
    return value.trim() === TERMINAL_ARCHIVE_RECOVERY_CONFIRMATION_TEXT;
}

export function terminalArchiveReplacementKeyScope(input: {
    rootBatchId: string;
    supersededBatchId: string;
    filename: string;
    size: number;
    lastModified: number;
}): string {
    return [
        'final-archive-supersession',
        input.rootBatchId,
        input.supersededBatchId,
        input.filename,
        input.size,
        input.lastModified,
    ].join('-');
}

export function attestationFormMode(input: {
    hasCurrentAttestation: boolean;
    isPostFlip: boolean;
    batchStatuses: readonly (string | null | undefined)[];
}): 'signed' | 'read_only' | 'form' {
    if (input.hasCurrentAttestation) return 'signed';
    if (input.isPostFlip || input.batchStatuses.includes('cutover_committed')) return 'read_only';
    return 'form';
}

export async function cutoverAttestationIdempotencyKey(input: {
    batchId: string;
    attestationType: string;
    statement: string;
    evidenceJson: Record<string, unknown>;
    boundArtifactId: string | null;
    boundReportId: string | null;
}): Promise<string> {
    const digest = await sha256Hex(
        canonicalJson({
            attestation_type: input.attestationType,
            batch_id: input.batchId,
            bound_artifact_id: input.boundArtifactId,
            bound_verification_report_id: input.boundReportId,
            evidence_json: input.evidenceJson,
            statement: input.statement,
        }),
    );
    return `cutover-attestation-${input.attestationType}-${input.boundArtifactId ?? 'unbound'}-${digest}`.slice(0, 256);
}

export interface CommitEligibilityInput {
    canManage: boolean;
    ownerOrAccountant: boolean;
    batchStatus: string;
    readyReportId: string | null;
    report: VerificationReportSummary | null;
    reportDetailLoading: boolean;
    reportDetailError: string | null;
    evidenceLoading: boolean;
    evidenceError: string | null;
    archiveMemberCount: number;
    missingCurrentAttestations: string[];
    isPostFlip: boolean;
}

export function commitEligibility(input: CommitEligibilityInput): { eligible: boolean; reason: string } {
    if (input.isPostFlip) return { eligible: false, reason: 'Cutover is already committed; Books is authoritative.' };
    if (!input.canManage) {
        return { eligible: false, reason: 'You do not have migration management access for final cutover signoff.' };
    }
    if (!input.ownerOrAccountant) {
        return {
            eligible: false,
            reason: 'Only an owner or accountant can open and submit the irreversible final cutover signoff.',
        };
    }
    if (input.evidenceLoading || input.reportDetailLoading) {
        return { eligible: false, reason: 'Exact evidence is still loading; signing is disabled.' };
    }
    if (input.evidenceError || input.reportDetailError) {
        return { eligible: false, reason: 'Exact evidence is unavailable; refresh before signing.' };
    }
    if (input.archiveMemberCount < 1) {
        return {
            eligible: false,
            reason: 'Terminal archive member names, hashes, and completeness evidence are unavailable; signing is disabled.',
        };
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
    if (input.missingCurrentAttestations.length > 0) {
        return {
            eligible: false,
            reason: `Current terminal archive requires fresh ${input.missingCurrentAttestations.join(', ')} evidence bound to the exact artifact and passed verification report.`,
        };
    }
    return { eligible: true, reason: 'Exact backend evidence is loaded and the batch is ready for explicit signoff.' };
}

export interface ArchiveMemberCompleteness {
    validationDetail: string | null;
    matchedRequiredFamilies: string[];
    missingRequiredFamilies: string[];
    canonicalHeadersPreview: string[];
}

function stringArray(value: unknown): string[] {
    return Array.isArray(value) ? value.filter((item): item is string => typeof item === 'string') : [];
}

export function archiveMemberCompleteness(member: FinalArchiveMember): ArchiveMemberCompleteness {
    const validation =
        typeof member.evidence_json.schema_validation === 'object' && member.evidence_json.schema_validation !== null
            ? (member.evidence_json.schema_validation as Record<string, unknown>)
            : {};
    return {
        validationDetail: typeof validation.validation_detail === 'string' ? validation.validation_detail : null,
        matchedRequiredFamilies: stringArray(validation.matched_required_families),
        missingRequiredFamilies: stringArray(validation.missing_required_families),
        canonicalHeadersPreview: stringArray(validation.canonical_headers_preview),
    };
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
