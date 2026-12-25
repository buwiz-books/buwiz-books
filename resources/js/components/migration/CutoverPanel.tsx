import {
    AlertTriangle,
    CheckCircle2,
    FileArchive,
    FileUp,
    Loader2,
    LockKeyhole,
    RefreshCw,
    ShieldCheck,
} from 'lucide-react';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
    CUTOVER_CONFIRMATION_TEXT,
    TERMINAL_ARCHIVE_RECOVERY_CONFIRMATION_TEXT,
    archiveFileSupported,
    archiveMemberCompleteness,
    attestationFormMode,
    chainBatches,
    checklistRows,
    commitEligibility,
    currentArchiveAttestation,
    cutoverAttestationIdempotencyKey,
    cutoverBatchActorRole,
    finalArchiveBatches,
    idempotencyKey,
    latestFinalVerification,
    latestPassedFinalVerification,
    readyReportIdFromEvents,
    shortId,
    staleArchiveAttestations,
    terminalArchiveRecoveryConfirmationMatches,
    terminalArchiveRecoveryEvidence,
    terminalArchiveReplacementKeyScope,
    typedConfirmationMatches,
    type CutoverAttestation,
    type CutoverBatchDetail,
    type CutoverBatchSummary,
    type FinalArchiveMember,
    type FinalArchiveSupersession,
} from '@/components/migration/cutover';
import type { VerificationReportDetail, VerificationReportSummary } from '@/components/migration/migrationVerification';
import { verificationResultLabel } from '@/components/migration/migrationVerification';
import { inputClass, labelClass } from '@/components/transactions/constants';
import { Modal } from '@/components/ui/Modal';
import { useToast } from '@/components/ui/Toast';
import { getJsonHeaders } from '@/lib/csrf';
import { workspacePath } from '@/types/books';

const buttonPrimary =
    'inline-flex min-h-11 items-center justify-center gap-2 rounded-lg bg-teal-700 px-4 py-2 text-sm font-semibold text-white shadow-sm transition hover:bg-teal-800 focus:outline-none focus:ring-2 focus:ring-teal-500 focus:ring-offset-2 disabled:cursor-not-allowed disabled:opacity-50 dark:focus:ring-offset-slate-950';
const buttonSecondary =
    'inline-flex min-h-11 items-center justify-center gap-2 rounded-lg border border-slate-300 bg-white px-4 py-2 text-sm font-semibold text-slate-700 transition hover:bg-slate-50 focus:outline-none focus:ring-2 focus:ring-teal-500 focus:ring-offset-2 disabled:cursor-not-allowed disabled:opacity-50 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-200 dark:hover:bg-slate-800 dark:focus:ring-offset-slate-950';
const dangerButton =
    'inline-flex min-h-11 items-center justify-center gap-2 rounded-lg bg-red-700 px-4 py-2 text-sm font-semibold text-white shadow-sm transition hover:bg-red-800 focus:outline-none focus:ring-2 focus:ring-red-500 focus:ring-offset-2 disabled:cursor-not-allowed disabled:opacity-50 dark:focus:ring-offset-slate-950';

function cx(...classes: Array<string | false | null | undefined>) {
    return classes.filter(Boolean).join(' ');
}

function titleize(value: string | null | undefined) {
    if (!value) return 'Unknown';
    return value.replaceAll('_', ' ').replace(/\b\w/g, (char) => char.toUpperCase());
}

async function parseError(response: Response, fallback: string): Promise<string> {
    try {
        const body = await response.json();
        if (typeof body?.message === 'string') return body.message;
    } catch {
        // bounded HTTP fallback below
    }
    return `${fallback} (HTTP ${response.status})`;
}

async function fetchJson<T>(slug: string, path: string, fallback: string): Promise<T> {
    const response = await fetch(workspacePath(slug, path), {
        credentials: 'same-origin',
        headers: getJsonHeaders(),
    });
    if (!response.ok) throw new Error(await parseError(response, fallback));
    return (await response.json()) as T;
}

async function postJson<T>(slug: string, path: string, payload: Record<string, unknown>, fallback: string) {
    const response = await fetch(workspacePath(slug, path), {
        method: 'POST',
        credentials: 'same-origin',
        headers: getJsonHeaders(),
        body: JSON.stringify(payload),
    });
    if (!response.ok) throw new Error(await parseError(response, fallback));
    return { status: response.status, body: (await response.json()) as T };
}

async function fileToBase64(file: File): Promise<string> {
    const bytes = new Uint8Array(await file.arrayBuffer());
    let binary = '';
    const chunk = 0x8000;
    for (let index = 0; index < bytes.length; index += chunk) {
        binary += String.fromCharCode(...bytes.subarray(index, index + chunk));
    }
    return btoa(binary);
}

function scalarEvidence(value: Record<string, unknown>, limit = 5): string[] {
    return Object.entries(value)
        .filter((entry): entry is [string, string | number | boolean | null] => {
            const item = entry[1];
            return ['string', 'number', 'boolean'].includes(typeof item) || item === null;
        })
        .slice(0, limit)
        .map(([key, item]) => `${key}: ${item === null ? 'null' : String(item)}`);
}

function StatusPill({
    children,
    tone,
}: {
    children: React.ReactNode;
    tone: 'green' | 'amber' | 'red' | 'sky' | 'slate';
}) {
    const classes = {
        green: 'border-emerald-200 bg-emerald-50 text-emerald-800 dark:border-emerald-900 dark:bg-emerald-950/40 dark:text-emerald-200',
        amber: 'border-amber-200 bg-amber-50 text-amber-900 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-200',
        red: 'border-red-200 bg-red-50 text-red-800 dark:border-red-900 dark:bg-red-950/40 dark:text-red-200',
        sky: 'border-sky-200 bg-sky-50 text-sky-800 dark:border-sky-900 dark:bg-sky-950/40 dark:text-sky-200',
        slate: 'border-slate-300 bg-slate-100 text-slate-700 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200',
    }[tone];
    return <span className={cx('rounded-full border px-2 py-0.5 text-[11px] font-semibold', classes)}>{children}</span>;
}

function EvidenceLine({ label, value, mono = false }: { label: string; value: React.ReactNode; mono?: boolean }) {
    return (
        <div className="min-w-0">
            <dt className="text-[11px] font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
                {label}
            </dt>
            <dd
                className={cx(
                    'mt-1 break-words text-sm text-slate-900 dark:text-slate-100',
                    mono && 'font-mono text-xs',
                )}
            >
                {value}
            </dd>
        </div>
    );
}

function backendEvidenceValue(value: unknown): string {
    return typeof value === 'string' && value.length > 0 ? value : 'Unavailable';
}

function SignoffScopeEvidence({ detail }: { detail: Record<string, unknown> }) {
    const exactCount = detail.exact_scope_attestation_count;
    const historicalCount = detail.historical_attestation_count;
    const staleCount = detail.stale_or_misbound_attestation_count;
    const scope =
        detail.required_exact_scope &&
        typeof detail.required_exact_scope === 'object' &&
        !Array.isArray(detail.required_exact_scope)
            ? (detail.required_exact_scope as Record<string, unknown>)
            : null;
    if (!scope && typeof exactCount !== 'number') return null;
    return (
        <div className="mt-2 rounded-lg border border-slate-200 bg-slate-50 p-2 dark:border-slate-800 dark:bg-slate-950/50">
            <div className="flex flex-wrap gap-2 text-[11px] font-semibold">
                <StatusPill tone={exactCount === 0 ? 'red' : 'green'}>
                    Exact current signoffs: {typeof exactCount === 'number' ? exactCount : 'unavailable'}
                </StatusPill>
                <StatusPill tone="slate">
                    Immutable historical rows: {typeof historicalCount === 'number' ? historicalCount : 'unavailable'}
                </StatusPill>
                <StatusPill tone={staleCount === 0 ? 'green' : 'amber'}>
                    Stale/misbound rows: {typeof staleCount === 'number' ? staleCount : 'unavailable'}
                </StatusPill>
            </div>
            {scope && (
                <>
                    <dl className="mt-3 grid gap-3 md:grid-cols-2">
                        <EvidenceLine
                            label="Required final archive"
                            value={backendEvidenceValue(scope.final_archive_batch_id)}
                            mono
                        />
                        <EvidenceLine
                            label="Required artifact"
                            value={backendEvidenceValue(scope.bound_artifact_id)}
                            mono
                        />
                        <EvidenceLine
                            label="Required payload SHA-256"
                            value={backendEvidenceValue(scope.archive_payload_sha256)}
                            mono
                        />
                        <EvidenceLine
                            label="Passed report for cutoff/tax/reconciliation"
                            value={backendEvidenceValue(scope.bound_verification_report_id)}
                            mono
                        />
                        <EvidenceLine
                            label="Passed report SHA-256"
                            value={backendEvidenceValue(scope.verification_report_sha256)}
                            mono
                        />
                    </dl>
                    {typeof scope.required_binding === 'string' && (
                        <p className="mt-2 text-xs leading-5 text-slate-600 dark:text-slate-400">
                            Backend binding rule: {scope.required_binding}
                        </p>
                    )}
                </>
            )}
        </div>
    );
}

interface CutoverPanelProps {
    slug: string;
    role: string | null;
    canManage: boolean;
    detail: CutoverBatchDetail;
    batches: CutoverBatchSummary[];
    onSelectBatch: (batchId: string) => void;
    onBatchChanged: () => Promise<void>;
}

function TerminalArchiveMemberEvidence({ members }: { members: FinalArchiveMember[] }) {
    if (members.length === 0) {
        return (
            <div className="mt-3 rounded-lg border border-red-200 bg-red-50 p-2 text-xs text-red-900 dark:border-red-900 dark:bg-red-950/30 dark:text-red-100">
                Terminal archive member evidence is unavailable. Signing remains disabled until exact member evidence
                loads.
            </div>
        );
    }
    return (
        <div className="mt-3 rounded-lg border border-slate-200 bg-slate-50 p-3 dark:border-slate-800 dark:bg-slate-950/40">
            <h5 className="text-xs font-semibold text-slate-900 dark:text-slate-100">
                Terminal archive member evidence ({members.length})
            </h5>
            <ul className="mt-2 space-y-2">
                {members.map((member) => {
                    const completeness = archiveMemberCompleteness(member);
                    return (
                        <li
                            key={`${member.member_ordinal}-${member.member_name}-${member.sheet_name ?? ''}`}
                            className="rounded-lg border border-slate-200 bg-white p-2 text-[11px] dark:border-slate-800 dark:bg-slate-900"
                        >
                            <div className="flex flex-wrap items-center gap-2">
                                <span className="font-semibold text-slate-900 dark:text-slate-100">
                                    {member.member_ordinal}. {member.member_name}
                                    {member.sheet_name ? ` · ${member.sheet_name}` : ''}
                                </span>
                                <span className="rounded-full border border-slate-300 px-1.5 py-0.5 text-[10px] dark:border-slate-700">
                                    {member.inferred_object_type.replaceAll('_', ' ')} ·{' '}
                                    {member.schema_status.replaceAll('_', ' ')}
                                </span>
                            </div>
                            <dl className="mt-2 grid gap-x-3 gap-y-1 sm:grid-cols-2">
                                <div>
                                    <dt className="font-medium text-slate-500">Rows / bytes / basis</dt>
                                    <dd>
                                        {member.row_count} rows · {member.byte_size} bytes ·{' '}
                                        {member.object_type_basis.replaceAll('_', ' ')}
                                    </dd>
                                </div>
                                <div>
                                    <dt className="font-medium text-slate-500">Schema completeness</dt>
                                    <dd>
                                        {completeness.validationDetail ?? member.schema_status.replaceAll('_', ' ')}
                                    </dd>
                                </div>
                            </dl>
                            <div className="mt-2 space-y-1 break-all font-mono text-slate-600 dark:text-slate-300">
                                <div>content SHA-256 {member.content_sha256}</div>
                                <div>headers SHA-256 {member.canonical_headers_sha256 ?? 'Unavailable'}</div>
                            </div>
                            <div className="mt-2 grid gap-1 text-slate-600 dark:text-slate-300">
                                <div>
                                    Matched required families:{' '}
                                    {completeness.matchedRequiredFamilies.length > 0
                                        ? completeness.matchedRequiredFamilies.join(', ')
                                        : 'None required'}
                                </div>
                                <div>
                                    Missing required families:{' '}
                                    {completeness.missingRequiredFamilies.length > 0
                                        ? completeness.missingRequiredFamilies.join(', ')
                                        : 'None'}
                                </div>
                                {completeness.canonicalHeadersPreview.length > 0 && (
                                    <div>
                                        Canonical headers preview: {completeness.canonicalHeadersPreview.join(', ')}
                                    </div>
                                )}
                            </div>
                        </li>
                    );
                })}
            </ul>
        </div>
    );
}

function FinalArchiveSupersessionHistory({
    rows,
    currentFinalArchiveBatchId,
    onSelectBatch,
}: {
    rows: FinalArchiveSupersession[];
    currentFinalArchiveBatchId: string | null;
    onSelectBatch: (batchId: string) => void;
}) {
    if (rows.length === 0) return null;
    return (
        <div className="border-t border-slate-200 p-4 dark:border-slate-800">
            <div className="rounded-xl border border-sky-200 bg-sky-50 p-4 dark:border-sky-900 dark:bg-sky-950/20">
                <div className="flex flex-col gap-2 md:flex-row md:items-start md:justify-between">
                    <div>
                        <h3 className="text-sm font-semibold text-sky-950 dark:text-sky-100">
                            Terminal archive immutable lifecycle history
                        </h3>
                        <p className="mt-1 max-w-3xl text-xs leading-5 text-sky-900 dark:text-sky-200">
                            Superseded terminal archives are never deleted or corrected. A replacement is a new
                            immutable archive batch; the exact prior and replacement evidence below remains historical
                            proof.
                        </p>
                    </div>
                    <StatusPill tone="sky">{rows.length} supersession row(s)</StatusPill>
                </div>
                <ul className="mt-4 space-y-4">
                    {rows.map((row) => {
                        const replacementIsCurrent =
                            row.replacement_final_archive_batch_id === currentFinalArchiveBatchId;
                        return (
                            <li
                                key={row.id}
                                className="rounded-xl border border-sky-200 bg-white p-3 dark:border-sky-900 dark:bg-slate-950/50"
                            >
                                <div className="flex flex-col gap-3 lg:flex-row lg:items-start lg:justify-between">
                                    <div className="min-w-0">
                                        <div className="flex flex-wrap items-center gap-2">
                                            <StatusPill tone="amber">Prior archive superseded · immutable</StatusPill>
                                            <StatusPill tone={replacementIsCurrent ? 'green' : 'sky'}>
                                                {replacementIsCurrent
                                                    ? 'Replacement is exact current archive'
                                                    : 'Replacement archive immutable evidence'}
                                            </StatusPill>
                                        </div>
                                        <p className="mt-2 break-all font-mono text-[11px] text-slate-500 dark:text-slate-400">
                                            Supersession {row.id} · created {row.created_at}
                                        </p>
                                    </div>
                                    <div className="flex flex-wrap gap-2">
                                        <button
                                            type="button"
                                            className={buttonSecondary}
                                            onClick={() => onSelectBatch(row.superseded_final_archive_batch_id)}
                                        >
                                            Open superseded archive
                                        </button>
                                        <button
                                            type="button"
                                            className={buttonSecondary}
                                            onClick={() => onSelectBatch(row.replacement_final_archive_batch_id)}
                                        >
                                            Open replacement archive
                                        </button>
                                    </div>
                                </div>
                                <dl className="mt-3 grid gap-3 md:grid-cols-2 xl:grid-cols-3">
                                    <EvidenceLine
                                        label="Superseded archive batch"
                                        value={row.superseded_final_archive_batch_id}
                                        mono
                                    />
                                    <EvidenceLine
                                        label="Replacement archive batch"
                                        value={row.replacement_final_archive_batch_id}
                                        mono
                                    />
                                    <EvidenceLine
                                        label="Failure verification report"
                                        value={`${row.failure_verification_report_id} · SHA-256 ${row.failure_verification_report_sha256}`}
                                        mono
                                    />
                                    <EvidenceLine label="Superseded artifact" value={row.superseded_artifact_id} mono />
                                    <EvidenceLine
                                        label="Replacement artifact"
                                        value={row.replacement_artifact_id}
                                        mono
                                    />
                                    <EvidenceLine
                                        label="Workspace state event"
                                        value={row.workspace_state_event_id}
                                        mono
                                    />
                                    <EvidenceLine
                                        label="Superseded payload SHA-256"
                                        value={row.superseded_payload_sha256}
                                        mono
                                    />
                                    <EvidenceLine
                                        label="Replacement payload SHA-256"
                                        value={row.replacement_payload_sha256}
                                        mono
                                    />
                                    <EvidenceLine label="Correlation" value={row.correlation_id} mono />
                                    <EvidenceLine
                                        label="Superseded canonical snapshot SHA-256"
                                        value={row.superseded_canonical_snapshot_sha256}
                                        mono
                                    />
                                    <EvidenceLine
                                        label="Replacement canonical snapshot SHA-256"
                                        value={row.replacement_canonical_snapshot_sha256}
                                        mono
                                    />
                                    <EvidenceLine
                                        label="Actor evidence"
                                        value={`${row.actor_type} · user ${row.actor_user_id ?? 'unknown'} · capability ${row.actor_capability}`}
                                    />
                                </dl>
                            </li>
                        );
                    })}
                </ul>
            </div>
        </div>
    );
}

export function CutoverPanel({
    slug,
    role,
    canManage,
    detail,
    batches,
    onSelectBatch,
    onBatchChanged,
}: CutoverPanelProps) {
    const { showToast } = useToast();
    const rootBatchId = detail.batch.root_batch_id;
    const authority = detail.workspace_authority;
    const currentFinalArchiveBatchId = authority?.final_archive_batch_id ?? null;
    const chain = useMemo(
        () => chainBatches(batches, rootBatchId, detail.batch, currentFinalArchiveBatchId),
        [batches, currentFinalArchiveBatchId, detail.batch, rootBatchId],
    );
    const archiveBatches = useMemo(
        () => finalArchiveBatches(batches, rootBatchId, detail.batch),
        [batches, detail.batch, rootBatchId],
    );
    const isPostFlip =
        authority?.current_authoritative_system === 'books' &&
        authority.migration_interaction_mode === 'books_authoritative';
    const isFrozen =
        authority?.current_authoritative_system === 'quickbooks_online' &&
        authority.migration_interaction_mode === 'cutover_frozen' &&
        authority.parallel_run_write_policy === 'hard_read_only';
    const isShadow =
        authority?.current_authoritative_system === 'quickbooks_online' &&
        authority.migration_interaction_mode === 'quickbooks_authoritative_shadow' &&
        authority.parallel_run_write_policy === 'hard_read_only';
    const ownerOrAccountant = role === 'owner' || role === 'accountant';
    const batchActor = cutoverBatchActorRole(role);
    const owner = role === 'owner';

    const [chainDetails, setChainDetails] = useState<Record<string, CutoverBatchDetail>>({});
    const [reportLists, setReportLists] = useState<Record<string, VerificationReportSummary[]>>({});
    const [reportDetails, setReportDetails] = useState<Record<string, VerificationReportDetail>>({});
    const [evidenceLoading, setEvidenceLoading] = useState(false);
    const [evidenceError, setEvidenceError] = useState<string | null>(null);
    const [actionRunning, setActionRunning] = useState<string | null>(null);
    const [actionError, setActionError] = useState<string | null>(null);
    const [archiveFile, setArchiveFile] = useState<File | null>(null);
    const [statementValues, setStatementValues] = useState<Record<string, string>>({});
    const [restoreOwner, setRestoreOwner] = useState('');
    const [rollbackAuthority, setRollbackAuthority] = useState('');
    const [restoreSteps, setRestoreSteps] = useState('');
    const [verificationChecklist, setVerificationChecklist] = useState('');
    const [cutoffDate, setCutoffDate] = useState('');
    const [commitOpen, setCommitOpen] = useState(false);
    const [confirmationText, setConfirmationText] = useState('');
    const [commitNonce, setCommitNonce] = useState<string | null>(null);
    const [replacementFile, setReplacementFile] = useState<File | null>(null);
    const [replacementOpen, setReplacementOpen] = useState(false);
    const [replacementConfirmation, setReplacementConfirmation] = useState('');
    const [replacementIdempotencyKey, setReplacementIdempotencyKey] = useState<string | null>(null);
    const keyRef = useRef<Record<string, string>>({});
    const evidenceRequest = useRef(0);

    const keyFor = useCallback((scope: string) => {
        keyRef.current[scope] ??= idempotencyKey(scope);
        return keyRef.current[scope];
    }, []);

    const resetKey = useCallback((scope: string) => {
        delete keyRef.current[scope];
    }, []);

    const detailFor = useCallback(
        (batchId: string | null | undefined) => {
            if (!batchId) return null;
            if (detail.batch.id === batchId) return detail;
            return chainDetails[batchId] ?? null;
        },
        [chainDetails, detail],
    );

    const archiveDetail = detailFor(chain.finalArchive?.id);
    const cutoverDetail = detailFor(chain.cutover?.id);
    const cutoverReadyReportId = cutoverDetail ? readyReportIdFromEvents(cutoverDetail.batch_events) : null;
    const passedArchiveReport = chain.finalArchive?.id
        ? latestPassedFinalVerification(reportLists[chain.finalArchive.id] ?? [])
        : null;
    const selectedArchiveReport =
        detail.batch.batch_kind === 'final_archive'
            ? latestFinalVerification(reportLists[detail.batch.id] ?? [])
            : null;
    const currentArchivePassedReportIds = chain.finalArchive?.id
        ? (reportLists[chain.finalArchive.id] ?? [])
              .filter(
                  (report) =>
                      report.verification_type === 'final_cutover_verification' && report.overall_result === 'passed',
              )
              .map((report) => report.id)
        : [];
    const cutoverLatestReport = chain.cutover?.id ? latestFinalVerification(reportLists[chain.cutover.id] ?? []) : null;
    const cutoverReadyReport =
        cutoverReadyReportId && chain.cutover?.id
            ? ((reportLists[chain.cutover.id] ?? []).find((report) => report.id === cutoverReadyReportId) ?? null)
            : null;
    const checklistReportId = cutoverReadyReportId ?? cutoverLatestReport?.id ?? null;
    const checklistDetail = checklistReportId ? (reportDetails[checklistReportId] ?? null) : null;
    const selectedArchiveReportDetail = selectedArchiveReport
        ? (reportDetails[selectedArchiveReport.id] ?? null)
        : null;
    const selectedArchiveRecovery = terminalArchiveRecoveryEvidence(
        detail.batch.batch_kind === 'final_archive' ? (reportLists[detail.batch.id] ?? []) : [],
        reportDetails,
    );
    const supersessionRows = useMemo(() => {
        const rows = new Map<string, FinalArchiveSupersession>();
        for (const batchDetail of [detail, ...Object.values(chainDetails)]) {
            for (const row of batchDetail.cutover_evidence?.final_archive_supersessions ?? []) {
                rows.set(row.id, row);
            }
        }
        return [...rows.values()].sort((left, right) => left.created_at.localeCompare(right.created_at));
    }, [chainDetails, detail]);
    const selectedArchiveIsCurrent =
        detail.batch.batch_kind === 'final_archive' && detail.batch.id === currentFinalArchiveBatchId;
    const selectedArchiveIsSuperseded =
        detail.batch.batch_kind === 'final_archive' &&
        supersessionRows.some((row) => row.superseded_final_archive_batch_id === detail.batch.id);
    const activeCriticalTerminalExceptions = selectedArchiveRecovery?.activeCriticalExceptions ?? [];
    const terminalRecoveryRequired = Boolean(selectedArchiveIsCurrent && selectedArchiveRecovery && !isPostFlip);
    const reportDetailLoading = evidenceLoading;
    const reportDetailError = evidenceError;

    const loadEvidence = useCallback(async () => {
        const batchIds = [
            ...new Set(
                [...archiveBatches.map((batch) => batch.id), chain.cutover?.id].filter((id): id is string =>
                    Boolean(id),
                ),
            ),
        ];
        if (!slug || batchIds.length === 0) {
            setChainDetails({});
            setReportLists({});
            setReportDetails({});
            setEvidenceError(null);
            setEvidenceLoading(false);
            return;
        }
        const request = ++evidenceRequest.current;
        setEvidenceLoading(true);
        setEvidenceError(null);
        try {
            const nextDetails: Record<string, CutoverBatchDetail> = {};
            const nextLists: Record<string, VerificationReportSummary[]> = {};
            for (const batchId of batchIds) {
                const [batchDetail, listBody] = await Promise.all([
                    fetchJson<CutoverBatchDetail>(
                        slug,
                        `/migration/batches/${batchId}`,
                        'Could not load cutover evidence',
                    ),
                    fetchJson<{ reports: VerificationReportSummary[] }>(
                        slug,
                        `/migration/batches/${batchId}/verification-reports`,
                        'Could not load final verification reports',
                    ),
                ]);
                nextDetails[batchId] = batchDetail;
                nextLists[batchId] = listBody.reports ?? [];
            }
            const reportIds = new Set<string>();
            for (const batchId of batchIds) {
                const batchDetail = nextDetails[batchId];
                const reports = nextLists[batchId] ?? [];
                const readyId = readyReportIdFromEvents(batchDetail.batch_events);
                const latest = latestFinalVerification(reports);
                if (readyId) reportIds.add(readyId);
                if (latest) reportIds.add(latest.id);
                if (archiveBatches.some((batch) => batch.id === batchId)) {
                    for (const report of reports) {
                        if (report.verification_type === 'final_cutover_verification') reportIds.add(report.id);
                    }
                }
            }
            const nextReportDetails: Record<string, VerificationReportDetail> = {};
            for (const reportId of reportIds) {
                nextReportDetails[reportId] = await fetchJson<VerificationReportDetail>(
                    slug,
                    `/migration/verification-reports/${reportId}`,
                    'Could not load exact final verification evidence',
                );
            }
            if (request !== evidenceRequest.current) return;
            setChainDetails(nextDetails);
            setReportLists(nextLists);
            setReportDetails(nextReportDetails);
        } catch (error) {
            if (request !== evidenceRequest.current) return;
            setEvidenceError(error instanceof Error ? error.message : 'Could not load exact cutover evidence');
        } finally {
            if (request === evidenceRequest.current) setEvidenceLoading(false);
        }
    }, [archiveBatches, chain.cutover?.id, slug]);

    useEffect(() => {
        void loadEvidence();
    }, [loadEvidence]);

    const refreshAll = useCallback(async () => {
        await Promise.all([onBatchChanged(), loadEvidence()]);
    }, [loadEvidence, onBatchChanged]);

    const runAction = useCallback(
        async <T,>(
            key: string,
            action: () => Promise<{ status: number; body: T }>,
            successMessage: (body: T, replay: boolean) => string,
            replayValue: (body: T) => boolean,
        ) => {
            setActionRunning(key);
            setActionError(null);
            try {
                const result = await action();
                const replay = replayValue(result.body);
                await refreshAll();
                showToast(successMessage(result.body, replay), { icon: replay ? 'info' : 'success' });
                return result.body;
            } catch (error) {
                await refreshAll();
                setActionError(error instanceof Error ? error.message : 'Cutover action failed');
                return null;
            } finally {
                setActionRunning(null);
            }
        },
        [refreshAll, showToast],
    );

    const startCutover = async () => {
        if (!chain.root) return;
        const scope = `cutover-start-${chain.root.id}`;
        await runAction(
            'start-cutover',
            () =>
                postJson<{ cutover: { cutover_batch_id: string; idempotent_replay: boolean } }>(
                    slug,
                    '/migration/cutover',
                    { root_batch_id: chain.root!.id, idempotency_key: keyFor(scope) },
                    'Could not start final cutover freeze',
                ),
            (body, replay) =>
                replay
                    ? 'Exact cutover-start replay loaded; no duplicate freeze was recorded'
                    : `Cutover freeze started for batch ${shortId(body.cutover.cutover_batch_id)}`,
            (body) => body.cutover.idempotent_replay,
        );
    };

    const importArchive = async () => {
        if (!archiveFile || !chain.root) return;
        if (!archiveFileSupported(archiveFile.name)) {
            setActionError('Terminal archive must be a QuickBooks ZIP or XLSX export.');
            return;
        }
        const contentBase64 = await fileToBase64(archiveFile);
        const scope = `final-archive-${chain.root.id}-${archiveFile.name}-${archiveFile.size}-${archiveFile.lastModified}`;
        await runAction(
            'import-archive',
            () =>
                postJson<{ final_archive_import: { batch_id: string; idempotent_replay: boolean } }>(
                    slug,
                    `/migration/batches/${chain.root!.id}/final-archive-import`,
                    {
                        filename: archiveFile.name,
                        content_type: archiveFile.type || null,
                        content_base64: contentBase64,
                        idempotency_key: keyFor(scope),
                    },
                    'Terminal archive import failed',
                ),
            (body, replay) =>
                replay
                    ? 'Exact terminal-archive import replay loaded; no duplicate archive was recorded'
                    : `Terminal archive imported as batch ${shortId(body.final_archive_import.batch_id)}`,
            (body) => body.final_archive_import.idempotent_replay,
        );
    };

    const replacementScopeFor = useCallback(
        (file: File) =>
            terminalArchiveReplacementKeyScope({
                rootBatchId: detail.batch.root_batch_id,
                supersededBatchId: detail.batch.id,
                filename: file.name,
                size: file.size,
                lastModified: file.lastModified,
            }),
        [detail.batch.id, detail.batch.root_batch_id],
    );

    const openReplacement = () => {
        if (!replacementFile || !terminalRecoveryRequired) return;
        const scope = replacementScopeFor(replacementFile);
        if (!scope) return;
        setReplacementConfirmation('');
        setReplacementIdempotencyKey(keyFor(scope));
        setReplacementOpen(true);
    };

    const importArchiveSupersession = async () => {
        if (!replacementFile || !terminalRecoveryRequired || !canManage || !ownerOrAccountant) return;
        if (!archiveFileSupported(replacementFile.name)) {
            setActionError('Replacement terminal archive must be a QuickBooks ZIP or XLSX export.');
            return;
        }
        const scope = replacementScopeFor(replacementFile);
        if (!scope) return;
        const stableKey = replacementIdempotencyKey ?? keyFor(scope);
        const contentBase64 = await fileToBase64(replacementFile);
        const result = await runAction(
            'replace-terminal-archive',
            () =>
                postJson<{
                    final_archive_supersession: {
                        batch_id: string;
                        artifact_id: string;
                        payload_sha256: string;
                        canonical_snapshot_sha256: string;
                        supersession_id: string | null;
                        supersession_event_id: string | null;
                        idempotent_replay: boolean;
                    };
                }>(
                    slug,
                    `/migration/batches/${detail.batch.root_batch_id}/final-archive-supersession`,
                    {
                        filename: replacementFile.name,
                        content_type: replacementFile.type || null,
                        content_base64: contentBase64,
                        superseded_final_archive_batch_id: detail.batch.id,
                        idempotency_key: stableKey,
                    },
                    'Terminal archive replacement supersession failed',
                ),
            (body, replay) =>
                replay
                    ? `Exact terminal-archive replacement replay reconciled to batch ${shortId(body.final_archive_supersession.batch_id)}; no duplicate immutable evidence was recorded`
                    : `Replacement terminal archive recorded as new immutable batch ${shortId(body.final_archive_supersession.batch_id)}`,
            (body) => body.final_archive_supersession.idempotent_replay,
        );
        if (result) {
            setReplacementOpen(false);
            setReplacementFile(null);
            setReplacementConfirmation('');
            onSelectBatch(result.final_archive_supersession.batch_id);
        }
    };

    const runFinalVerification = async (batchId: string, kind: 'archive' | 'cutover') => {
        const scope = `verify-${kind}-${batchId}`;
        const result = await runAction(
            `verify-${batchId}`,
            () =>
                postJson<{
                    verification: { verification_report_id?: string; report_id?: string; idempotent_replay: boolean };
                }>(
                    slug,
                    `/migration/batches/${batchId}/final-cutover-verification`,
                    { idempotency_key: keyFor(scope) },
                    'Final cutover verification failed',
                ),
            (_body, replay) =>
                replay
                    ? 'Exact final-verification replay loaded; no duplicate report was recorded'
                    : 'Final cutover verification report recorded from backend evidence',
            (body) => body.verification.idempotent_replay,
        );
        if (result) resetKey(scope);
    };

    const submitAttestation = async (
        batchId: string,
        attestationType: string,
        evidence: Record<string, unknown>,
        boundArtifactId?: string | null,
        boundReportId?: string | null,
    ) => {
        const statement = (statementValues[attestationType] ?? '').trim();
        const stableKey = await cutoverAttestationIdempotencyKey({
            batchId,
            attestationType,
            statement,
            evidenceJson: evidence,
            boundArtifactId: boundArtifactId ?? null,
            boundReportId: boundReportId ?? null,
        });
        await runAction(
            `attest-${attestationType}`,
            () =>
                postJson<{ attestation: { exact_evidence_sha256: string; idempotent_replay: boolean } }>(
                    slug,
                    `/migration/batches/${batchId}/cutover-attestations`,
                    {
                        attestation_type: attestationType,
                        statement,
                        evidence_json: evidence,
                        bound_artifact_id: boundArtifactId ?? null,
                        bound_verification_report_id: boundReportId ?? null,
                        idempotency_key: stableKey,
                    },
                    'Cutover attestation failed',
                ),
            (body, replay) =>
                replay
                    ? 'Exact attestation replay loaded; no duplicate signoff was recorded'
                    : `Immutable attestation recorded with evidence hash ${body.attestation.exact_evidence_sha256.slice(0, 12)}…`,
            (body) => body.attestation.idempotent_replay,
        );
    };

    const requiredCurrentAttestations = [
        ['cutoff_no_quickbooks_writes', 'cutoff acknowledgment'],
        ['tax_bir_currency_signoff', 'tax/BIR/currency signoff'],
        ['bank_reconciliation_report_only_signoff', 'bank/reconciliation report-only signoff'],
    ] as const;
    const currentArchiveArtifactId = archiveDetail?.artifact?.id ?? null;
    const currentArchivePayloadSha256 = archiveDetail?.artifact?.payload_sha256 ?? null;
    const missingCurrentAttestations = requiredCurrentAttestations
        .filter(
            ([type]) =>
                !cutoverDetail ||
                !currentArchiveAttestation(
                    cutoverDetail,
                    type,
                    currentArchiveArtifactId,
                    currentArchivePayloadSha256,
                    currentArchivePassedReportIds,
                ),
        )
        .map(([, label]) => label);

    const eligibility = commitEligibility({
        canManage,
        ownerOrAccountant,
        batchStatus: cutoverDetail?.batch.status ?? chain.cutover?.status ?? '',
        readyReportId: cutoverReadyReportId,
        report: cutoverReadyReport,
        reportDetailLoading,
        reportDetailError,
        evidenceLoading,
        evidenceError,
        archiveMemberCount: archiveDetail?.cutover_evidence?.final_archive_members.length ?? 0,
        missingCurrentAttestations,
        isPostFlip,
    });
    const rows = checklistRows(checklistDetail);
    const selectedIsRoot = detail.batch.id === rootBatchId;
    const selectedIsArchive = detail.batch.batch_kind === 'final_archive';
    const selectedIsCutover = detail.batch.batch_kind === 'cutover';
    const archiveVerificationEligible = Boolean(
        selectedIsArchive &&
        selectedArchiveIsCurrent &&
        !selectedArchiveIsSuperseded &&
        detail.batch.status === 'verifying' &&
        !isPostFlip,
    );
    const startEligible = Boolean(
        selectedIsRoot &&
        canManage &&
        ownerOrAccountant &&
        isShadow &&
        detail.batch.status === 'parallel_running' &&
        !chain.cutover &&
        !isPostFlip,
    );
    const importEligible = Boolean(
        selectedIsRoot &&
        canManage &&
        batchActor &&
        isFrozen &&
        chain.cutover &&
        archiveBatches.length === 0 &&
        !isPostFlip,
    );
    const cutoffEvidenceDate = cutoffDate || detail.batch.cutoff_date;

    const openCommit = () => {
        setConfirmationText('');
        setCommitNonce(idempotencyKey(`cutover-commit-${chain.cutover?.id ?? 'unknown'}`));
        setCommitOpen(true);
    };

    const commitCutover = async () => {
        if (!chain.cutover || !cutoverReadyReportId || !commitNonce) return;
        const result = await runAction(
            'commit-cutover',
            () =>
                postJson<{
                    cutover_commit: {
                        authoritative_system: string;
                        migration_interaction_mode: string;
                        batch_status: string;
                        idempotent_replay: boolean;
                    };
                }>(
                    slug,
                    `/migration/batches/${chain.cutover!.id}/cutover-commit`,
                    { nonce: commitNonce, final_verification_report_id: cutoverReadyReportId },
                    'Irreversible cutover commit failed',
                ),
            (_body, replay) =>
                replay
                    ? 'Exact cutover-commit replay loaded; no duplicate authority flip was recorded'
                    : 'Backend state refreshed: Books is now authoritative',
            (body) => body.cutover_commit.idempotent_replay,
        );
        if (
            result &&
            result.cutover_commit.authoritative_system === 'books' &&
            result.cutover_commit.migration_interaction_mode === 'books_authoritative' &&
            result.cutover_commit.batch_status === 'cutover_committed'
        ) {
            setCommitOpen(false);
        } else if (result) {
            setActionError('Backend response did not confirm the exact Books-authoritative post-flip state.');
        }
    };

    const chainCard = (label: string, batch: CutoverBatchSummary | null, empty: string) => (
        <div className="rounded-xl bg-slate-50 p-3 dark:bg-slate-950/60">
            <div className="flex items-start justify-between gap-3">
                <div className="min-w-0">
                    <h3 className="text-xs font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
                        {label}
                    </h3>
                    {batch ? (
                        <>
                            <p className="mt-1 break-all font-mono text-xs text-slate-800 dark:text-slate-200">
                                {batch.id}
                            </p>
                            <p className="mt-1 text-sm font-medium text-slate-900 dark:text-slate-100">
                                {titleize(batch.status)}
                            </p>
                        </>
                    ) : (
                        <p className="mt-2 text-sm text-slate-500 dark:text-slate-400">{empty}</p>
                    )}
                </div>
                {batch && batch.id !== detail.batch.id && (
                    <button type="button" className={buttonSecondary} onClick={() => onSelectBatch(batch.id)}>
                        Open
                    </button>
                )}
            </div>
        </div>
    );

    const signedAttestation = (attestation: CutoverAttestation, label: string) => (
        <div className="rounded-xl border border-emerald-200 bg-emerald-50 p-3 text-sm text-emerald-950 dark:border-emerald-900 dark:bg-emerald-950/30 dark:text-emerald-100">
            <div className="flex items-start gap-2">
                <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0" />
                <div className="min-w-0">
                    <strong>{label} recorded against the exact current archive evidence.</strong>
                    <span className="block break-all font-mono text-xs">
                        Exact evidence SHA-256: {attestation.exact_evidence_sha256}
                    </span>
                    <span className="block break-all font-mono text-xs">
                        Artifact {attestation.bound_artifact_id ?? 'unbound'} · report{' '}
                        {attestation.bound_verification_report_id ??
                            (typeof attestation.evidence_json.final_archive_verification_report_id === 'string'
                                ? attestation.evidence_json.final_archive_verification_report_id
                                : 'unbound')}
                    </span>
                </div>
            </div>
        </div>
    );

    const staleAttestationHistory = (rows: CutoverAttestation[]) => {
        if (rows.length === 0) return null;
        return (
            <div className="rounded-xl border border-amber-200 bg-amber-50 p-3 text-xs leading-5 text-amber-950 dark:border-amber-900 dark:bg-amber-950/30 dark:text-amber-100">
                <strong>Prior immutable attestation history is not current replacement evidence.</strong>
                <ul className="mt-2 space-y-2">
                    {rows.map((attestation) => (
                        <li key={attestation.id} className="break-all font-mono">
                            {attestation.exact_evidence_sha256} · artifact {attestation.bound_artifact_id ?? 'unbound'}{' '}
                            · report{' '}
                            {attestation.bound_verification_report_id ??
                                (typeof attestation.evidence_json.final_archive_verification_report_id === 'string'
                                    ? attestation.evidence_json.final_archive_verification_report_id
                                    : 'unbound')}
                        </li>
                    ))}
                </ul>
            </div>
        );
    };

    const attestationForm = (
        batchDetail: CutoverBatchDetail,
        type: string,
        label: string,
        description: string,
        ownerOnly = false,
    ) => {
        const evidenceArtifact = archiveDetail?.artifact ?? null;
        const archiveHash = evidenceArtifact?.payload_sha256 ?? null;
        const archiveMembers = archiveDetail?.cutover_evidence?.final_archive_members ?? [];
        const isRunbook = type === 'archive_restore_runbook';
        const isCutoff = type === 'cutoff_no_quickbooks_writes';
        const isArchiveScoped = type === 'terminal_inventory_owner' || isRunbook;
        const applicableReportIds = isArchiveScoped ? [] : currentArchivePassedReportIds;
        const currentAttestation = currentArchiveAttestation(
            batchDetail,
            type,
            evidenceArtifact?.id ?? null,
            archiveHash,
            applicableReportIds,
        );
        const historicalAttestations = staleArchiveAttestations(
            batchDetail,
            type,
            evidenceArtifact?.id ?? null,
            archiveHash,
            applicableReportIds,
        );
        const history = staleAttestationHistory(historicalAttestations);
        const mode = attestationFormMode({
            hasCurrentAttestation: Boolean(currentAttestation),
            isPostFlip,
            batchStatuses: [batchDetail.batch.status, chain.cutover?.status, cutoverDetail?.batch.status],
        });
        if (mode === 'signed' && currentAttestation) {
            return (
                <div className="space-y-3">
                    {signedAttestation(currentAttestation, label)}
                    {history}
                </div>
            );
        }
        if (mode === 'read_only') {
            return (
                <div className="rounded-xl border border-slate-200 p-3 dark:border-slate-800">
                    <h4 className="text-sm font-semibold text-slate-950 dark:text-slate-50">{label}</h4>
                    <p className="mt-1 text-xs leading-5 text-slate-600 dark:text-slate-400">
                        Final cutover is already committed. Attestation evidence is immutable and read-only; no new
                        signoff can be recorded here.
                    </p>
                    {history ?? (
                        <p className="mt-2 rounded-lg bg-slate-50 p-2 text-xs text-slate-600 dark:bg-slate-950/60 dark:text-slate-300">
                            No immutable attestation of this type was recorded before commit.
                        </p>
                    )}
                </div>
            );
        }
        const requiresPassedReport = !isArchiveScoped;
        const disabled =
            !canManage ||
            !ownerOrAccountant ||
            evidenceLoading ||
            evidenceError !== null ||
            (ownerOnly && !owner) ||
            actionRunning !== null ||
            !(statementValues[type] ?? '').trim() ||
            !evidenceArtifact ||
            archiveMembers.length === 0 ||
            (isRunbook &&
                (!restoreOwner.trim() ||
                    !rollbackAuthority.trim() ||
                    !restoreSteps.trim() ||
                    !verificationChecklist.trim() ||
                    !archiveHash)) ||
            (requiresPassedReport && !passedArchiveReport);
        return (
            <div className="rounded-xl border border-slate-200 p-3 dark:border-slate-800">
                <h4 className="text-sm font-semibold text-slate-950 dark:text-slate-50">{label}</h4>
                <p className="mt-1 text-xs leading-5 text-slate-600">{description}</p>
                {history}
                {requiresPassedReport && !passedArchiveReport && (
                    <p className="mt-2 rounded-lg border border-amber-200 bg-amber-50 p-2 text-xs leading-5 text-amber-900 dark:border-amber-900 dark:bg-amber-950/30 dark:text-amber-100">
                        A passed verification report for the exact current terminal archive is required before this
                        signoff can be recorded.
                    </p>
                )}
                {evidenceArtifact && (
                    <p className="mt-2 break-all rounded-lg bg-slate-50 p-2 font-mono text-[11px] text-slate-600 dark:bg-slate-950/60 dark:text-slate-300">
                        Bound terminal archive artifact: {evidenceArtifact?.id ?? 'Unavailable'} · SHA-256 {archiveHash}
                    </p>
                )}
                {isCutoff && (
                    <div className="mt-3 grid gap-3 sm:grid-cols-2">
                        <div>
                            <label htmlFor={`${type}-date`} className={labelClass}>
                                Cutoff date/time evidence
                            </label>
                            <input
                                id={`${type}-date`}
                                className={inputClass}
                                value={cutoffEvidenceDate}
                                onChange={(event) => setCutoffDate(event.target.value)}
                            />
                        </div>
                        <div className="text-xs leading-5 text-slate-500 dark:text-slate-400">
                            Bound final-archive report:{' '}
                            <span className="break-all font-mono">{passedArchiveReport?.id ?? 'Unavailable'}</span>
                        </div>
                    </div>
                )}
                {!isArchiveScoped && !isCutoff && passedArchiveReport && (
                    <p className="mt-2 break-all rounded-lg bg-slate-50 p-2 font-mono text-[11px] text-slate-600 dark:bg-slate-950/60 dark:text-slate-300">
                        Bound final-archive report: {passedArchiveReport.id} · SHA-256{' '}
                        {passedArchiveReport.report_sha256}
                    </p>
                )}
                {isRunbook && (
                    <div className="mt-3 grid gap-3 md:grid-cols-2">
                        <div>
                            <label htmlFor="restore-owner" className={labelClass}>
                                Restore owner
                            </label>
                            <input
                                id="restore-owner"
                                className={inputClass}
                                value={restoreOwner}
                                onChange={(event) => setRestoreOwner(event.target.value)}
                            />
                        </div>
                        <div>
                            <label htmlFor="rollback-authority" className={labelClass}>
                                Rollback decision authority
                            </label>
                            <input
                                id="rollback-authority"
                                className={inputClass}
                                value={rollbackAuthority}
                                onChange={(event) => setRollbackAuthority(event.target.value)}
                            />
                        </div>
                        <div>
                            <label htmlFor="restore-steps" className={labelClass}>
                                Restore steps, one per line
                            </label>
                            <textarea
                                id="restore-steps"
                                className={cx(inputClass, 'min-h-24')}
                                value={restoreSteps}
                                onChange={(event) => setRestoreSteps(event.target.value)}
                            />
                        </div>
                        <div>
                            <label htmlFor="verification-checklist" className={labelClass}>
                                Verification checklist, one per line
                            </label>
                            <textarea
                                id="verification-checklist"
                                className={cx(inputClass, 'min-h-24')}
                                value={verificationChecklist}
                                onChange={(event) => setVerificationChecklist(event.target.value)}
                            />
                        </div>
                    </div>
                )}
                <label htmlFor={`${type}-statement`} className={cx(labelClass, 'mt-3')}>
                    Explicit signer statement
                </label>
                <textarea
                    id={`${type}-statement`}
                    className={cx(inputClass, 'min-h-20')}
                    value={statementValues[type] ?? ''}
                    onChange={(event) => setStatementValues((current) => ({ ...current, [type]: event.target.value }))}
                    placeholder="Type the exact responsibility you are accepting"
                />
                {ownerOnly && !owner && (
                    <p className="mt-2 text-xs text-amber-700 dark:text-amber-300">
                        Workspace owner capability is required.
                    </p>
                )}
                <button
                    type="button"
                    className={cx(buttonPrimary, 'mt-3')}
                    disabled={disabled}
                    onClick={() => {
                        const evidence: Record<string, unknown> = {};
                        if (archiveHash) evidence.archive_payload_sha256 = archiveHash;
                        if (isRunbook) {
                            evidence.restore_owner = restoreOwner.trim();
                            evidence.rollback_decision_authority = rollbackAuthority.trim();
                            evidence.restore_steps = restoreSteps
                                .split('\n')
                                .map((line) => line.trim())
                                .filter(Boolean);
                            evidence.verification_checklist = verificationChecklist
                                .split('\n')
                                .map((line) => line.trim())
                                .filter(Boolean);
                        }
                        if (isCutoff) evidence.cutoff_date = cutoffEvidenceDate;
                        if (type === 'cutoff_no_quickbooks_writes' || type === 'tax_bir_currency_signoff') {
                            evidence.archive_payload_sha256 = archiveDetail?.artifact?.payload_sha256 ?? null;
                            evidence.final_archive_verification_report_id = passedArchiveReport?.id ?? null;
                            evidence.comparison_epoch = authority?.comparison_epoch ?? null;
                        }
                        if (type === 'bank_reconciliation_report_only_signoff') {
                            evidence.archive_payload_sha256 = archiveDetail?.artifact?.payload_sha256 ?? null;
                            evidence.final_archive_verification_report_id = passedArchiveReport?.id ?? null;
                            evidence.reconciliation_evidence_basis =
                                'report_only_or_not_applicable_no_fabricated_matches';
                        }
                        void submitAttestation(
                            batchDetail.batch.id,
                            type,
                            evidence,
                            evidenceArtifact?.id ?? null,
                            isArchiveScoped ? null : (passedArchiveReport?.id ?? null),
                        );
                    }}
                >
                    {actionRunning === `attest-${type}` && <Loader2 className="h-4 w-4 animate-spin" />}
                    Record immutable attestation
                </button>
            </div>
        );
    };

    return (
        <section className="overflow-hidden rounded-2xl border border-slate-200 bg-white shadow-sm dark:border-slate-800 dark:bg-slate-900">
            <div className="border-b border-slate-200 p-4 dark:border-slate-800">
                <div className="flex flex-col gap-4 xl:flex-row xl:items-start xl:justify-between">
                    <div>
                        <div className="flex flex-wrap items-center gap-2">
                            <h2 className="text-base font-semibold text-slate-950 dark:text-slate-50">Final cutover</h2>
                            {isPostFlip ? (
                                <StatusPill tone="green">Books authoritative</StatusPill>
                            ) : isFrozen ? (
                                <StatusPill tone="amber">Cutover frozen · hard read-only</StatusPill>
                            ) : isShadow ? (
                                <StatusPill tone="sky">QuickBooks authoritative shadow</StatusPill>
                            ) : (
                                <StatusPill tone="slate">Cutover not eligible</StatusPill>
                            )}
                            {authority && <StatusPill tone="slate">Epoch {authority.comparison_epoch}</StatusPill>}
                        </div>
                        <p className="mt-1 max-w-3xl text-sm leading-6 text-slate-600 dark:text-slate-300">
                            {isPostFlip
                                ? 'Books is authoritative. QuickBooks remains immutable archive evidence only; no write-back synchronization or automated reverse sync exists.'
                                : 'Final cutover is irreversible. Actions stay disabled while exact backend evidence is loading, unavailable, stale, or incomplete.'}
                        </p>
                    </div>
                    <button
                        type="button"
                        className={buttonSecondary}
                        onClick={() => void loadEvidence()}
                        disabled={evidenceLoading}
                    >
                        <RefreshCw className={cx('h-4 w-4', evidenceLoading && 'animate-spin')} /> Refresh exact
                        evidence
                    </button>
                </div>
                {evidenceLoading && (
                    <p className="mt-3 flex items-center gap-2 rounded-lg border border-sky-200 bg-sky-50 p-3 text-sm text-sky-900 dark:border-sky-900 dark:bg-sky-950/30 dark:text-sky-100">
                        <Loader2 className="h-4 w-4 animate-spin" /> Loading exact archive, verification, and
                        attestation evidence…
                    </p>
                )}
                {(evidenceError || actionError) && (
                    <p
                        role="alert"
                        className="mt-3 rounded-lg border border-red-200 bg-red-50 p-3 text-sm text-red-800 dark:border-red-900 dark:bg-red-950/30 dark:text-red-200"
                    >
                        {evidenceError ?? actionError}
                    </p>
                )}
                {!isShadow && !isFrozen && !isPostFlip && (
                    <p className="mt-3 rounded-lg border border-slate-200 bg-slate-50 p-3 text-sm text-slate-600 dark:border-slate-800 dark:bg-slate-950/40 dark:text-slate-300">
                        Cutover is blocked in the current authority state. The backend requires exactly one active
                        hard-read-only QuickBooks shadow candidate before freeze.
                    </p>
                )}
            </div>

            <div className="grid gap-3 p-4 lg:grid-cols-3">
                {chainCard(
                    'Root migration',
                    chain.root ?? (detail.batch.id === rootBatchId ? detail.batch : null),
                    'Root batch unavailable',
                )}
                {chainCard(
                    'Terminal archive',
                    chain.finalArchive,
                    archiveBatches.length === 0
                        ? 'No terminal archive imported'
                        : 'Exact current terminal archive unavailable in authority evidence',
                )}
                {chainCard('Cutover batch', chain.cutover, 'No cutover freeze started')}
            </div>

            <FinalArchiveSupersessionHistory
                rows={supersessionRows}
                currentFinalArchiveBatchId={currentFinalArchiveBatchId}
                onSelectBatch={onSelectBatch}
            />

            <div className="border-t border-slate-200 p-4 dark:border-slate-800">
                {isPostFlip && (
                    <div className="mb-4 rounded-xl border border-emerald-200 bg-emerald-50 p-4 text-sm text-emerald-950 dark:border-emerald-900 dark:bg-emerald-950/30 dark:text-emerald-100">
                        <div className="flex flex-col gap-3 md:flex-row md:items-start md:justify-between">
                            <div>
                                <div className="flex items-center gap-2 font-semibold">
                                    <ShieldCheck className="h-4 w-4" /> Post-flip evidence remains available
                                </div>
                                <p className="mt-1 max-w-2xl text-xs leading-5">
                                    Operational writes are unblocked in Books. The archive, verification report,
                                    attestations, and authority evidence below remain immutable historical proof;
                                    rollback is an archive-and-restore operational runbook, not synchronization.
                                </p>
                            </div>
                            <button
                                type="button"
                                className={buttonSecondary}
                                onClick={() =>
                                    document
                                        .getElementById('migration-verification-panel')
                                        ?.scrollIntoView({ behavior: 'smooth' })
                                }
                            >
                                Open verification evidence
                            </button>
                        </div>
                    </div>
                )}

                {selectedIsRoot && !isPostFlip && (
                    <div className="grid gap-4 xl:grid-cols-2">
                        <div className="rounded-xl border border-slate-200 p-4 dark:border-slate-800">
                            <h3 className="flex items-center gap-2 text-sm font-semibold text-slate-950 dark:text-slate-50">
                                <LockKeyhole className="h-4 w-4" /> Start final cutover freeze
                            </h3>
                            <p className="mt-1 text-xs leading-5 text-slate-600 dark:text-slate-300">
                                Freezing is the point of no convenient return: Books remains hard read-only while
                                terminal archive evidence and signoffs are produced. The backend rejects missing Q4
                                proof or unsafe exceptions. It also rejects the start while rows of the later QuickBooks
                                files are not in Books. Books cannot yet take over rows that are entered in QuickBooks
                                after the import, so QuickBooks stays the official record until then.
                            </p>
                            <button
                                type="button"
                                className={cx(buttonPrimary, 'mt-3')}
                                disabled={!startEligible || actionRunning !== null}
                                onClick={() => void startCutover()}
                            >
                                {actionRunning === 'start-cutover' && <Loader2 className="h-4 w-4 animate-spin" />}
                                Start final cutover freeze
                            </button>
                            {!startEligible && (
                                <p className="mt-2 text-xs text-slate-500 dark:text-slate-400">
                                    Available only on the active parallel-running root while the workspace is in exact
                                    hard-read-only shadow state and no cutover batch exists.
                                </p>
                            )}
                        </div>
                        <div className="rounded-xl border border-slate-200 p-4 dark:border-slate-800">
                            <h3 className="flex items-center gap-2 text-sm font-semibold text-slate-950 dark:text-slate-50">
                                <FileArchive className="h-4 w-4" /> Import terminal QuickBooks archive
                            </h3>
                            <p className="mt-1 text-xs leading-5 text-slate-600 dark:text-slate-300">
                                This is terminal evidence intake, not another delta refresh. External totality is never
                                claimed; exact immutable member and payload hashes are verified instead.
                            </p>
                            <input
                                aria-label="Terminal QuickBooks archive file"
                                type="file"
                                accept=".zip,.xlsx"
                                className="mt-3 block w-full text-sm file:mr-3 file:rounded-lg file:border-0 file:bg-teal-50 file:px-3 file:py-2 file:text-sm file:font-semibold file:text-teal-800 dark:file:bg-teal-950 dark:file:text-teal-100"
                                onChange={(event) => setArchiveFile(event.target.files?.[0] ?? null)}
                            />
                            <button
                                type="button"
                                className={cx(buttonPrimary, 'mt-3')}
                                disabled={!importEligible || !archiveFile || actionRunning !== null}
                                onClick={() => void importArchive()}
                            >
                                {actionRunning === 'import-archive' ? (
                                    <Loader2 className="h-4 w-4 animate-spin" />
                                ) : (
                                    <FileUp className="h-4 w-4" />
                                )}
                                Import terminal archive
                            </button>
                            {!importEligible && (
                                <p className="mt-2 text-xs text-slate-500 dark:text-slate-400">
                                    Available only after freeze starts and before a terminal archive exists.
                                </p>
                            )}
                        </div>
                    </div>
                )}

                {selectedIsArchive && (
                    <div className="space-y-4">
                        <div className="flex flex-col gap-3 md:flex-row md:items-center md:justify-between">
                            <div>
                                <div className="flex flex-wrap items-center gap-2">
                                    <h3 className="text-sm font-semibold text-slate-950 dark:text-slate-50">
                                        Terminal archive evidence and owner attestations
                                    </h3>
                                    {selectedArchiveIsSuperseded ? (
                                        <StatusPill tone="amber">Superseded immutable history</StatusPill>
                                    ) : selectedArchiveIsCurrent ? (
                                        <StatusPill tone="green">Exact current terminal archive</StatusPill>
                                    ) : (
                                        <StatusPill tone="red">Not the exact current archive</StatusPill>
                                    )}
                                </div>
                                <p className="mt-1 text-xs text-slate-500 dark:text-slate-400">
                                    Batch status {titleize(detail.batch.status)} · exact artifact/member evidence is
                                    immutable. Raw mutable status is not used to decide currency.
                                </p>
                            </div>
                            {!selectedArchiveIsSuperseded && (
                                <button
                                    type="button"
                                    className={buttonPrimary}
                                    disabled={
                                        !canManage ||
                                        !ownerOrAccountant ||
                                        !archiveVerificationEligible ||
                                        actionRunning !== null
                                    }
                                    onClick={() => void runFinalVerification(detail.batch.id, 'archive')}
                                >
                                    {actionRunning === `verify-${detail.batch.id}` && (
                                        <Loader2 className="h-4 w-4 animate-spin" />
                                    )}
                                    Run final archive verification
                                </button>
                            )}
                        </div>
                        {selectedArchiveIsSuperseded && (
                            <div className="rounded-xl border border-amber-200 bg-amber-50 p-3 text-sm text-amber-950 dark:border-amber-900 dark:bg-amber-950/30 dark:text-amber-100">
                                This archive is immutable superseded history. New verification, attestation, and manual
                                recovery actions are unavailable here; use the exact current replacement archive shown
                                in the immutable lifecycle evidence. The raw batch status may remain verifying and is
                                not currency evidence.
                            </div>
                        )}
                        {!selectedArchiveIsSuperseded && !selectedArchiveIsCurrent && (
                            <div className="rounded-xl border border-red-200 bg-red-50 p-3 text-sm text-red-900 dark:border-red-900 dark:bg-red-950/30 dark:text-red-100">
                                Exact backend authority evidence does not identify this batch as the current terminal
                                archive. Verification and recovery actions remain fail-closed until exact evidence is
                                refreshed.
                            </div>
                        )}

                        <TerminalArchiveMemberEvidence members={detail.cutover_evidence?.final_archive_members ?? []} />

                        {terminalRecoveryRequired && (
                            <div className="rounded-xl border border-red-200 bg-red-50 p-4 dark:border-red-900 dark:bg-red-950/30">
                                <div className="flex flex-col gap-3 xl:flex-row xl:items-start xl:justify-between">
                                    <div className="min-w-0 flex-1">
                                        <h4 className="text-sm font-semibold text-red-950 dark:text-red-100">
                                            Replace failed current terminal archive
                                        </h4>
                                        <p className="mt-1 max-w-3xl text-xs leading-5 text-red-900 dark:text-red-200">
                                            This recovery path is only for the exact current terminal archive whose
                                            final verification failed with active critical proof exceptions. It records
                                            a replacement as new immutable evidence; it never deletes, corrects, or
                                            rewrites the wrong archive. Prior critical terminal proof exceptions are
                                            system-closed only when backend supersession evidence is committed.
                                        </p>
                                        <dl className="mt-3 grid gap-3 md:grid-cols-2">
                                            <EvidenceLine
                                                label="Failed current archive batch"
                                                value={detail.batch.id}
                                                mono
                                            />
                                            <EvidenceLine
                                                label="Failed archive artifact hash"
                                                value={detail.artifact?.payload_sha256 ?? 'Unavailable'}
                                                mono
                                            />
                                            <EvidenceLine
                                                label="Failure report"
                                                value={selectedArchiveRecovery?.report.id ?? 'Unavailable'}
                                                mono
                                            />
                                            <EvidenceLine
                                                label="Failure report hash"
                                                value={selectedArchiveRecovery?.report.report_sha256 ?? 'Unavailable'}
                                                mono
                                            />
                                        </dl>
                                        <p className="mt-2 text-xs font-medium text-red-900 dark:text-red-200">
                                            Active critical terminal exceptions requiring exact supersession closure:{' '}
                                            {activeCriticalTerminalExceptions.length}
                                        </p>
                                    </div>
                                    <div className="w-full max-w-md rounded-lg border border-red-200 bg-white p-3 dark:border-red-900 dark:bg-slate-950/40">
                                        <label htmlFor="replacement-terminal-archive" className={labelClass}>
                                            Exact replacement QuickBooks archive file
                                        </label>
                                        <input
                                            id="replacement-terminal-archive"
                                            type="file"
                                            accept=".zip,.xlsx"
                                            disabled={!canManage || !ownerOrAccountant || actionRunning !== null}
                                            className="mt-2 block w-full text-sm file:mr-3 file:rounded-lg file:border-0 file:bg-red-50 file:px-3 file:py-2 file:text-sm file:font-semibold file:text-red-800 disabled:opacity-50 dark:file:bg-red-950 dark:file:text-red-100"
                                            onChange={(event) => setReplacementFile(event.target.files?.[0] ?? null)}
                                        />
                                        <button
                                            type="button"
                                            className={cx(dangerButton, 'mt-3 w-full')}
                                            disabled={
                                                !canManage ||
                                                !ownerOrAccountant ||
                                                !replacementFile ||
                                                evidenceLoading ||
                                                actionRunning !== null
                                            }
                                            onClick={openReplacement}
                                        >
                                            Review exact replacement consequences
                                        </button>
                                        {!ownerOrAccountant && (
                                            <p className="mt-2 text-xs text-red-800 dark:text-red-200">
                                                Replacement is unavailable: owner or accountant capability is required.
                                            </p>
                                        )}
                                        <p className="mt-2 text-xs leading-5 text-slate-600 dark:text-slate-300">
                                            No one-click recovery exists. The next step opens exact consequences and
                                            requires typed confirmation before submission.
                                        </p>
                                    </div>
                                </div>
                            </div>
                        )}

                        {selectedArchiveIsCurrent ? (
                            <div className="grid gap-4 xl:grid-cols-2">
                                {attestationForm(
                                    detail,
                                    'terminal_inventory_owner',
                                    'Owner terminal-inventory attestation',
                                    'The owner attests that the exact archive hash evidence presented here is the terminal QuickBooks evidence offered for archive. This does not claim external totality beyond the file evidence.',
                                    true,
                                )}
                                {attestationForm(
                                    detail,
                                    'archive_restore_runbook',
                                    'Archive-and-restore runbook attestation',
                                    'Owner or accountant records the operational restore owner, decision authority, restore steps, and verification checklist. This is a runbook, not automated rollback.',
                                )}
                            </div>
                        ) : (
                            <div className="rounded-xl border border-slate-200 bg-slate-50 p-3 text-sm text-slate-600 dark:border-slate-800 dark:bg-slate-950/40 dark:text-slate-300">
                                Attestation forms are available only on the exact current terminal archive. This
                                superseded or non-current evidence remains inspectable immutable history.
                            </div>
                        )}
                        {selectedArchiveReportDetail && (
                            <div className="rounded-xl border border-slate-200 p-3 text-xs text-slate-600 dark:border-slate-800 dark:text-slate-300">
                                Latest archive verification for this batch:{' '}
                                {verificationResultLabel(selectedArchiveReportDetail.report.overall_result)} ·{' '}
                                <span className="break-all font-mono">
                                    {selectedArchiveReportDetail.report.report_sha256}
                                </span>
                            </div>
                        )}
                    </div>
                )}

                {selectedIsCutover && (
                    <div className="space-y-4">
                        <div className="flex flex-col gap-3 md:flex-row md:items-center md:justify-between">
                            <div>
                                <h3 className="text-sm font-semibold text-slate-950 dark:text-slate-50">
                                    Owner/accountant checklist and final signoff
                                </h3>
                                <p className="mt-1 text-xs text-slate-500 dark:text-slate-400">
                                    Checklist rows are backend control evidence, not client-side inference.
                                </p>
                            </div>
                            <button
                                type="button"
                                className={buttonPrimary}
                                disabled={
                                    !canManage ||
                                    !ownerOrAccountant ||
                                    !['validating', 'verifying'].includes(detail.batch.status) ||
                                    actionRunning !== null
                                }
                                onClick={() => void runFinalVerification(detail.batch.id, 'cutover')}
                            >
                                {actionRunning === `verify-${detail.batch.id}` && (
                                    <Loader2 className="h-4 w-4 animate-spin" />
                                )}
                                Run final readiness verification
                            </button>
                        </div>

                        <TerminalArchiveMemberEvidence
                            members={archiveDetail?.cutover_evidence?.final_archive_members ?? []}
                        />
                        <div className="grid gap-4 xl:grid-cols-3">
                            {attestationForm(
                                detail,
                                'cutoff_no_quickbooks_writes',
                                'Cutoff no-further-QuickBooks-writes acknowledgment',
                                'The owner acknowledges the exact cutoff and binds the passed final-archive verification report. QuickBooks must not receive further authoritative writes.',
                                true,
                            )}
                            {attestationForm(
                                detail,
                                'tax_bir_currency_signoff',
                                'Tax/BIR/currency signoff',
                                'Owner or accountant explicitly accepts the exact tax, BIR, currency, source/home amount, and rounding treatment already approved in migration evidence.',
                            )}
                            {attestationForm(
                                detail,
                                'bank_reconciliation_report_only_signoff',
                                'Bank/reconciliation report-only signoff',
                                'Owner or accountant acknowledges historical reconciliation evidence is report-only or not applicable; no matches or reconciliation state are fabricated.',
                            )}
                        </div>

                        <div className="rounded-xl border border-slate-200 dark:border-slate-800">
                            <div className="border-b border-slate-200 p-3 dark:border-slate-800">
                                <h4 className="text-sm font-semibold text-slate-950 dark:text-slate-50">
                                    Backend readiness checklist
                                </h4>
                                {checklistDetail ? (
                                    <p className="mt-1 break-all font-mono text-[11px] text-slate-500 dark:text-slate-400">
                                        Report {checklistDetail.report.id} · SHA-256{' '}
                                        {checklistDetail.report.report_sha256} ·{' '}
                                        {verificationResultLabel(checklistDetail.report.overall_result)}
                                    </p>
                                ) : (
                                    <p className="mt-1 text-xs text-slate-500 dark:text-slate-400">
                                        No final readiness report is loaded. Run verification; missing evidence will
                                        remain explicit.
                                    </p>
                                )}
                            </div>
                            {rows.length > 0 ? (
                                <ul
                                    className="divide-y divide-slate-100 dark:divide-slate-800"
                                    aria-label="Final cutover readiness checklist"
                                >
                                    {rows.map((row) => (
                                        <li key={row.key} className="p-3">
                                            <div className="flex flex-col gap-2 sm:flex-row sm:items-start sm:justify-between">
                                                <div className="min-w-0">
                                                    <div className="flex flex-wrap items-center gap-2">
                                                        <span className="text-sm font-medium text-slate-900 dark:text-slate-100">
                                                            {row.label}
                                                        </span>
                                                        <StatusPill
                                                            tone={
                                                                row.result === 'matched'
                                                                    ? 'green'
                                                                    : row.result === 'documented_difference'
                                                                      ? 'amber'
                                                                      : 'red'
                                                            }
                                                        >
                                                            {titleize(row.result)}
                                                        </StatusPill>
                                                    </div>
                                                    {scalarEvidence(row.detail).length > 0 && (
                                                        <p className="mt-1 text-xs leading-5 text-slate-500 dark:text-slate-400">
                                                            {scalarEvidence(row.detail).join(' · ')}
                                                        </p>
                                                    )}
                                                    <SignoffScopeEvidence detail={row.detail} />
                                                </div>
                                                <span className="break-all font-mono text-[11px] text-slate-400">
                                                    {row.hash.slice(0, 16)}…
                                                </span>
                                            </div>
                                        </li>
                                    ))}
                                </ul>
                            ) : (
                                <p className="p-3 text-sm text-slate-500 dark:text-slate-400">
                                    {evidenceLoading ? 'Loading checklist…' : 'Checklist evidence unavailable.'}
                                </p>
                            )}
                        </div>

                        {checklistDetail && checklistDetail.exceptions.length > 0 && (
                            <div className="rounded-xl border border-amber-200 bg-amber-50 p-3 text-sm text-amber-950 dark:border-amber-900 dark:bg-amber-950/30 dark:text-amber-100">
                                <div className="flex items-start gap-2">
                                    <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
                                    <div>
                                        <strong>
                                            {checklistDetail.exceptions.length} exception row(s) are attached to the
                                            exact report.
                                        </strong>{' '}
                                        Acknowledged is visibility only and never satisfies cutover; only
                                        backend-validated resolved or exact-evidence accepted states close blockers.
                                        Recorded resolutions remain immutable in batch evidence.
                                    </div>
                                </div>
                            </div>
                        )}

                        {!isPostFlip && (
                            <div className="rounded-xl border border-red-200 bg-red-50 p-4 dark:border-red-900 dark:bg-red-950/30">
                                <div className="flex flex-col gap-3 lg:flex-row lg:items-start lg:justify-between">
                                    <div>
                                        <h4 className="text-sm font-semibold text-red-950 dark:text-red-100">
                                            Irreversible Books-authoritative flip
                                        </h4>
                                        <p className="mt-1 max-w-3xl text-xs leading-5 text-red-900 dark:text-red-200">
                                            This ends QuickBooks authority and the migration freeze, makes Books
                                            authoritative, unblocks operational writes in Books, and creates no
                                            write-back synchronization. Rollback is only the attested
                                            archive-and-restore runbook.
                                        </p>
                                        <p className="mt-2 text-xs font-medium text-red-900 dark:text-red-200">
                                            {eligibility.reason}
                                        </p>
                                    </div>
                                    <button
                                        type="button"
                                        className={dangerButton}
                                        disabled={!eligibility.eligible || actionRunning !== null}
                                        onClick={openCommit}
                                    >
                                        Open final signoff
                                    </button>
                                </div>
                            </div>
                        )}
                    </div>
                )}

                {!selectedIsRoot && !selectedIsArchive && !selectedIsCutover && (
                    <p className="text-sm text-slate-500 dark:text-slate-400">
                        Open the root, terminal archive, or cutover batch to act on final cutover evidence.
                    </p>
                )}
            </div>

            <Modal
                open={replacementOpen}
                onClose={() => setReplacementOpen(false)}
                title="Confirm terminal archive replacement"
                description="Replacement creates new immutable evidence; the wrong archive remains immutable history."
                size="lg"
                closeOnBackdrop={false}
                footer={
                    <>
                        <button type="button" className={buttonSecondary} onClick={() => setReplacementOpen(false)}>
                            Cancel
                        </button>
                        <button
                            type="button"
                            className={dangerButton}
                            disabled={
                                !terminalArchiveRecoveryConfirmationMatches(replacementConfirmation) ||
                                actionRunning !== null
                            }
                            onClick={() => void importArchiveSupersession()}
                        >
                            {actionRunning === 'replace-terminal-archive' && (
                                <Loader2 className="h-4 w-4 animate-spin" />
                            )}
                            Record immutable replacement
                        </button>
                    </>
                }
            >
                <div className="space-y-4">
                    <div className="rounded-xl border border-red-200 bg-red-50 p-3 text-sm text-red-950 dark:border-red-900 dark:bg-red-950/30 dark:text-red-100">
                        <strong>Exact consequences:</strong> the selected file becomes a new immutable terminal archive
                        batch; the failed current archive becomes superseded immutable history; backend evidence binds
                        prior and replacement batch/artifact/payload hashes; active critical terminal proof exceptions
                        for the wrong archive are system-closed only through that immutable supersession evidence. This
                        does not delete or correct the wrong archive and is not a cutover commit.
                    </div>
                    <dl className="grid gap-3 md:grid-cols-2">
                        <EvidenceLine label="Superseded current archive batch" value={detail.batch.id} mono />
                        <EvidenceLine
                            label="Superseded artifact hash"
                            value={detail.artifact?.payload_sha256 ?? 'Unavailable'}
                            mono
                        />
                        <EvidenceLine
                            label="Failure report"
                            value={selectedArchiveRecovery?.report.id ?? 'Unavailable'}
                            mono
                        />
                        <EvidenceLine
                            label="Failure report hash"
                            value={selectedArchiveRecovery?.report.report_sha256 ?? 'Unavailable'}
                            mono
                        />
                        <EvidenceLine label="Replacement file" value={replacementFile?.name ?? 'Unavailable'} />
                        <EvidenceLine
                            label="Replacement file bytes / modified"
                            value={
                                replacementFile
                                    ? `${replacementFile.size} bytes / ${new Date(replacementFile.lastModified).toISOString()}`
                                    : 'Unavailable'
                            }
                        />
                        <EvidenceLine
                            label="Generated stable idempotency key"
                            value={replacementIdempotencyKey ?? 'Unavailable'}
                            mono
                        />
                        <EvidenceLine
                            label="Exact supersession target"
                            value={`Root ${detail.batch.root_batch_id} replacing ${detail.batch.id}`}
                            mono
                        />
                    </dl>
                    <p className="text-xs leading-5 text-slate-600 dark:text-slate-300">
                        The generated key is stable for this unchanged file, exact superseded archive, and root intent.
                        An uncertain retry reuses it; a backend 200 replay must reconcile to the same immutable IDs,
                        while a 409 conflict is shown exactly and evidence is refreshed.
                    </p>
                    {actionError && (
                        <p
                            role="alert"
                            className="rounded-lg border border-red-200 bg-red-50 p-3 text-sm text-red-800 dark:border-red-900 dark:bg-red-950/30 dark:text-red-200"
                        >
                            {actionError}
                        </p>
                    )}
                    <div>
                        <label htmlFor="terminal-archive-replacement-confirmation" className={labelClass}>
                            Type <span className="font-mono">{TERMINAL_ARCHIVE_RECOVERY_CONFIRMATION_TEXT}</span>{' '}
                            exactly
                        </label>
                        <input
                            id="terminal-archive-replacement-confirmation"
                            className={inputClass}
                            value={replacementConfirmation}
                            onChange={(event) => setReplacementConfirmation(event.target.value)}
                            autoComplete="off"
                        />
                    </div>
                </div>
            </Modal>

            <Modal
                open={commitOpen}
                onClose={() => setCommitOpen(false)}
                title="Confirm irreversible cutover to Books"
                description="Exact evidence is shown at sign time. typed confirmation is required."
                size="lg"
                closeOnBackdrop={false}
                footer={
                    <>
                        <button type="button" className={buttonSecondary} onClick={() => setCommitOpen(false)}>
                            Cancel
                        </button>
                        <button
                            type="button"
                            className={dangerButton}
                            disabled={!typedConfirmationMatches(confirmationText) || actionRunning !== null}
                            onClick={() => void commitCutover()}
                        >
                            {actionRunning === 'commit-cutover' && <Loader2 className="h-4 w-4 animate-spin" />}
                            Commit irreversible cutover
                        </button>
                    </>
                }
            >
                <div className="space-y-4">
                    <div className="rounded-xl border border-red-200 bg-red-50 p-3 text-sm text-red-950 dark:border-red-900 dark:bg-red-950/30 dark:text-red-100">
                        <strong>Consequences:</strong> QuickBooks ceases to be authoritative; Books becomes
                        authoritative; operational writes unblock in Books; the migration shadow/freeze ends; no
                        write-back synchronization is created.
                    </div>
                    <dl className="grid gap-3 md:grid-cols-2">
                        <EvidenceLine label="Root batch" value={rootBatchId} mono />
                        <EvidenceLine label="Cutover batch" value={chain.cutover?.id ?? 'Unavailable'} mono />
                        <EvidenceLine
                            label="Final archive batch"
                            value={chain.finalArchive?.id ?? 'Unavailable'}
                            mono
                        />
                        <EvidenceLine
                            label="Archive artifact hash"
                            value={archiveDetail?.artifact?.payload_sha256 ?? 'Unavailable'}
                            mono
                        />
                        <EvidenceLine
                            label="Ready verification report"
                            value={cutoverReadyReportId ?? 'Unavailable'}
                            mono
                        />
                        <EvidenceLine
                            label="Ready report hash"
                            value={cutoverReadyReport?.report_sha256 ?? 'Unavailable'}
                            mono
                        />
                        <EvidenceLine label="Comparison epoch" value={authority?.comparison_epoch ?? 'Unavailable'} />
                        <EvidenceLine
                            label="Current backend state"
                            value={`${authority?.current_authoritative_system ?? 'unknown'} / ${authority?.migration_interaction_mode ?? 'unknown'}`}
                        />
                    </dl>
                    <TerminalArchiveMemberEvidence
                        members={archiveDetail?.cutover_evidence?.final_archive_members ?? []}
                    />
                    <div>
                        <label htmlFor="cutover-confirmation" className={labelClass}>
                            Type <span className="font-mono">{CUTOVER_CONFIRMATION_TEXT}</span> exactly
                        </label>
                        <input
                            id="cutover-confirmation"
                            className={inputClass}
                            value={confirmationText}
                            onChange={(event) => setConfirmationText(event.target.value)}
                            autoComplete="off"
                        />
                    </div>
                </div>
            </Modal>
        </section>
    );
}
