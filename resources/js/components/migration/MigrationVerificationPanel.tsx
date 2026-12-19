import { AlertTriangle, ChevronDown, ChevronRight, Loader2, RefreshCw, ShieldCheck, Wrench } from 'lucide-react';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
    acceptanceScopePayload,
    bankRemediationCandidates,
    controlsByFamily,
    correctiveComparisonCandidates,
    correctiveDecisionIsCurrentCandidate,
    correctiveDecisionSelectionsForReport,
    correctiveRemediationCreationEnabled,
    correctiveSelectionsForReport,
    exceptionMatches,
    exceptionResolutionEligibility,
    exceptionResolutionIdempotencyKey,
    journalRemediationCandidates,
    openExceptions,
    remediationEvidenceTargetLinks,
    resolutionCandidateBlockingText,
    resolutionCandidateIsSelectable,
    terminalArchiveSupersessionClosure,
    utf8ByteLength,
    verificationResultLabel,
    type CorrectiveDecisionSelectionMap,
    type MigrationBatchEvent,
    type MigrationCorrectiveChild,
    type MigrationOperationEvidence,
    type MigrationTargetLinkEvidence,
    type ExceptionRecoveryTarget,
    type ExceptionResolutionAction,
    type VerificationControlTotal,
    type VerificationException,
    type VerificationInventoryObject,
    type VerificationReportDetail,
    type VerificationReportSummary,
} from '@/components/migration/migrationVerification';
import { scalarEntries, type MigrationMapping } from '@/components/migration/migrationMapping';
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
    'inline-flex min-h-11 items-center justify-center gap-2 rounded-lg border border-red-300 bg-white px-4 py-2 text-sm font-semibold text-red-700 transition hover:bg-red-50 focus:outline-none focus:ring-2 focus:ring-red-500 focus:ring-offset-2 disabled:cursor-not-allowed disabled:opacity-50 dark:border-red-900 dark:bg-slate-900 dark:text-red-300 dark:hover:bg-red-950/30 dark:focus:ring-offset-slate-950';

function cx(...classes: Array<string | false | null | undefined>) {
    return classes.filter(Boolean).join(' ');
}

function titleize(value: string | null | undefined) {
    if (!value) return 'Unknown';
    return value.replaceAll('_', ' ').replace(/\b\w/g, (char) => char.toUpperCase());
}

function exactValue(value: string | number | null | undefined) {
    if (value === null || value === undefined) return '—';
    return String(value);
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

function EvidenceTable({ value, caption }: { value: unknown; caption: string }) {
    const entries = scalarEntries(value);
    if (entries.length === 0) {
        return <p className="text-xs text-slate-500 dark:text-slate-400">No scalar evidence fields available.</p>;
    }
    return (
        <table className="w-full table-fixed border-collapse text-left text-xs" aria-label={caption}>
            <caption className="sr-only">{caption}</caption>
            <tbody>
                {entries.map(([key, item]) => (
                    <tr key={key} className="border-b border-slate-100 last:border-0 dark:border-slate-800">
                        <th
                            scope="row"
                            className="w-2/5 break-words py-1.5 pr-3 font-medium text-slate-500 dark:text-slate-400"
                        >
                            {key}
                        </th>
                        <td className="break-words py-1.5 text-slate-800 dark:text-slate-200">{item}</td>
                    </tr>
                ))}
            </tbody>
        </table>
    );
}

function resultClasses(result: string) {
    switch (result) {
        case 'passed':
            return 'border-emerald-200 bg-emerald-50 text-emerald-800 dark:border-emerald-900 dark:bg-emerald-950/40 dark:text-emerald-200';
        case 'passed_with_remediation':
            return 'border-teal-200 bg-teal-50 text-teal-800 dark:border-teal-900 dark:bg-teal-950/40 dark:text-teal-200';
        case 'documented_difference':
            return 'border-amber-200 bg-amber-50 text-amber-900 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-200';
        case 'failed':
            return 'border-red-200 bg-red-50 text-red-800 dark:border-red-900 dark:bg-red-950/40 dark:text-red-200';
        default:
            return 'border-orange-200 bg-orange-50 text-orange-900 dark:border-orange-900 dark:bg-orange-950/40 dark:text-orange-200';
    }
}

interface InitialCommitPreviewData {
    batch_id: string;
    batch_kind: string;
    batch_status: string;
    batch_version: number;
    pre_commit_verification_report_id: string | null;
    pre_commit_verification_result: string | null;
    can_commit: boolean;
    resumable: boolean;
    blocking_reason: string | null;
    reference_object_count: number;
    journal_object_count: number;
    bank_object_count: number;
    completed_operations: string[];
    approval_hash: string | null;
}

function batchStatusClasses(status: string) {
    switch (status) {
        case 'verified':
            return 'border-emerald-200 bg-emerald-50 text-emerald-800 dark:border-emerald-900 dark:bg-emerald-950/40 dark:text-emerald-200';
        case 'remediation_required':
            return 'border-red-200 bg-red-50 text-red-800 dark:border-red-900 dark:bg-red-950/40 dark:text-red-200';
        case 'remediating':
            return 'border-violet-200 bg-violet-50 text-violet-800 dark:border-violet-900 dark:bg-violet-950/40 dark:text-violet-200';
        case 'failed':
            return 'border-red-300 bg-red-100 text-red-950 dark:border-red-800 dark:bg-red-950/60 dark:text-red-100';
        case 'quarantined':
            return 'border-orange-200 bg-orange-50 text-orange-900 dark:border-orange-900 dark:bg-orange-950/40 dark:text-orange-200';
        case 'cancelled':
            return 'border-slate-300 bg-slate-100 text-slate-800 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-200';
        case 'verifying':
        case 'validating':
            return 'border-amber-200 bg-amber-50 text-amber-900 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-200';
        default:
            return 'border-sky-200 bg-sky-50 text-sky-800 dark:border-sky-900 dark:bg-sky-950/40 dark:text-sky-200';
    }
}

function severityClasses(severity: string) {
    if (severity === 'critical')
        return 'border-red-200 bg-red-50 text-red-800 dark:border-red-900 dark:bg-red-950/40 dark:text-red-200';
    if (severity === 'warning')
        return 'border-amber-200 bg-amber-50 text-amber-900 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-200';
    return 'border-sky-200 bg-sky-50 text-sky-800 dark:border-sky-900 dark:bg-sky-950/40 dark:text-sky-200';
}

export interface CorrectiveSignoffContext {
    parentBatchId: string;
    reportId: string;
    reportSha256: string;
}

export function MigrationVerificationPanel({
    slug,
    batchId,
    batchKind,
    batchStatus,
    parentBatchId,
    batchConfig,
    canManage,
    role,
    mappings,
    inventoryObjects,
    operations,
    targetLinks,
    targetLinkCount,
    targetLinkPreviewLimit,
    correctiveChildren,
    batchEvents,
    batchEventCount,
    batchEventPreviewLimit,
    onBatchChanged,
    onSelectBatch,
    onCorrectiveSignoff,
}: {
    slug: string;
    batchId: string;
    batchKind: string;
    batchStatus: string;
    parentBatchId: string | null;
    batchConfig: Record<string, unknown> | null;
    canManage: boolean;
    role: string | null;
    mappings: MigrationMapping[];
    inventoryObjects: VerificationInventoryObject[];
    operations: MigrationOperationEvidence[];
    targetLinks: MigrationTargetLinkEvidence[];
    targetLinkCount: number;
    targetLinkPreviewLimit: number;
    correctiveChildren: MigrationCorrectiveChild[];
    batchEvents: MigrationBatchEvent[];
    batchEventCount: number;
    batchEventPreviewLimit: number;
    onBatchChanged: () => Promise<void>;
    onSelectBatch: (batchId: string) => void;
    onCorrectiveSignoff: (mapping: MigrationMapping, context: CorrectiveSignoffContext) => void;
}) {
    const { showToast } = useToast();
    const [reports, setReports] = useState<VerificationReportSummary[]>([]);
    const [reportsLoading, setReportsLoading] = useState(true);
    const [reportsError, setReportsError] = useState<string | null>(null);
    const [selectedReportId, setSelectedReportId] = useState<string | null>(null);
    const [detail, setDetail] = useState<VerificationReportDetail | null>(null);
    const [detailLoading, setDetailLoading] = useState(false);
    const [detailError, setDetailError] = useState<string | null>(null);
    const [running, setRunning] = useState<string | null>(null);
    const [severityFilter, setSeverityFilter] = useState('all');
    const [statusFilter, setStatusFilter] = useState('all');
    const [query, setQuery] = useState('');
    const [expandedExceptions, setExpandedExceptions] = useState<Set<string>>(new Set());
    const [acceptanceOpen, setAcceptanceOpen] = useState(false);
    const [selectedJournalKeys, setSelectedJournalKeys] = useState<Set<string>>(new Set());
    const [selectedBankIds, setSelectedBankIds] = useState<Set<string>>(new Set());
    const [selectedDecisionScopes, setSelectedDecisionScopes] = useState<CorrectiveDecisionSelectionMap>({});
    const [creatingRemediation, setCreatingRemediation] = useState(false);
    const [actionError, setActionError] = useState<string | null>(null);
    const [terminalOpen, setTerminalOpen] = useState(false);
    const [resolutionRequest, setResolutionRequest] = useState<{
        exceptionId: string;
        action: ExceptionResolutionAction;
    } | null>(null);
    const reportsRequest = useRef(0);
    const detailRequest = useRef(0);

    const loadReports = useCallback(async () => {
        if (!slug || !batchId) return;
        const request = ++reportsRequest.current;
        setReportsLoading(true);
        setReportsError(null);
        try {
            const response = await fetch(workspacePath(slug, `/migration/batches/${batchId}/verification-reports`), {
                credentials: 'same-origin',
                headers: getJsonHeaders(),
            });
            if (!response.ok) throw new Error(await parseError(response, 'Could not load verification reports'));
            const body = (await response.json()) as { reports: VerificationReportSummary[] };
            if (request !== reportsRequest.current) return;
            const next = body.reports ?? [];
            setReports(next);
            setSelectedReportId((current) =>
                current && next.some((report) => report.id === current) ? current : (next.at(-1)?.id ?? null),
            );
        } catch (error) {
            if (request !== reportsRequest.current) return;
            setReports([]);
            setReportsError(error instanceof Error ? error.message : 'Could not load verification reports');
        } finally {
            if (request === reportsRequest.current) setReportsLoading(false);
        }
    }, [batchId, slug]);

    const loadDetail = useCallback(
        async (reportId: string) => {
            if (!slug) return;
            const request = ++detailRequest.current;
            setDetailLoading(true);
            setDetailError(null);
            try {
                const response = await fetch(workspacePath(slug, `/migration/verification-reports/${reportId}`), {
                    credentials: 'same-origin',
                    headers: getJsonHeaders(),
                });
                if (!response.ok)
                    throw new Error(await parseError(response, 'Could not load exact verification evidence'));
                const body = (await response.json()) as VerificationReportDetail;
                if (request !== detailRequest.current) return;
                setDetail(body);
            } catch (error) {
                if (request !== detailRequest.current) return;
                setDetail(null);
                setDetailError(error instanceof Error ? error.message : 'Could not load exact verification evidence');
            } finally {
                if (request === detailRequest.current) setDetailLoading(false);
            }
        },
        [slug],
    );

    useEffect(() => {
        detailRequest.current += 1;
        setSelectedReportId(null);
        setDetail(null);
        setSelectedJournalKeys(new Set());
        setSelectedBankIds(new Set());
        setSelectedDecisionScopes({});
        void loadReports();
    }, [loadReports, batchStatus, batchEventCount]);

    useEffect(() => {
        if (!selectedReportId) {
            detailRequest.current += 1;
            setDetail(null);
            return;
        }
        void loadDetail(selectedReportId);
    }, [selectedReportId, loadDetail]);

    const [initialCommitPreview, setInitialCommitPreview] = useState<InitialCommitPreviewData | null>(null);
    const [initialCommitPreviewLoading, setInitialCommitPreviewLoading] = useState(false);
    const [initialCommitApproved, setInitialCommitApproved] = useState(false);
    const [initialCommitNote, setInitialCommitNote] = useState('');

    const showInitialCommitPanel =
        batchKind === 'initial_migration' && ['ready_for_commit', 'committing'].includes(batchStatus);

    const loadInitialCommitPreview = useCallback(async () => {
        if (!slug || !showInitialCommitPanel) {
            setInitialCommitPreview(null);
            return;
        }
        setInitialCommitPreviewLoading(true);
        try {
            const response = await fetch(workspacePath(slug, `/migration/batches/${batchId}/initial-commit-preview`), {
                credentials: 'same-origin',
                headers: getJsonHeaders(),
            });
            if (!response.ok) {
                setInitialCommitPreview(null);
                return;
            }
            const body = (await response.json()) as { preview?: InitialCommitPreviewData };
            setInitialCommitPreview(body.preview ?? null);
        } catch {
            setInitialCommitPreview(null);
        } finally {
            setInitialCommitPreviewLoading(false);
        }
    }, [slug, batchId, showInitialCommitPanel]);

    useEffect(() => {
        setInitialCommitApproved(false);
        setInitialCommitNote('');
        void loadInitialCommitPreview();
    }, [loadInitialCommitPreview, batchStatus, batchEventCount]);

    const runInitialCommit = async () => {
        if (
            !initialCommitPreview?.can_commit ||
            !initialCommitPreview.pre_commit_verification_report_id ||
            !initialCommitPreview.approval_hash ||
            !initialCommitApproved
        ) {
            return;
        }
        await runPost(
            'initial-commit',
            `/migration/batches/${batchId}/initial-commit`,
            {
                pre_commit_verification_report_id: initialCommitPreview.pre_commit_verification_report_id,
                approval_hash: initialCommitPreview.approval_hash,
                explicit_approval: true,
                approval_note: initialCommitNote.trim() || null,
            },
            initialCommitPreview.resumable
                ? 'Initial migration commit resumed and completed.'
                : 'Initial migration committed. Run post-commit verification next.',
        );
    };

    const runPost = async (key: string, path: string, body: Record<string, unknown>, success: string) => {
        if (!canManage) return;
        setRunning(key);
        setActionError(null);
        try {
            const response = await fetch(workspacePath(slug, path), {
                method: 'POST',
                credentials: 'same-origin',
                headers: getJsonHeaders(),
                body: JSON.stringify(body),
            });
            if (!response.ok) throw new Error(await parseError(response, 'Verification action failed'));
            const payload = await response.json();
            const replay = Boolean(
                payload?.verification?.idempotent_replay ??
                payload?.corrective_remediation?.idempotent_replay ??
                payload?.corrective_remediation_commit?.idempotent_replay ??
                payload?.terminal_remediation_rejection?.idempotent_replay,
            );
            showToast(replay ? `${success} Exact replay loaded; no duplicate evidence was created.` : success, {
                icon: 'success',
            });
            await onBatchChanged();
            await loadReports();
            const completedReportId =
                typeof payload?.verification?.verification_report_id === 'string'
                    ? payload.verification.verification_report_id
                    : null;
            if (completedReportId) setSelectedReportId(completedReportId);
            const reportToReload = completedReportId ?? selectedReportId;
            if (reportToReload) await loadDetail(reportToReload);
            return payload;
        } catch (error) {
            const message = error instanceof Error ? error.message : 'Verification action failed';
            setActionError(message);
            showToast(message, { icon: 'error' });
            return null;
        } finally {
            setRunning(null);
        }
    };

    const report = detail?.report ?? null;
    useEffect(() => {
        setSelectedJournalKeys(new Set());
        setSelectedBankIds(new Set());
        setSelectedDecisionScopes({});
    }, [report?.id]);
    const controls = detail?.control_totals ?? [];
    const exceptions = detail?.exceptions ?? [];
    const filteredExceptions = exceptions.filter((exception) =>
        exceptionMatches(exception, severityFilter, statusFilter, query),
    );
    const openRows = openExceptions(exceptions);
    const resolutionException = resolutionRequest
        ? (exceptions.find((exception) => exception.id === resolutionRequest.exceptionId) ?? null)
        : null;
    const refreshReportEvidence = useCallback(async () => {
        await onBatchChanged();
        await loadReports();
        if (selectedReportId) await loadDetail(selectedReportId);
    }, [loadDetail, loadReports, onBatchChanged, selectedReportId]);
    const canAccept = Boolean(
        report &&
        report.overall_result === 'documented_difference' &&
        openRows.length > 0 &&
        (role === 'owner' || role === 'accountant') &&
        canManage &&
        !detailLoading &&
        !detailError,
    );
    const journalCandidates = journalRemediationCandidates(controls, exceptions);
    const bankCandidates = bankRemediationCandidates(exceptions);
    const correctiveContext: CorrectiveSignoffContext | null = report
        ? { parentBatchId: batchId, reportId: report.id, reportSha256: report.report_sha256 }
        : null;
    const correctiveDecisions = useMemo(() => {
        if (!correctiveContext) return [];
        return mappings.flatMap((mapping) =>
            (mapping.decisions ?? [])
                .filter((decision) =>
                    correctiveDecisionIsCurrentCandidate(
                        mapping,
                        decision,
                        correctiveContext.parentBatchId,
                        correctiveContext.reportId,
                    ),
                )
                .map((decision) => ({ mapping, decision })),
        );
    }, [correctiveContext, mappings]);
    const loadedCorrectiveDecisionEligibility = useMemo(() => {
        const eligibility = new Map<string, boolean>();
        if (!correctiveContext) return eligibility;
        for (const mapping of mappings) {
            for (const decision of mapping.decisions ?? []) {
                eligibility.set(
                    decision.id,
                    correctiveDecisionIsCurrentCandidate(
                        mapping,
                        decision,
                        correctiveContext.parentBatchId,
                        correctiveContext.reportId,
                    ),
                );
            }
        }
        return eligibility;
    }, [correctiveContext, mappings]);
    const approvedMappings = mappings.filter((mapping) => mapping.status === 'approved');
    const remediationReport = Boolean(
        report &&
        report.verification_type === 'post_commit_verification' &&
        ['failed', 'unresolved'].includes(report.overall_result),
    );
    const remediationJournalSelection = correctiveSelectionsForReport(selectedJournalKeys, journalCandidates);
    const remediationBankSelection = correctiveSelectionsForReport(selectedBankIds, bankCandidates);
    const remediationDecisionSelection = correctiveDecisionSelectionsForReport(
        selectedDecisionScopes,
        batchId,
        report?.id ?? null,
        loadedCorrectiveDecisionEligibility,
    );
    const correctiveEligibility = detail?.corrective_remediation_eligibility ?? null;
    const mayCreateRemediation = correctiveRemediationCreationEnabled(
        remediationReport,
        correctiveEligibility,
        canManage,
        detailLoading,
        Boolean(detail),
    );
    const remediatesReportId =
        typeof batchConfig?.remediates_verification_report_id === 'string'
            ? batchConfig.remediates_verification_report_id
            : null;
    const correctiveLineageExists = correctiveChildren.length > 0;

    const toggleSet = (setter: React.Dispatch<React.SetStateAction<Set<string>>>, value: string) => {
        setter((current) => {
            const next = new Set(current);
            if (next.has(value)) next.delete(value);
            else next.add(value);
            return next;
        });
    };

    const toggleCorrectiveDecision = (decisionId: string) => {
        if (!correctiveContext) return;
        const scope = {
            parent_batch_id: correctiveContext.parentBatchId,
            report_id: correctiveContext.reportId,
        };
        setSelectedDecisionScopes((current) => {
            const next = { ...current };
            if (next[decisionId]) delete next[decisionId];
            else next[decisionId] = scope;
            return next;
        });
    };

    const createRemediation = async () => {
        if (!report) return;
        setCreatingRemediation(true);
        try {
            const payload = await runPost(
                'create-remediation',
                `/migration/batches/${batchId}/corrective-remediation`,
                {
                    remediates_verification_report_id: report.id,
                    journal_group_keys: remediationJournalSelection,
                    bank_object_identity_ids: remediationBankSelection,
                    mapping_decision_ids: remediationDecisionSelection,
                },
                'Corrective remediation child batch created with immutable scope evidence.',
            );
            const childId = payload?.corrective_remediation?.corrective_batch_id;
            if (typeof childId === 'string') onSelectBatch(childId);
        } finally {
            setCreatingRemediation(false);
        }
    };

    const commitCorrective = () =>
        void runPost(
            'commit-remediation',
            `/migration/batches/${batchId}/corrective-remediation-commit`,
            {},
            'Corrective remediation committed through reversal-only or staging remediation operations.',
        );

    const runRemediatedVerification = async () => {
        if (!parentBatchId || !remediatesReportId) return;
        const result = await runPost(
            'remediated-verification',
            `/migration/batches/${parentBatchId}/remediated-post-commit-verification`,
            {
                corrective_batch_id: batchId,
                remediates_verification_report_id: remediatesReportId,
            },
            'Root-chain remediated verification recorded; remediation provenance remains explicit.',
        );
        if (result) onSelectBatch(parentBatchId);
    };

    const operationRows = operations.filter((operation) =>
        [
            'validate_pre_commit',
            'verify_post_commit',
            'verify_final_cutover',
            'reverse_committed_journal',
            'remediate_committed_staging',
            'apply_corrective_mapping',
        ].includes(operation.operation_type),
    );
    const remediationLinks = remediationEvidenceTargetLinks(targetLinks, operations);

    return (
        <section
            id="migration-verification-panel"
            className="@container overflow-hidden rounded-2xl border border-slate-200 bg-white shadow-sm dark:border-slate-800 dark:bg-slate-900"
        >
            <div className="border-b border-slate-200 p-4 dark:border-slate-800">
                <div className="flex flex-col gap-4 @lg:flex-row @lg:items-start @lg:justify-between">
                    <div>
                        <div className="flex flex-wrap items-center gap-2">
                            <h2 className="text-base font-semibold text-slate-950 dark:text-slate-50">
                                Verification and control totals
                            </h2>
                            <span
                                className={cx(
                                    'rounded-full border px-2 py-0.5 text-[11px] font-semibold',
                                    batchStatusClasses(batchStatus),
                                )}
                            >
                                Batch status: {titleize(batchStatus)}
                            </span>
                            {batchKind === 'corrective_remediation' && (
                                <span className="rounded-full border border-violet-200 bg-violet-50 px-2 py-0.5 text-[11px] font-semibold text-violet-800 dark:border-violet-900 dark:bg-violet-950/40 dark:text-violet-200">
                                    Corrective remediation child
                                </span>
                            )}
                        </div>
                        <p className="mt-1 max-w-3xl text-sm leading-6 text-slate-600 dark:text-slate-300">
                            Reports are immutable backend evidence. Controls, exceptions, acceptance scope, hashes, and
                            remediation provenance below are rendered from the exact stored report; acceptance never
                            rewrites a report as passed.
                        </p>
                    </div>
                    <div className="flex flex-wrap gap-2">
                        <button
                            type="button"
                            className={buttonSecondary}
                            onClick={() => void loadReports()}
                            disabled={reportsLoading}
                        >
                            <RefreshCw className={cx('h-4 w-4', reportsLoading && 'animate-spin')} /> Refresh reports
                        </button>
                        <button
                            type="button"
                            className={buttonPrimary}
                            disabled={
                                !canManage ||
                                running !== null ||
                                !['mapping_review', 'validating'].includes(batchStatus)
                            }
                            onClick={() =>
                                void runPost(
                                    'pre-commit',
                                    `/migration/batches/${batchId}/pre-commit-validation`,
                                    {},
                                    'Pre-commit validation report recorded.',
                                )
                            }
                        >
                            {running === 'pre-commit' && <Loader2 className="h-4 w-4 animate-spin" />}
                            Run pre-commit validation
                        </button>
                        <button
                            type="button"
                            className={buttonPrimary}
                            disabled={
                                !canManage ||
                                running !== null ||
                                correctiveLineageExists ||
                                !['committed', 'remediating', 'verifying'].includes(batchStatus)
                            }
                            onClick={() =>
                                void runPost(
                                    'post-commit',
                                    `/migration/batches/${batchId}/post-commit-verification`,
                                    {},
                                    'Post-commit verification report recorded.',
                                )
                            }
                        >
                            {running === 'post-commit' && <Loader2 className="h-4 w-4 animate-spin" />}
                            Run post-commit verification
                        </button>
                    </div>
                </div>
                {actionError && (
                    <p
                        role="alert"
                        className="mt-3 rounded-lg border border-red-200 bg-red-50 p-3 text-sm text-red-800 dark:border-red-900 dark:bg-red-950/30 dark:text-red-200"
                    >
                        {actionError}
                    </p>
                )}
                {correctiveLineageExists && (
                    <div className="mt-3 rounded-lg border border-violet-200 bg-violet-50 p-3 text-sm text-violet-950 dark:border-violet-900 dark:bg-violet-950/30 dark:text-violet-100">
                        <strong>Corrective remediation lineage exists.</strong> Plain post-commit verification is
                        unavailable for this batch. Open the corrective child batch, complete and verify that child,
                        then use root-chain remediated verification there.
                        <div className="mt-2 flex flex-wrap gap-2">
                            {correctiveChildren.map((child) => (
                                <button
                                    key={child.id}
                                    type="button"
                                    className={buttonSecondary}
                                    onClick={() => onSelectBatch(child.id)}
                                    title={`Open exact corrective child batch ${child.id}`}
                                >
                                    Open corrective child {child.id.slice(0, 8)} · {titleize(child.status)}
                                </button>
                            ))}
                        </div>
                    </div>
                )}
                {showInitialCommitPanel && (
                    <div className="mt-3 rounded-xl border border-teal-200 bg-teal-50/60 p-4 dark:border-teal-900 dark:bg-teal-950/30">
                        <div className="flex flex-col gap-3">
                            <div className="flex flex-wrap items-center justify-between gap-2">
                                <div>
                                    <h3 className="text-sm font-semibold text-teal-950 dark:text-teal-100">
                                        {batchStatus === 'committing'
                                            ? 'Resume initial migration commit'
                                            : 'Approve & commit initial migration'}
                                    </h3>
                                    <p className="mt-0.5 text-xs text-teal-900/80 dark:text-teal-200/80">
                                        Applies approved reference data, posts journal history, and stages bank
                                        transactions via canonical ingestion. Completed steps replay idempotently if
                                        resumed.
                                    </p>
                                </div>
                                <button
                                    type="button"
                                    className={buttonSecondary}
                                    disabled={initialCommitPreviewLoading || running !== null}
                                    onClick={() => void loadInitialCommitPreview()}
                                >
                                    <RefreshCw
                                        className={cx('h-4 w-4', initialCommitPreviewLoading && 'animate-spin')}
                                    />
                                    Refresh preview
                                </button>
                            </div>
                            {initialCommitPreviewLoading && !initialCommitPreview ? (
                                <p className="flex items-center gap-2 text-xs text-teal-900 dark:text-teal-200">
                                    <Loader2 className="h-3.5 w-3.5 animate-spin" /> Loading commit preview…
                                </p>
                            ) : initialCommitPreview ? (
                                <>
                                    <dl className="grid grid-cols-1 gap-2 sm:grid-cols-3">
                                        <div className="rounded-lg border border-teal-200/80 bg-white/80 px-3 py-2 dark:border-teal-900/80 dark:bg-slate-900/70">
                                            <dt className="text-xs text-slate-500 dark:text-slate-400">
                                                Reference objects
                                            </dt>
                                            <dd className="text-base font-semibold text-slate-900 dark:text-slate-100">
                                                {initialCommitPreview.reference_object_count}
                                            </dd>
                                        </div>
                                        <div className="rounded-lg border border-teal-200/80 bg-white/80 px-3 py-2 dark:border-teal-900/80 dark:bg-slate-900/70">
                                            <dt className="text-xs text-slate-500 dark:text-slate-400">
                                                Journal / opening objects
                                            </dt>
                                            <dd className="text-base font-semibold text-slate-900 dark:text-slate-100">
                                                {initialCommitPreview.journal_object_count}
                                            </dd>
                                        </div>
                                        <div className="rounded-lg border border-teal-200/80 bg-white/80 px-3 py-2 dark:border-teal-900/80 dark:bg-slate-900/70">
                                            <dt className="text-xs text-slate-500 dark:text-slate-400">
                                                Bank transactions to stage
                                            </dt>
                                            <dd className="text-base font-semibold text-slate-900 dark:text-slate-100">
                                                {initialCommitPreview.bank_object_count}
                                            </dd>
                                        </div>
                                    </dl>
                                    {initialCommitPreview.completed_operations.length > 0 && (
                                        <p className="text-xs text-teal-900 dark:text-teal-200">
                                            Already completed (will replay idempotently):{' '}
                                            <strong>
                                                {initialCommitPreview.completed_operations
                                                    .map((op) => titleize(op))
                                                    .join(', ')}
                                            </strong>
                                        </p>
                                    )}
                                    {initialCommitPreview.blocking_reason && (
                                        <p className="text-xs font-medium text-amber-800 dark:text-amber-200">
                                            {initialCommitPreview.blocking_reason}
                                        </p>
                                    )}
                                    {canManage && initialCommitPreview.can_commit && (
                                        <div className="flex flex-col gap-3 border-t border-teal-200/80 pt-3 dark:border-teal-900/80">
                                            <label className="flex items-start gap-2.5 text-sm text-slate-800 dark:text-slate-100">
                                                <input
                                                    type="checkbox"
                                                    checked={initialCommitApproved}
                                                    onChange={(event) => setInitialCommitApproved(event.target.checked)}
                                                    className="mt-1 h-4 w-4 rounded border-slate-300 text-teal-600 focus:ring-teal-500"
                                                />
                                                <span>
                                                    I have reviewed pre-commit report{' '}
                                                    <code className="text-xs">
                                                        {initialCommitPreview.pre_commit_verification_report_id?.slice(
                                                            0,
                                                            8,
                                                        )}
                                                    </code>{' '}
                                                    and explicitly approve committing these records to Books.
                                                </span>
                                            </label>
                                            <div className="flex flex-col gap-2 sm:flex-row sm:items-end">
                                                <div className="flex-1">
                                                    <label htmlFor="initial-commit-note" className={labelClass}>
                                                        Approval note (optional)
                                                    </label>
                                                    <input
                                                        id="initial-commit-note"
                                                        type="text"
                                                        value={initialCommitNote}
                                                        onChange={(event) => setInitialCommitNote(event.target.value)}
                                                        placeholder="e.g. Verified COA and trial balance against QBO export"
                                                        className={inputClass}
                                                    />
                                                </div>
                                                <button
                                                    type="button"
                                                    className={buttonPrimary}
                                                    disabled={!initialCommitApproved || running !== null}
                                                    onClick={() => void runInitialCommit()}
                                                >
                                                    {running === 'initial-commit' && (
                                                        <Loader2 className="h-4 w-4 animate-spin" />
                                                    )}
                                                    {initialCommitPreview.resumable
                                                        ? 'Resume initial commit'
                                                        : 'Approve & commit initial migration'}
                                                </button>
                                            </div>
                                        </div>
                                    )}
                                </>
                            ) : null}
                        </div>
                    </div>
                )}
                {!['mapping_review', 'validating'].includes(batchStatus) &&
                    !['committed', 'remediating', 'verifying'].includes(batchStatus) &&
                    !showInitialCommitPanel && (
                        <p className="mt-3 rounded-lg border border-slate-200 bg-slate-50 p-3 text-sm text-slate-600 dark:border-slate-800 dark:bg-slate-950/40 dark:text-slate-300">
                            Verification actions are unavailable in batch status{' '}
                            <strong>{titleize(batchStatus)}</strong>. Existing immutable reports remain readable below.
                        </p>
                    )}
            </div>

            <div className="grid min-w-0 gap-0">
                <aside className="border-b border-slate-200 p-4 dark:border-slate-800">
                    <h3 className="text-xs font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
                        Immutable reports
                    </h3>
                    {reportsLoading ? (
                        <p className="mt-3 flex items-center gap-2 text-sm text-slate-500 dark:text-slate-400">
                            <Loader2 className="h-4 w-4 animate-spin" /> Loading reports…
                        </p>
                    ) : reportsError ? (
                        <p role="alert" className="mt-3 text-sm text-red-700 dark:text-red-300">
                            {reportsError}
                        </p>
                    ) : reports.length === 0 ? (
                        <p className="mt-3 text-sm text-slate-500 dark:text-slate-400">
                            No verification reports yet. Run the appropriate validation when the batch reaches a
                            truthful status.
                        </p>
                    ) : (
                        <ul
                            className="mt-3 grid gap-2 @sm:grid-cols-2 @xl:grid-cols-3"
                            aria-label="Verification reports"
                        >
                            {reports.map((item) => (
                                <li key={item.id}>
                                    <button
                                        type="button"
                                        onClick={() => setSelectedReportId(item.id)}
                                        className={cx(
                                            'w-full rounded-xl border p-3 text-left transition focus:outline-none focus:ring-2 focus:ring-teal-500',
                                            selectedReportId === item.id
                                                ? 'border-teal-500 bg-teal-50 dark:bg-teal-950/30'
                                                : 'border-slate-200 bg-white hover:bg-slate-50 dark:border-slate-800 dark:bg-slate-900 dark:hover:bg-slate-800',
                                        )}
                                    >
                                        <div className="flex items-center justify-between gap-2">
                                            <span className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                                                {titleize(item.verification_type)}
                                            </span>
                                            <span
                                                className={cx(
                                                    'rounded-full border px-2 py-0.5 text-[11px] font-semibold',
                                                    resultClasses(item.overall_result),
                                                )}
                                            >
                                                {verificationResultLabel(item.overall_result)}
                                            </span>
                                        </div>
                                        <div className="mt-1 text-xs text-slate-500 dark:text-slate-400">
                                            Critical {item.critical_count} · Blocking {item.blocking_count}
                                        </div>
                                        <div className="mt-1 break-all font-mono text-[11px] text-slate-500 dark:text-slate-400">
                                            {item.report_sha256}
                                        </div>
                                    </button>
                                </li>
                            ))}
                        </ul>
                    )}
                </aside>

                <div className="min-w-0 p-4">
                    {detailLoading ? (
                        <div className="flex items-center gap-3 rounded-xl border border-slate-200 p-5 text-sm text-slate-600 dark:border-slate-800 dark:text-slate-300">
                            <Loader2 className="h-4 w-4 animate-spin" /> Loading exact immutable report evidence…
                        </div>
                    ) : detailError ? (
                        <div
                            role="alert"
                            className="rounded-xl border border-red-200 bg-red-50 p-5 text-sm text-red-800 dark:border-red-900 dark:bg-red-950/30 dark:text-red-200"
                        >
                            Exact report evidence unavailable: {detailError}. Acceptance and remediation actions remain
                            disabled.
                        </div>
                    ) : !detail || !report ? (
                        <div className="rounded-xl border border-dashed border-slate-300 p-6 text-center text-sm text-slate-500 dark:border-slate-700 dark:text-slate-400">
                            Select a verification report to inspect exact control totals and exceptions.
                        </div>
                    ) : (
                        <div className="space-y-5">
                            <div className="rounded-xl border border-slate-200 p-4 dark:border-slate-800">
                                <div className="flex flex-col gap-3 @lg:flex-row @lg:items-start @lg:justify-between">
                                    <div>
                                        <div className="flex flex-wrap items-center gap-2">
                                            <h3 className="text-base font-semibold text-slate-950 dark:text-slate-50">
                                                {titleize(report.verification_type)} report
                                            </h3>
                                            <span
                                                className={cx(
                                                    'rounded-full border px-2 py-0.5 text-xs font-semibold',
                                                    resultClasses(report.overall_result),
                                                )}
                                            >
                                                {verificationResultLabel(report.overall_result)}
                                            </span>
                                        </div>
                                        <p className="mt-1 text-sm text-slate-600 dark:text-slate-300">
                                            {report.overall_result === 'passed_with_remediation'
                                                ? 'This chain passed only after corrective remediation; the original failed report remains immutable and linked.'
                                                : report.overall_result === 'documented_difference'
                                                  ? 'Differences require immutable owner/accountant acceptance bound to this exact report hash before they can count as accepted.'
                                                  : report.overall_result === 'passed'
                                                    ? 'All controls in this exact report passed without corrective remediation provenance.'
                                                    : 'This result is not acceptable verification until remediation or explicit documented-difference acceptance resolves the evidence.'}
                                        </p>
                                    </div>
                                    {report.overall_result === 'documented_difference' && (
                                        <button
                                            type="button"
                                            className={buttonPrimary}
                                            onClick={() => setAcceptanceOpen(true)}
                                            disabled={!canAccept}
                                        >
                                            <ShieldCheck className="h-4 w-4" /> Accept documented differences
                                        </button>
                                    )}
                                </div>
                                {report.overall_result === 'documented_difference' && !canAccept && (
                                    <p className="mt-3 rounded-lg border border-amber-200 bg-amber-50 p-3 text-sm text-amber-900 dark:border-amber-900 dark:bg-amber-950/30 dark:text-amber-100">
                                        Acceptance is disabled unless exact evidence is loaded, open differences remain,
                                        and the signer is an owner or accountant.
                                    </p>
                                )}
                                <dl className="mt-4 grid gap-3 text-sm @sm:grid-cols-2 @3xl:grid-cols-4">
                                    <div>
                                        <dt className="text-xs text-slate-500">Report ID</dt>
                                        <dd className="break-all font-mono text-xs">{report.id}</dd>
                                    </div>
                                    <div>
                                        <dt className="text-xs text-slate-500">Input snapshot</dt>
                                        <dd className="break-all font-mono text-xs">
                                            {report.input_snapshot_id ?? 'Unavailable'}
                                        </dd>
                                    </div>
                                    <div>
                                        <dt className="text-xs text-slate-500">Verifier/rules</dt>
                                        <dd className="text-xs">
                                            {report.verifier_version} · {report.rules_version}
                                        </dd>
                                    </div>
                                    <div>
                                        <dt className="text-xs text-slate-500">Report SHA-256</dt>
                                        <dd className="break-all font-mono text-xs">{report.report_sha256}</dd>
                                    </div>
                                </dl>
                            </div>

                            {detail.report.summary?.corrective_remediation ? (
                                <div className="rounded-xl border border-teal-200 bg-teal-50 p-4 dark:border-teal-900 dark:bg-teal-950/30">
                                    <h3 className="flex items-center gap-2 text-sm font-semibold text-teal-950 dark:text-teal-100">
                                        <Wrench className="h-4 w-4" /> Corrective remediation provenance
                                    </h3>
                                    <div className="mt-3">
                                        <EvidenceTable
                                            value={detail.report.summary.corrective_remediation}
                                            caption="Corrective remediation provenance evidence"
                                        />
                                    </div>
                                </div>
                            ) : null}

                            <ControlTotals controls={controls} exceptions={exceptions} />

                            <ExceptionBrowser
                                exceptions={filteredExceptions}
                                allCount={exceptions.length}
                                controls={controls}
                                inventoryObjects={inventoryObjects}
                                severity={severityFilter}
                                status={statusFilter}
                                query={query}
                                setSeverity={setSeverityFilter}
                                setStatus={setStatusFilter}
                                setQuery={setQuery}
                                expanded={expandedExceptions}
                                toggle={(id) => toggleSet(setExpandedExceptions, id)}
                                canManage={canManage}
                                ownerOrAccountant={role === 'owner' || role === 'accountant'}
                                onResolutionAction={(exception, action) =>
                                    setResolutionRequest({ exceptionId: exception.id, action })
                                }
                            />

                            <AcceptanceHistory detail={detail} />

                            {remediationReport && (
                                <div className="rounded-xl border border-red-200 bg-red-50 p-4 dark:border-red-900 dark:bg-red-950/25">
                                    <h3 className="flex items-center gap-2 text-sm font-semibold text-red-950 dark:text-red-100">
                                        <AlertTriangle className="h-4 w-4" /> Corrective remediation review
                                    </h3>
                                    <p className="mt-1 text-sm leading-6 text-red-900 dark:text-red-100">
                                        Corrective remediation creates a child batch bound to report{' '}
                                        <code className="break-all font-mono text-xs">{report.id}</code> and hash{' '}
                                        <code className="break-all font-mono text-xs">{report.report_sha256}</code>.
                                        Journal correction is reversal-only; original posted journals are never edited.
                                    </p>
                                    <p className="mt-3 text-xs leading-5 text-red-900 dark:text-red-100">
                                        Only exact non-matched journal-group controls and exact object-bound evidence
                                        are selectable. If that evidence is unavailable, remediation scope stays
                                        unavailable; healthy or unlinked journal groups are never inferred.
                                    </p>
                                    <div className="mt-4 grid gap-4 @md:grid-cols-2 @3xl:grid-cols-3">
                                        <RemediationChecklist
                                            title={`Journal groups in exact report (${journalCandidates.length})`}
                                            empty="No exact failing or unresolved journal-group evidence is available; scope is unavailable rather than widened."
                                            values={journalCandidates}
                                            selected={selectedJournalKeys}
                                            toggle={(value) => toggleSet(setSelectedJournalKeys, value)}
                                        />
                                        <RemediationChecklist
                                            title={`Bank objects (${bankCandidates.length})`}
                                            empty="No exact bank object identity evidence is available from open exceptions in this report."
                                            values={bankCandidates}
                                            selected={selectedBankIds}
                                            toggle={(value) => toggleSet(setSelectedBankIds, value)}
                                        />
                                        <div className="rounded-lg border border-red-200 bg-white p-3 dark:border-red-900 dark:bg-slate-900">
                                            <h4 className="text-sm font-semibold text-slate-950 dark:text-slate-50">
                                                Corrective mapping decisions ({correctiveDecisions.length})
                                            </h4>
                                            {correctiveDecisions.length === 0 ? (
                                                <p className="mt-2 text-xs leading-5 text-slate-600 dark:text-slate-300">
                                                    No immutable corrective mapping decision is bound to this exact
                                                    parent batch/report yet. Use the approved mappings below to record
                                                    one when target correction is required.
                                                </p>
                                            ) : (
                                                <div className="mt-2 space-y-2">
                                                    {correctiveDecisions.map(({ mapping, decision }) => (
                                                        <label
                                                            key={decision.id}
                                                            className="flex items-start gap-2 text-xs text-slate-700 dark:text-slate-300"
                                                        >
                                                            <input
                                                                type="checkbox"
                                                                className="mt-0.5"
                                                                checked={Boolean(selectedDecisionScopes[decision.id])}
                                                                onChange={() => toggleCorrectiveDecision(decision.id)}
                                                            />
                                                            <span>
                                                                <span className="font-semibold">
                                                                    {mapping.subject_type} · decision version{' '}
                                                                    {decision.mapping_version}
                                                                </span>
                                                                <span className="block break-all font-mono text-[11px]">
                                                                    {decision.id}
                                                                </span>
                                                            </span>
                                                        </label>
                                                    ))}
                                                </div>
                                            )}
                                        </div>
                                    </div>
                                    {approvedMappings.length > 0 && correctiveContext && (
                                        <details className="mt-4 rounded-lg border border-red-200 bg-white p-3 dark:border-red-900 dark:bg-slate-900">
                                            <summary className="cursor-pointer text-sm font-semibold text-slate-950 dark:text-slate-50">
                                                Record corrective mapping redecision from approved mappings (
                                                {approvedMappings.length})
                                            </summary>
                                            <div className="mt-3 grid gap-2 @lg:grid-cols-2">
                                                {approvedMappings.map((mapping) => (
                                                    <div
                                                        key={mapping.state_id}
                                                        className="flex items-center justify-between gap-3 rounded-lg border border-slate-200 p-2 dark:border-slate-800"
                                                    >
                                                        <div className="min-w-0 text-xs">
                                                            <div className="font-semibold text-slate-900 dark:text-slate-100">
                                                                {mapping.subject_type} · {mapping.subject_key}
                                                            </div>
                                                            <div className="text-slate-500">
                                                                Current version {mapping.mapping_version}; signoff
                                                                creates a new immutable version.
                                                            </div>
                                                        </div>
                                                        <button
                                                            type="button"
                                                            className={buttonSecondary}
                                                            onClick={() =>
                                                                onCorrectiveSignoff(mapping, correctiveContext)
                                                            }
                                                        >
                                                            Corrective signoff
                                                        </button>
                                                    </div>
                                                ))}
                                            </div>
                                        </details>
                                    )}
                                    <div className="mt-4 flex flex-wrap gap-2">
                                        <button
                                            type="button"
                                            className={buttonPrimary}
                                            disabled={
                                                !mayCreateRemediation ||
                                                creatingRemediation ||
                                                remediationJournalSelection.length +
                                                    remediationBankSelection.length +
                                                    remediationDecisionSelection.length ===
                                                    0
                                            }
                                            onClick={() => void createRemediation()}
                                        >
                                            {creatingRemediation && <Loader2 className="h-4 w-4 animate-spin" />}
                                            Create corrective child batch
                                        </button>
                                        <button
                                            type="button"
                                            className={dangerButton}
                                            disabled={
                                                !canManage ||
                                                running !== null ||
                                                !['remediation_required', 'remediating'].includes(batchStatus)
                                            }
                                            onClick={() => setTerminalOpen(true)}
                                        >
                                            Terminal remediation rejection
                                        </button>
                                    </div>
                                    {mayCreateRemediation && correctiveEligibility?.recovery_required && (
                                        <p className="mt-2 text-xs text-red-800 dark:text-red-200">
                                            Server evidence shows the prior verified corrective binding is stale.
                                            Creating this replacement records exact recovery evidence before binding the
                                            latest report.
                                        </p>
                                    )}
                                    {!mayCreateRemediation && (
                                        <p className="mt-2 text-xs text-red-800 dark:text-red-200">
                                            Creation is enabled only when the server determines this exact latest report
                                            can be remediated. At least one explicit journal, bank, or corrective
                                            mapping scope must be selected.
                                        </p>
                                    )}
                                </div>
                            )}
                        </div>
                    )}
                    <div className="mt-5">
                        <RemediationStatus
                            batchKind={batchKind}
                            batchStatus={batchStatus}
                            batchConfig={batchConfig}
                            parentBatchId={parentBatchId}
                            remediatesReportId={remediatesReportId}
                            operations={operationRows}
                            links={remediationLinks}
                            targetLinkCount={targetLinkCount}
                            targetLinkPreviewLimit={targetLinkPreviewLimit}
                            batchEvents={batchEvents}
                            batchEventCount={batchEventCount}
                            batchEventPreviewLimit={batchEventPreviewLimit}
                            running={running}
                            canManage={canManage}
                            onCommit={commitCorrective}
                            onRunRemediated={runRemediatedVerification}
                        />
                    </div>
                </div>
            </div>

            {acceptanceOpen && detail && report && (
                <AcceptanceModal
                    slug={slug}
                    detail={detail}
                    openRows={openRows}
                    canSubmit={canAccept}
                    onClose={() => setAcceptanceOpen(false)}
                    onComplete={async () => {
                        setAcceptanceOpen(false);
                        await onBatchChanged();
                        await loadReports();
                        await loadDetail(report.id);
                    }}
                />
            )}
            {resolutionRequest && resolutionException && (
                <ExceptionResolutionModal
                    slug={slug}
                    exception={resolutionException}
                    action={resolutionRequest.action}
                    canManage={canManage}
                    ownerOrAccountant={role === 'owner' || role === 'accountant'}
                    onClose={() => setResolutionRequest(null)}
                    onRefreshEvidence={refreshReportEvidence}
                    onComplete={async () => {
                        setResolutionRequest(null);
                        await refreshReportEvidence();
                    }}
                />
            )}
            {terminalOpen && report && (
                <TerminalRejectionModal
                    report={report}
                    running={running !== null}
                    onClose={() => setTerminalOpen(false)}
                    onSubmit={async (terminalStatus, reason) => {
                        const payload = await runPost(
                            'terminal-rejection',
                            `/migration/batches/${batchId}/terminal-remediation-rejection`,
                            {
                                remediates_verification_report_id: report.id,
                                terminal_status: terminalStatus,
                                reason,
                            },
                            'Terminal remediation rejection recorded as immutable blocking chain evidence.',
                        );
                        if (payload) setTerminalOpen(false);
                    }}
                />
            )}
        </section>
    );
}

function ControlTotals({
    controls,
    exceptions,
}: {
    controls: VerificationControlTotal[];
    exceptions: VerificationException[];
}) {
    const families = controlsByFamily(controls);
    return (
        <div className="rounded-xl border border-slate-200 dark:border-slate-800">
            <div className="border-b border-slate-200 p-4 dark:border-slate-800">
                <h3 className="text-sm font-semibold text-slate-950 dark:text-slate-50">Control totals by family</h3>
                <p className="mt-1 text-xs text-slate-500 dark:text-slate-400">
                    Exact scale-8/backend JSON values are shown without rounding, synthesis, or recomputation.
                </p>
            </div>
            {families.length === 0 ? (
                <p className="p-4 text-sm text-slate-500 dark:text-slate-400">
                    This report contains no control totals.
                </p>
            ) : (
                families.map(([family, rows]) => (
                    <details
                        key={family}
                        open
                        className="border-b border-slate-200 last:border-0 dark:border-slate-800"
                    >
                        <summary className="cursor-pointer bg-slate-50 px-4 py-3 text-sm font-semibold text-slate-900 dark:bg-slate-950/50 dark:text-slate-100">
                            {titleize(family)} · {rows.length} control(s)
                        </summary>
                        <div className="overflow-x-auto">
                            <table
                                className="min-w-full border-collapse text-left text-xs"
                                aria-label={`${titleize(family)} control totals`}
                            >
                                <thead className="bg-white dark:bg-slate-900">
                                    <tr className="border-b border-slate-200 dark:border-slate-800">
                                        {[
                                            'Subject',
                                            'Measure',
                                            'Scope',
                                            'Expected',
                                            'Actual',
                                            'Delta',
                                            'Counts',
                                            'Result',
                                            'Exceptions',
                                        ].map((heading) => (
                                            <th
                                                key={heading}
                                                className="px-3 py-2 font-semibold text-slate-600 dark:text-slate-300"
                                            >
                                                {heading}
                                            </th>
                                        ))}
                                    </tr>
                                </thead>
                                <tbody>
                                    {rows.map((control) => {
                                        const related = exceptions.filter(
                                            (exception) => exception.control_total_id === control.id,
                                        );
                                        return (
                                            <tr
                                                key={control.id}
                                                className="border-b border-slate-100 align-top last:border-0 dark:border-slate-800"
                                            >
                                                <td className="max-w-48 px-3 py-2">
                                                    <div className="font-semibold">
                                                        {titleize(control.subject_type)}
                                                    </div>
                                                    <div className="break-all font-mono text-[11px] text-slate-500">
                                                        {control.subject_key}
                                                    </div>
                                                </td>
                                                <td className="px-3 py-2">{titleize(control.measure)}</td>
                                                <td className="max-w-44 px-3 py-2 text-[11px] text-slate-500">
                                                    {[
                                                        control.period_start &&
                                                            `${control.period_start}—${control.period_end ?? ''}`,
                                                        control.currency_code,
                                                        control.accounting_basis,
                                                    ]
                                                        .filter(Boolean)
                                                        .join(' · ') || '—'}
                                                </td>
                                                <td className="px-3 py-2 font-mono">
                                                    {exactValue(control.expected_value)}
                                                </td>
                                                <td className="px-3 py-2 font-mono">
                                                    {exactValue(control.actual_value)}
                                                </td>
                                                <td className="px-3 py-2 font-mono font-semibold">
                                                    {exactValue(control.delta_value)}
                                                </td>
                                                <td className="px-3 py-2 font-mono">
                                                    {[
                                                        control.expected_count,
                                                        control.actual_count,
                                                        control.count_delta,
                                                    ].some((value) => value !== null)
                                                        ? `${exactValue(control.expected_count)} / ${exactValue(control.actual_count)} / Δ ${exactValue(control.count_delta)}`
                                                        : '—'}
                                                </td>
                                                <td className="px-3 py-2">
                                                    <span
                                                        className={cx(
                                                            'rounded-full border px-2 py-0.5 font-semibold',
                                                            resultClasses(control.result),
                                                        )}
                                                    >
                                                        {titleize(control.result)}
                                                    </span>
                                                    <div className="mt-1 break-all font-mono text-[10px] text-slate-500">
                                                        {control.canonical_comparison_sha256}
                                                    </div>
                                                </td>
                                                <td className="px-3 py-2">
                                                    {related.length === 0
                                                        ? '—'
                                                        : related.map((exception) => (
                                                              <div
                                                                  key={exception.id}
                                                                  className="mb-1 text-[11px] text-amber-700 dark:text-amber-300"
                                                              >
                                                                  {exception.reason_code}
                                                              </div>
                                                          ))}
                                                </td>
                                            </tr>
                                        );
                                    })}
                                </tbody>
                            </table>
                        </div>
                    </details>
                ))
            )}
        </div>
    );
}

function ExceptionBrowser({
    exceptions,
    allCount,
    controls,
    inventoryObjects,
    severity,
    status,
    query,
    setSeverity,
    setStatus,
    setQuery,
    expanded,
    toggle,
    canManage,
    ownerOrAccountant,
    onResolutionAction,
}: {
    exceptions: VerificationException[];
    allCount: number;
    controls: VerificationControlTotal[];
    inventoryObjects: VerificationInventoryObject[];
    severity: string;
    status: string;
    query: string;
    setSeverity: (value: string) => void;
    setStatus: (value: string) => void;
    setQuery: (value: string) => void;
    expanded: Set<string>;
    toggle: (id: string) => void;
    canManage: boolean;
    ownerOrAccountant: boolean;
    onResolutionAction: (exception: ExceptionRecoveryTarget, action: ExceptionResolutionAction) => void;
}) {
    return (
        <div className="@container rounded-xl border border-slate-200 dark:border-slate-800">
            <div className="border-b border-slate-200 p-4 dark:border-slate-800">
                <div className="flex flex-col gap-3 @lg:flex-row @lg:items-end @lg:justify-between">
                    <div>
                        <h3 className="text-sm font-semibold text-slate-950 dark:text-slate-50">
                            Exception drill-down
                        </h3>
                        <p className="mt-1 text-xs text-slate-500 dark:text-slate-400">
                            {exceptions.length} of {allCount} exception rows shown. Filtering never alters evidence.
                        </p>
                    </div>
                    <div className="grid gap-2 @sm:grid-cols-3 @lg:w-2/3">
                        <label className="text-xs font-medium text-slate-600 dark:text-slate-300">
                            Severity
                            <select
                                value={severity}
                                onChange={(e) => setSeverity(e.target.value)}
                                className={cx(inputClass, 'mt-1 min-h-10')}
                            >
                                <option value="all">All</option>
                                <option value="critical">Critical</option>
                                <option value="warning">Warning</option>
                                <option value="info">Info</option>
                            </select>
                        </label>
                        <label className="text-xs font-medium text-slate-600 dark:text-slate-300">
                            Status
                            <select
                                value={status}
                                onChange={(e) => setStatus(e.target.value)}
                                className={cx(inputClass, 'mt-1 min-h-10')}
                            >
                                <option value="all">All</option>
                                <option value="open">Open</option>
                                <option value="acknowledged">Acknowledged</option>
                                <option value="accepted">Accepted</option>
                                <option value="resolved">Resolved</option>
                            </select>
                        </label>
                        <label className="text-xs font-medium text-slate-600 dark:text-slate-300">
                            Search
                            <input
                                value={query}
                                onChange={(e) => setQuery(e.target.value)}
                                className={cx(inputClass, 'mt-1 min-h-10')}
                                placeholder="Reason, object, or UUID"
                            />
                        </label>
                    </div>
                </div>
            </div>
            {exceptions.length === 0 ? (
                <p className="p-4 text-sm text-slate-500 dark:text-slate-400">
                    No exceptions match the current filters.
                </p>
            ) : (
                <ul className="divide-y divide-slate-200 dark:divide-slate-800">
                    {exceptions.map((exception) => {
                        const control = controls.find((row) => row.id === exception.control_total_id);
                        const object = inventoryObjects.find(
                            (row) =>
                                row.id === exception.migration_object_id ||
                                row.object_identity_id === exception.object_identity_id,
                        );
                        const open = expanded.has(exception.id);
                        return (
                            <li key={exception.id}>
                                <button
                                    type="button"
                                    onClick={() => toggle(exception.id)}
                                    aria-expanded={open}
                                    className="flex w-full items-start gap-3 p-4 text-left hover:bg-slate-50 focus:outline-none focus:ring-2 focus:ring-teal-500 dark:hover:bg-slate-800/60"
                                >
                                    {open ? (
                                        <ChevronDown className="mt-1 h-4 w-4" />
                                    ) : (
                                        <ChevronRight className="mt-1 h-4 w-4" />
                                    )}
                                    <span className="min-w-0 flex-1">
                                        <span className="flex flex-wrap items-center gap-2">
                                            <span
                                                className={cx(
                                                    'rounded-full border px-2 py-0.5 text-[11px] font-semibold',
                                                    severityClasses(exception.severity),
                                                )}
                                            >
                                                {titleize(exception.severity)}
                                            </span>
                                            <span className="font-mono text-xs font-semibold text-slate-800 dark:text-slate-200">
                                                {exception.reason_code}
                                            </span>
                                            <span className="rounded bg-slate-100 px-1.5 py-0.5 text-[11px] dark:bg-slate-800">
                                                {titleize(exception.status)}
                                            </span>
                                        </span>
                                        <span className="mt-1 block text-sm text-slate-700 dark:text-slate-300">
                                            {exception.owner_explanation}
                                        </span>
                                    </span>
                                </button>
                                {open && (
                                    <div className="grid gap-3 bg-slate-50 p-4 text-xs dark:bg-slate-950/40 @xl:grid-cols-2 @3xl:grid-cols-3">
                                        <div>
                                            <h4 className="font-semibold">Exception evidence</h4>
                                            <EvidenceTable
                                                value={{
                                                    id: exception.id,
                                                    control_total_id: exception.control_total_id,
                                                    object_identity_id: exception.object_identity_id,
                                                    migration_object_id: exception.migration_object_id,
                                                    object_source_type: exception.object_source_type,
                                                    object_source_identity_key: exception.object_source_identity_key,
                                                    object_identity_basis: exception.object_identity_basis,
                                                    object_journal_group_key: exception.object_journal_group_key,
                                                    severity: exception.severity,
                                                    reason_code: exception.reason_code,
                                                    status: exception.status,
                                                    exact_version: exception.version,
                                                    verification_report_id: exception.verification_report_id,
                                                    verification_report_sha256: exception.verification_report_sha256,
                                                }}
                                                caption="Exception immutable identifiers"
                                            />
                                        </div>
                                        <div>
                                            <h4 className="font-semibold">Linked control</h4>
                                            {control ? (
                                                <EvidenceTable
                                                    value={{
                                                        report_kind: control.report_kind,
                                                        subject_type: control.subject_type,
                                                        subject_key: control.subject_key,
                                                        measure: control.measure,
                                                        result: control.result,
                                                        expected_value: control.expected_value,
                                                        actual_value: control.actual_value,
                                                        delta_value: control.delta_value,
                                                    }}
                                                    caption="Linked control total evidence"
                                                />
                                            ) : (
                                                <p className="mt-2 text-slate-500">No control-total linkage stored.</p>
                                            )}
                                        </div>
                                        <div>
                                            <h4 className="font-semibold">Object lineage</h4>
                                            {object ? (
                                                <EvidenceTable
                                                    value={object}
                                                    caption="Linked migration object lineage"
                                                />
                                            ) : (
                                                <p className="mt-2 text-slate-500">
                                                    No inventory object linkage is available in the bounded batch
                                                    preview.
                                                </p>
                                            )}
                                        </div>
                                        <ExceptionRecoveryEvidence
                                            exception={exception}
                                            canManage={canManage}
                                            ownerOrAccountant={ownerOrAccountant}
                                            onResolutionAction={onResolutionAction}
                                        />
                                    </div>
                                )}
                            </li>
                        );
                    })}
                </ul>
            )}
        </div>
    );
}

export function ExceptionRecoveryEvidence({
    exception,
    canManage,
    ownerOrAccountant,
    onResolutionAction,
}: {
    exception: ExceptionRecoveryTarget;
    canManage: boolean;
    ownerOrAccountant: boolean;
    onResolutionAction: (exception: ExceptionRecoveryTarget, action: ExceptionResolutionAction) => void;
}) {
    const linked = exception.linked_exact_evidence;
    const supersessionClosure = terminalArchiveSupersessionClosure(exception);
    const actions: Array<{ action: ExceptionResolutionAction; label: string }> = [
        { action: 'acknowledged', label: 'Acknowledge' },
        { action: 'resolved', label: 'Resolve' },
        { action: 'accepted', label: 'Accept' },
    ];
    return (
        <div className="@container rounded-lg border border-slate-200 bg-white p-3 dark:border-slate-800 dark:bg-slate-900 @xl:col-span-2 @3xl:col-span-3">
            <div className="flex flex-col gap-3 @2xl:flex-row @2xl:items-start @2xl:justify-between">
                <div className="min-w-0 flex-1">
                    <h4 className="font-semibold">Exact recovery evidence</h4>
                    <p className="mt-1 text-[11px] leading-5 text-slate-500 dark:text-slate-400">
                        Backend-projected exception version {exception.version}; acknowledgments are visible review
                        markers only and are not closure. Resolved/accepted transitions use the exact version and
                        backend-validated immutable evidence.
                    </p>
                    <div className="mt-2 grid gap-2 text-[11px] @sm:grid-cols-2">
                        <div className="rounded bg-slate-50 p-2 dark:bg-slate-950/50">
                            <div className="font-semibold">Verification report</div>
                            <div className="mt-1 break-all font-mono">
                                {linked.verification_report?.verification_report_id ?? 'Unavailable'}
                            </div>
                            <div className="break-all font-mono text-slate-500">
                                SHA-256 {linked.verification_report?.report_sha256 ?? 'Unavailable'}
                            </div>
                        </div>
                        <div className="rounded bg-slate-50 p-2 dark:bg-slate-950/50">
                            <div className="font-semibold">
                                Linked parallel comparisons ({linked.parallel_comparisons.length})
                            </div>
                            {linked.parallel_comparisons.length === 0 ? (
                                <div className="mt-1 text-slate-500">No linked comparison evidence.</div>
                            ) : (
                                linked.parallel_comparisons.map((comparison) => (
                                    <div key={comparison.comparison_id} className="mt-1 break-all font-mono">
                                        {comparison.comparison_id} · root-chain {comparison.root_chain_sequence}
                                        <div className="text-slate-500">
                                            SHA-256 {comparison.canonical_comparison_sha256}
                                        </div>
                                    </div>
                                ))
                            )}
                        </div>
                    </div>
                    {supersessionClosure ? (
                        <div
                            className={cx(
                                'mt-2 rounded border p-2 text-[11px]',
                                supersessionClosure.closureValid
                                    ? 'border-emerald-200 bg-emerald-50 text-emerald-950 dark:border-emerald-900 dark:bg-emerald-950/30 dark:text-emerald-100'
                                    : 'border-red-200 bg-red-50 text-red-950 dark:border-red-900 dark:bg-red-950/30 dark:text-red-100',
                            )}
                        >
                            <div className="font-semibold">System terminal-archive supersession closure</div>
                            <p className="mt-1 leading-5">
                                Backend lifecycle closure {supersessionClosure.lifecycleClosure}; closure evidence is{' '}
                                {supersessionClosure.closureValid ? 'valid' : 'not valid'}. The wrong archive remains
                                immutable history and the replacement archive is new immutable evidence. Manual
                                Accept/Resolve actions are not available for this closed exception.
                            </p>
                            <div className="mt-2">
                                <EvidenceTable
                                    value={{
                                        exception_status: exception.status,
                                        current_projected_exception_version: exception.version,
                                        exact_submitted_exception_version: supersessionClosure.exactExceptionVersion,
                                        closure_valid: supersessionClosure.closureValid,
                                        terminal_archive_supersession_id: supersessionClosure.supersessionId,
                                        superseded_final_archive_batch_id:
                                            supersessionClosure.supersededFinalArchiveBatchId,
                                        replacement_final_archive_batch_id:
                                            supersessionClosure.replacementFinalArchiveBatchId,
                                        superseded_artifact_id: supersessionClosure.supersededArtifactId,
                                        replacement_artifact_id: supersessionClosure.replacementArtifactId,
                                        superseded_payload_sha256: supersessionClosure.supersededPayloadSha256,
                                        replacement_payload_sha256: supersessionClosure.replacementPayloadSha256,
                                        superseded_canonical_snapshot_sha256:
                                            supersessionClosure.supersededCanonicalSnapshotSha256,
                                        replacement_canonical_snapshot_sha256:
                                            supersessionClosure.replacementCanonicalSnapshotSha256,
                                        failure_verification_report_id: supersessionClosure.failureVerificationReportId,
                                        failure_verification_report_sha256:
                                            supersessionClosure.failureVerificationReportSha256,
                                        workspace_state_event_id: supersessionClosure.workspaceStateEventId,
                                        actor_type: supersessionClosure.actorType,
                                        actor_user_id: supersessionClosure.actorUserId,
                                        actor_capability: supersessionClosure.actorCapability,
                                        correlation_id: supersessionClosure.correlationId,
                                    }}
                                    caption="Exact terminal archive supersession closure evidence"
                                />
                            </div>
                        </div>
                    ) : (
                        exception.resolution_evidence && (
                            <div className="mt-2 rounded border border-emerald-200 bg-emerald-50 p-2 text-[11px] text-emerald-950 dark:border-emerald-900 dark:bg-emerald-950/30 dark:text-emerald-100">
                                <div className="font-semibold">Immutable exception recovery evidence</div>
                                <div className="mt-1">
                                    Exact submitted version:{' '}
                                    {typeof exception.resolution_evidence.exact_exception_version === 'number'
                                        ? exception.resolution_evidence.exact_exception_version
                                        : 'Unavailable'}
                                </div>
                                <div className="mt-1 break-words">
                                    Signed reason:{' '}
                                    {typeof exception.resolution_evidence.reason === 'string'
                                        ? exception.resolution_evidence.reason
                                        : 'Unavailable'}
                                </div>
                                {typeof exception.resolution_evidence.validated_resolution_evidence === 'object' &&
                                    exception.resolution_evidence.validated_resolution_evidence !== null && (
                                        <div className="mt-1 break-all font-mono">
                                            Validated resolution evidence:{' '}
                                            {JSON.stringify(
                                                exception.resolution_evidence.validated_resolution_evidence,
                                            )}
                                        </div>
                                    )}
                            </div>
                        )
                    )}
                </div>
                {!supersessionClosure && (
                    <div className="grid gap-2 @sm:grid-cols-3 @2xl:w-64 @2xl:grid-cols-1">
                        {actions.map(({ action, label }) => {
                            const eligibility = exceptionResolutionEligibility(
                                exception,
                                action,
                                canManage,
                                ownerOrAccountant,
                            );
                            return (
                                <div key={action}>
                                    <button
                                        type="button"
                                        disabled={!eligibility.eligible}
                                        onClick={() => onResolutionAction(exception, action)}
                                        className={cx(buttonSecondary, 'min-h-9 w-full px-3 py-1.5 text-xs')}
                                    >
                                        {label}
                                    </button>
                                    {!eligibility.eligible && (
                                        <p className="mt-1 text-[10px] leading-4 text-slate-500 dark:text-slate-400">
                                            {eligibility.reason}
                                        </p>
                                    )}
                                </div>
                            );
                        })}
                    </div>
                )}
            </div>
        </div>
    );
}

export function ExceptionResolutionModal({
    slug,
    exception,
    action,
    canManage,
    ownerOrAccountant,
    onClose,
    onRefreshEvidence,
    onComplete,
}: {
    slug: string;
    exception: ExceptionRecoveryTarget;
    action: ExceptionResolutionAction;
    canManage: boolean;
    ownerOrAccountant: boolean;
    onClose: () => void;
    onRefreshEvidence: () => Promise<void>;
    onComplete: () => Promise<void>;
}) {
    const { showToast } = useToast();
    const [reason, setReason] = useState('');
    const [submitting, setSubmitting] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const [comparisonId, setComparisonId] = useState('');
    const eligibility = exceptionResolutionEligibility(exception, action, canManage, ownerOrAccountant);
    const resolutionCandidates = useMemo(() => correctiveComparisonCandidates(exception), [exception]);
    const selectedComparison =
        resolutionCandidates.find((comparison) => comparison.comparison_id === comparisonId) ?? null;
    const blockedResolutionCandidates = resolutionCandidates.filter(
        (comparison) => !resolutionCandidateIsSelectable(comparison),
    );

    useEffect(() => {
        setReason('');
        setError(null);
        setComparisonId('');
    }, [action, exception.id]);

    const actionTitle =
        action === 'acknowledged'
            ? 'Acknowledge exception'
            : action === 'resolved'
              ? 'Resolve exception'
              : 'Accept exact difference';
    const reasonByteLength = utf8ByteLength(reason.trim());
    const reasonTooLong = reasonByteLength > 4096;
    const submitDisabled =
        submitting ||
        !eligibility.eligible ||
        reasonByteLength === 0 ||
        reasonTooLong ||
        (action === 'resolved' && (!selectedComparison || !resolutionCandidateIsSelectable(selectedComparison)));

    const submit = async () => {
        if (submitDisabled) return;
        setSubmitting(true);
        setError(null);
        const evidenceJson =
            action === 'resolved' && selectedComparison
                ? {
                      resolution_evidence: {
                          parallel_comparison_id: selectedComparison.comparison_id,
                          canonical_comparison_sha256: selectedComparison.canonical_comparison_sha256,
                      },
                  }
                : {};
        const idempotencyKey = await exceptionResolutionIdempotencyKey({
            exceptionId: exception.id,
            action,
            exactExceptionVersion: exception.version,
            reason: reason.trim(),
            evidenceJson,
        });
        try {
            const response = await fetch(workspacePath(slug, `/migration/exceptions/${exception.id}/resolutions`), {
                method: 'POST',
                credentials: 'same-origin',
                headers: getJsonHeaders(),
                body: JSON.stringify({
                    action,
                    exact_exception_version: exception.version,
                    reason: reason.trim(),
                    evidence_json: evidenceJson,
                    idempotency_key: idempotencyKey,
                }),
            });
            if (!response.ok) {
                const message = await parseError(response, 'Exception recovery failed');
                if (response.status === 409) {
                    setError(`${message} Exact evidence was refreshed; review the current version before retrying.`);
                    await onRefreshEvidence();
                } else {
                    setError(message);
                }
                return;
            }
            const payload = await response.json();
            const result = payload?.exception_resolution;
            if (
                result?.migration_exception_id !== exception.id ||
                result?.next_status !== action ||
                result?.exact_exception_version !== exception.version
            ) {
                setError('Backend response did not match the exact exception recovery request; no success is claimed.');
                await onRefreshEvidence();
                return;
            }
            showToast(
                result.idempotent_replay
                    ? 'Exact exception recovery replay loaded; no duplicate evidence was created.'
                    : `Exception ${action} with backend-validated exact evidence.`,
                { icon: 'success' },
            );
            await onComplete();
        } catch (submitError) {
            setError(submitError instanceof Error ? submitError.message : 'Exception recovery failed');
        } finally {
            setSubmitting(false);
        }
    };

    return (
        <Modal
            open
            onClose={onClose}
            title={actionTitle}
            size="xl"
            mobile="fullscreen"
            footer={
                <>
                    <button type="button" className={buttonSecondary} onClick={onClose} disabled={submitting}>
                        Cancel
                    </button>
                    <button type="button" className={buttonPrimary} onClick={submit} disabled={submitDisabled}>
                        {submitting && <Loader2 className="h-4 w-4 animate-spin" />}
                        Record {action}
                    </button>
                </>
            }
        >
            <div className="space-y-4">
                <div className="rounded-xl border border-amber-200 bg-amber-50 p-3 text-sm text-amber-950 dark:border-amber-900 dark:bg-amber-950/30 dark:text-amber-100">
                    {action === 'acknowledged'
                        ? 'Acknowledgment only marks the exception as visibly reviewed. It is not closure and does not satisfy cutover by itself.'
                        : action === 'resolved'
                          ? 'Resolution must bind a later exact parallel comparison covering the original drift window. The backend revalidates exact scope, hash, completeness, and deterministic ordering.'
                          : 'Acceptance is a signed exact-difference decision limited by the backend to genuine drift evidence. It is immutable once recorded.'}
                </div>
                {!eligibility.eligible && (
                    <div className="rounded-xl border border-red-200 bg-red-50 p-3 text-sm text-red-900 dark:border-red-900 dark:bg-red-950/30 dark:text-red-100">
                        {eligibility.reason}
                    </div>
                )}
                {error && (
                    <div className="rounded-xl border border-red-200 bg-red-50 p-3 text-sm text-red-900 dark:border-red-900 dark:bg-red-950/30 dark:text-red-100">
                        {error}
                    </div>
                )}
                <dl className="grid gap-3 text-xs md:grid-cols-2">
                    <div className="rounded-lg bg-slate-50 p-3 dark:bg-slate-950/40">
                        <dt className="font-semibold text-slate-500">Exception / exact version</dt>
                        <dd className="mt-1 break-all font-mono text-slate-900 dark:text-slate-100">
                            {exception.id} · v{exception.version}
                        </dd>
                    </div>
                    <div className="rounded-lg bg-slate-50 p-3 dark:bg-slate-950/40">
                        <dt className="font-semibold text-slate-500">Verification report / hash</dt>
                        <dd className="mt-1 break-all font-mono text-slate-900 dark:text-slate-100">
                            {exception.verification_report_id ?? 'No verification report — original parallel evidence'}
                            <br />
                            SHA-256 {exception.verification_report_sha256 ?? 'unavailable'}
                        </dd>
                    </div>
                </dl>
                <div>
                    <h4 className="text-sm font-semibold text-slate-950 dark:text-slate-50">
                        Linked exact immutable evidence
                    </h4>
                    {exception.linked_exact_evidence.parallel_comparisons.length === 0 ? (
                        <p className="mt-2 text-sm text-slate-500 dark:text-slate-400">
                            No parallel-comparison evidence is linked. Exact verification-report evidence is used when
                            projected above; otherwise recovery remains limited by backend validation.
                        </p>
                    ) : (
                        <ul className="mt-2 space-y-2">
                            {exception.linked_exact_evidence.parallel_comparisons.map((comparison) => (
                                <li
                                    key={comparison.comparison_id}
                                    className="rounded-lg border border-slate-200 p-3 text-xs dark:border-slate-800"
                                >
                                    <div className="break-all font-mono font-semibold">{comparison.comparison_id}</div>
                                    <div className="mt-1 break-all font-mono text-slate-500">
                                        SHA-256 {comparison.canonical_comparison_sha256}
                                    </div>
                                    <div className="mt-1 text-slate-600 dark:text-slate-300">
                                        Root-chain {comparison.root_chain_sequence} ·{' '}
                                        {comparison.comparison_period_start} to {comparison.comparison_period_end} ·{' '}
                                        {comparison.currency_code} · {titleize(comparison.drift_classification)}
                                    </div>
                                </li>
                            ))}
                        </ul>
                    )}
                </div>
                {action === 'resolved' && (
                    <div className="rounded-xl border border-slate-200 p-3 dark:border-slate-800">
                        <label htmlFor="resolution-comparison" className={labelClass}>
                            Later exact comparison evidence
                        </label>
                        <select
                            id="resolution-comparison"
                            className={inputClass}
                            value={comparisonId}
                            onChange={(event) => setComparisonId(event.target.value)}
                            aria-describedby={
                                blockedResolutionCandidates.length > 0
                                    ? 'resolution-comparison-help resolution-comparison-blocked'
                                    : 'resolution-comparison-help'
                            }
                        >
                            <option value="">Select a later comparison</option>
                            {resolutionCandidates.map((comparison) => {
                                const selectable = resolutionCandidateIsSelectable(comparison);
                                const blocking = resolutionCandidateBlockingText(comparison);
                                return (
                                    <option
                                        key={comparison.comparison_id}
                                        value={comparison.comparison_id}
                                        disabled={!selectable}
                                    >
                                        {comparison.comparison_period_start} to {comparison.comparison_period_end} ·
                                        root-chain {comparison.root_chain_sequence} · {comparison.comparison_id}
                                        {selectable ? '' : ` · blocked${blocking ? `: ${blocking}` : ''}`}
                                    </option>
                                );
                            })}
                        </select>
                        <p
                            id="resolution-comparison-help"
                            className="mt-2 text-xs leading-5 text-slate-500 dark:text-slate-400"
                        >
                            Backend-projected root-chain candidates are already later, non-original, exact-scope, and
                            coverage-evaluated. Ineligible rows stay visible but cannot be selected; the backend still
                            revalidates the exact comparison ID and hash on submit.
                        </p>
                        {resolutionCandidates.length === 0 && (
                            <p className="mt-2 rounded-lg border border-amber-200 bg-amber-50 p-2 text-xs text-amber-900 dark:border-amber-900 dark:bg-amber-950/30 dark:text-amber-100">
                                No backend-projected later root-chain comparison evidence is available. Manual
                                resolution stays disabled rather than inventing evidence.
                            </p>
                        )}
                        {blockedResolutionCandidates.length > 0 && (
                            <ul
                                id="resolution-comparison-blocked"
                                className="mt-2 space-y-1 rounded-lg bg-slate-50 p-2 text-xs text-slate-600 dark:bg-slate-950/40 dark:text-slate-300"
                            >
                                {blockedResolutionCandidates.map((comparison) => (
                                    <li key={`blocked-${comparison.comparison_id}`}>
                                        Root-chain {comparison.root_chain_sequence} blocked:{' '}
                                        {resolutionCandidateBlockingText(comparison) || 'backend eligibility rejected'}
                                        {comparison.non_acceptance_eligible_exception_reasons.length > 0
                                            ? ` · exception classes ${comparison.non_acceptance_eligible_exception_reasons
                                                  .map((reason) => titleize(reason))
                                                  .join(', ')}`
                                            : ''}
                                    </li>
                                ))}
                            </ul>
                        )}
                        {selectedComparison && (
                            <div className="mt-2 rounded-lg bg-slate-50 p-2 font-mono text-[11px] break-all dark:bg-slate-950/40">
                                {selectedComparison.comparison_id}
                                <br />
                                SHA-256 {selectedComparison.canonical_comparison_sha256}
                                <br />
                                Coverage object families{' '}
                                {selectedComparison.coverage_object_families_complete ? 'complete' : 'incomplete'} ·
                                watermark {selectedComparison.coverage_watermark_complete ? 'complete' : 'incomplete'}
                            </div>
                        )}
                    </div>
                )}
                <p className="rounded-lg bg-slate-50 p-2 text-xs leading-5 text-slate-500 dark:bg-slate-950/40 dark:text-slate-400">
                    Retrying unchanged input after an uncertain network result reuses the same deterministic idempotency
                    intent. Editing the reason, exact evidence, action, or exception version creates a new intent.
                </p>
                <div>
                    <label htmlFor="exception-resolution-reason" className={labelClass}>
                        Exact signed reason
                    </label>
                    <textarea
                        id="exception-resolution-reason"
                        className={cx(inputClass, 'min-h-28')}
                        value={reason}
                        onChange={(event) => setReason(event.target.value)}
                        maxLength={4096}
                        placeholder="State the exact operational/accounting reason for this recovery decision."
                    />
                    <p
                        className={cx(
                            'mt-1 text-xs',
                            reasonTooLong ? 'text-red-700 dark:text-red-300' : 'text-slate-500 dark:text-slate-400',
                        )}
                    >
                        {reasonByteLength}/4096 UTF-8 bytes
                        {reasonTooLong ? ' — reduce the reason before submitting.' : ''}
                    </p>
                </div>
            </div>
        </Modal>
    );
}

function AcceptanceHistory({ detail }: { detail: VerificationReportDetail }) {
    return (
        <div className="rounded-xl border border-slate-200 p-4 dark:border-slate-800">
            <h3 className="text-sm font-semibold text-slate-950 dark:text-slate-50">
                Immutable report-level acceptance evidence
            </h3>
            {detail.acceptances.length === 0 ? (
                <p className="mt-2 text-sm text-slate-500 dark:text-slate-400">
                    No report-level documented-difference acceptance has been recorded for this exact report.
                    Exception-level accepted/resolved recovery evidence remains visible in each exception drill-down and
                    does not create a report-level acceptance row.
                </p>
            ) : (
                <div className="mt-3 space-y-3">
                    {detail.acceptances.map((acceptance) => (
                        <div key={acceptance.id} className="rounded-lg bg-slate-50 p-3 dark:bg-slate-950/50">
                            <div className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                                Accepted by {acceptance.signer_capability} · user {acceptance.signer_user_id}
                            </div>
                            <div className="mt-1 text-sm text-slate-700 dark:text-slate-300">{acceptance.reason}</div>
                            {acceptance.corrective_fallback_expectation && (
                                <div className="mt-1 text-xs text-slate-500">
                                    Corrective/fallback expectation: {acceptance.corrective_fallback_expectation}
                                </div>
                            )}
                            <div className="mt-2">
                                <EvidenceTable value={acceptance.acceptance_scope} caption="Accepted exact scope" />
                            </div>
                        </div>
                    ))}
                </div>
            )}
        </div>
    );
}

function RemediationChecklist({
    title,
    empty,
    values,
    selected,
    toggle,
}: {
    title: string;
    empty: string;
    values: string[];
    selected: Set<string>;
    toggle: (value: string) => void;
}) {
    return (
        <div className="rounded-lg border border-red-200 bg-white p-3 dark:border-red-900 dark:bg-slate-900">
            <h4 className="text-sm font-semibold text-slate-950 dark:text-slate-50">{title}</h4>
            {values.length === 0 ? (
                <p className="mt-2 text-xs leading-5 text-slate-600 dark:text-slate-300">{empty}</p>
            ) : (
                <div className="mt-2 max-h-44 space-y-2 overflow-auto">
                    {values.map((value) => (
                        <label
                            key={value}
                            className="flex items-start gap-2 text-xs text-slate-700 dark:text-slate-300"
                        >
                            <input
                                type="checkbox"
                                className="mt-0.5"
                                checked={selected.has(value)}
                                onChange={() => toggle(value)}
                            />
                            <span className="break-all font-mono">{value}</span>
                        </label>
                    ))}
                </div>
            )}
        </div>
    );
}

function RemediationStatus({
    batchKind,
    batchStatus,
    batchConfig,
    parentBatchId,
    remediatesReportId,
    operations,
    links,
    targetLinkCount,
    targetLinkPreviewLimit,
    batchEvents,
    batchEventCount,
    batchEventPreviewLimit,
    running,
    canManage,
    onCommit,
    onRunRemediated,
}: {
    batchKind: string;
    batchStatus: string;
    batchConfig: Record<string, unknown> | null;
    parentBatchId: string | null;
    remediatesReportId: string | null;
    operations: MigrationOperationEvidence[];
    links: MigrationTargetLinkEvidence[];
    targetLinkCount: number;
    targetLinkPreviewLimit: number;
    batchEvents: MigrationBatchEvent[];
    batchEventCount: number;
    batchEventPreviewLimit: number;
    running: string | null;
    canManage: boolean;
    onCommit: () => void;
    onRunRemediated: () => Promise<unknown> | undefined;
}) {
    const remediation = batchConfig?.corrective_remediation === true;
    return (
        <div className="rounded-xl border border-slate-200 p-4 dark:border-slate-800">
            <h3 className="text-sm font-semibold text-slate-950 dark:text-slate-50">
                Remediation status and operation evidence
            </h3>
            <div className="mt-3 flex flex-wrap gap-2">
                {batchKind === 'corrective_remediation' && batchStatus === 'ready_for_commit' && (
                    <button
                        type="button"
                        className={buttonPrimary}
                        disabled={!canManage || running !== null}
                        onClick={onCommit}
                    >
                        {running === 'commit-remediation' && <Loader2 className="h-4 w-4 animate-spin" />}Commit
                        corrective remediation
                    </button>
                )}
                {batchKind === 'corrective_remediation' &&
                    batchStatus === 'verified' &&
                    parentBatchId &&
                    remediatesReportId && (
                        <button
                            type="button"
                            className={buttonPrimary}
                            disabled={!canManage || running !== null}
                            onClick={() => void onRunRemediated()}
                        >
                            {running === 'remediated-verification' && <Loader2 className="h-4 w-4 animate-spin" />}Run
                            root-chain remediated verification
                        </button>
                    )}
            </div>
            {remediation && (
                <div className="mt-3 rounded-lg bg-violet-50 p-3 dark:bg-violet-950/30">
                    <EvidenceTable
                        value={{
                            remediates_verification_report_id: remediatesReportId,
                            remediation_spec: batchConfig?.remediation_spec,
                        }}
                        caption="Corrective batch immutable specification"
                    />
                </div>
            )}
            {operations.length === 0 ? (
                <p className="mt-3 text-sm text-slate-500 dark:text-slate-400">
                    No verification or remediation operations are recorded for this batch yet.
                </p>
            ) : (
                <div className="mt-3 overflow-x-auto">
                    <table className="min-w-full text-left text-xs">
                        <thead>
                            <tr className="border-b border-slate-200 dark:border-slate-800">
                                {['Operation', 'Status', 'Attempts', 'Request hash', 'Result hash', 'Failure'].map(
                                    (h) => (
                                        <th key={h} className="px-2 py-2">
                                            {h}
                                        </th>
                                    ),
                                )}
                            </tr>
                        </thead>
                        <tbody>
                            {operations.map((operation) => (
                                <tr
                                    key={operation.id}
                                    className="border-b border-slate-100 last:border-0 dark:border-slate-800"
                                >
                                    <td className="px-2 py-2 font-semibold">{titleize(operation.operation_type)}</td>
                                    <td className="px-2 py-2">{titleize(operation.status)}</td>
                                    <td className="px-2 py-2">{operation.attempt_count}</td>
                                    <td className="max-w-52 break-all px-2 py-2 font-mono text-[10px]">
                                        {operation.request_sha256}
                                    </td>
                                    <td className="max-w-52 break-all px-2 py-2 font-mono text-[10px]">
                                        {operation.result_sha256 ?? '—'}
                                    </td>
                                    <td className="max-w-56 px-2 py-2">{operation.failure_reason ?? '—'}</td>
                                </tr>
                            ))}
                        </tbody>
                    </table>
                </div>
            )}
            <TerminalRemediationEvidence events={batchEvents} />
            {batchEventCount > batchEvents.length && (
                <p className="mt-3 text-xs text-amber-700 dark:text-amber-300">
                    Batch lifecycle event evidence is bounded to the most recent {batchEventPreviewLimit} rows;{' '}
                    {batchEvents.length} of {batchEventCount} rows are loaded. Terminal evidence is filtered only after
                    loading and never altered.
                </p>
            )}
            {targetLinkCount > links.length && (
                <p className="mt-3 rounded-lg border border-amber-200 bg-amber-50 p-3 text-xs text-amber-900 dark:border-amber-900 dark:bg-amber-950/30 dark:text-amber-100">
                    Target-link evidence is bounded to the most recent {targetLinkPreviewLimit} immutable rows;{' '}
                    {links.length} of {targetLinkCount} rows are shown. Aggregate operation evidence above is not
                    truncated by this preview.
                </p>
            )}
            {links.length > 0 && (
                <details className="mt-3 rounded-lg bg-slate-50 p-3 dark:bg-slate-950/50" open>
                    <summary className="cursor-pointer text-sm font-semibold">
                        Reversal/remediation/corrective-mapping target-link evidence ({links.length})
                    </summary>
                    <div className="mt-3 grid gap-3 lg:grid-cols-2">
                        {links.map((link) => (
                            <div
                                key={link.id}
                                className="rounded-lg border border-slate-200 bg-white p-3 dark:border-slate-800 dark:bg-slate-900"
                            >
                                <EvidenceTable
                                    value={{
                                        id: link.id,
                                        object_identity_id: link.object_identity_id,
                                        migration_object_id: link.migration_object_id,
                                        link_kind: link.link_kind,
                                        target_type: link.target_type,
                                        link_role: link.link_role,
                                        link_version: link.link_version,
                                        assertion_state: link.assertion_state,
                                        journal_header_id: link.journal_header_id,
                                        ingestion_item_id: link.ingestion_item_id,
                                        migration_exception_id: link.migration_exception_id,
                                        supersedes_link_id: link.supersedes_link_id,
                                        operation_id: link.operation_id,
                                        target_hash_sha256: link.target_hash_sha256,
                                        approved_mapping_decision_id: link.approved_mapping_decision_id,
                                        approved_mapping_version: link.approved_mapping_version,
                                        approved_mapping_sha256: link.approved_mapping_sha256,
                                        approved_mapping_dependency_sha256: link.approved_mapping_dependency_sha256,
                                    }}
                                    caption="Immutable remediation target link"
                                />
                            </div>
                        ))}
                    </div>
                </details>
            )}
        </div>
    );
}

function TerminalRemediationEvidence({ events }: { events: MigrationBatchEvent[] }) {
    const classifiedEvents = events.filter((event) => event.event_type === 'terminal_chain_effect_classified');
    const terminalEvents =
        classifiedEvents.length > 0
            ? classifiedEvents
            : events.filter((event) => event.metadata?.terminal_remediation_rejection !== undefined);
    if (terminalEvents.length === 0) return null;
    return (
        <div className="mt-3 rounded-lg border border-red-200 bg-red-50 p-3 dark:border-red-900 dark:bg-red-950/25">
            <h4 className="text-sm font-semibold text-red-950 dark:text-red-100">
                Terminal remediation rejection evidence ({terminalEvents.length})
            </h4>
            <p className="mt-1 text-xs leading-5 text-red-900 dark:text-red-100">
                Exact lifecycle events recorded by the backend. The failed/unresolved verification report remains
                immutable and readable; rejection evidence does not hide or rewrite it.
            </p>
            <div className="mt-3 grid gap-3 lg:grid-cols-2">
                {terminalEvents.map((event) => (
                    <div
                        key={event.id}
                        className="rounded-lg border border-red-200 bg-white p-3 dark:border-red-900 dark:bg-slate-900"
                    >
                        <EvidenceTable value={event} caption="Terminal remediation lifecycle event evidence" />
                    </div>
                ))}
            </div>
        </div>
    );
}

function AcceptanceModal({
    slug,
    detail,
    openRows,
    canSubmit,
    onClose,
    onComplete,
}: {
    slug: string;
    detail: VerificationReportDetail;
    openRows: VerificationException[];
    canSubmit: boolean;
    onClose: () => void;
    onComplete: () => Promise<void>;
}) {
    const { showToast } = useToast();
    const [mode, setMode] = useState<'entire' | 'exceptions' | 'controls'>('entire');
    const [exceptionIds, setExceptionIds] = useState<Set<string>>(new Set(openRows.map((row) => row.id)));
    const [controlIds, setControlIds] = useState<Set<string>>(
        new Set(openRows.map((row) => row.control_total_id).filter((id): id is string => Boolean(id))),
    );
    const [reason, setReason] = useState('');
    const [fallback, setFallback] = useState('');
    const [submitting, setSubmitting] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const scope = acceptanceScopePayload(mode, [...exceptionIds], [...controlIds]);
    const cannotSubmit = submitting || !canSubmit || !scope || reason.trim().length === 0;
    const toggle = (setter: React.Dispatch<React.SetStateAction<Set<string>>>, id: string) =>
        setter((current) => {
            const next = new Set(current);
            if (next.has(id)) next.delete(id);
            else next.add(id);
            return next;
        });
    const submit = async () => {
        if (cannotSubmit || !scope) return;
        setSubmitting(true);
        setError(null);
        try {
            const response = await fetch(
                workspacePath(slug, `/migration/verification-reports/${detail.report.id}/acceptances`),
                {
                    method: 'POST',
                    credentials: 'same-origin',
                    headers: getJsonHeaders(),
                    body: JSON.stringify({
                        reason: reason.trim(),
                        corrective_fallback_expectation: fallback.trim() || null,
                        acceptance_scope: scope,
                    }),
                },
            );
            if (!response.ok) throw new Error(await parseError(response, 'Documented-difference acceptance failed'));
            const body = await response.json();
            showToast(
                body?.acceptance?.idempotent_replay
                    ? 'Exact acceptance replay loaded; no duplicate evidence was recorded'
                    : 'Immutable documented-difference acceptance recorded',
                { icon: 'success' },
            );
            await onComplete();
        } catch (submitError) {
            setError(submitError instanceof Error ? submitError.message : 'Documented-difference acceptance failed');
        } finally {
            setSubmitting(false);
        }
    };
    return (
        <Modal
            open
            onClose={onClose}
            title="Accept documented differences"
            description="Record immutable acceptance evidence bound to the exact report hash and explicit scope. This never rewrites the report as passed."
            size="xl"
            mobile="fullscreen"
            footer={
                <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
                    <button type="button" className={buttonSecondary} onClick={onClose} disabled={submitting}>
                        Cancel
                    </button>
                    <button
                        type="button"
                        className={buttonPrimary}
                        onClick={() => void submit()}
                        disabled={cannotSubmit}
                    >
                        {submitting && <Loader2 className="h-4 w-4 animate-spin" />}Record immutable acceptance
                    </button>
                </div>
            }
        >
            <div className="space-y-5 p-4">
                <div className="rounded-xl border border-amber-200 bg-amber-50 p-3 text-sm text-amber-950 dark:border-amber-900 dark:bg-amber-950/30 dark:text-amber-100">
                    Exact binding: report <code className="break-all font-mono text-xs">{detail.report.id}</code>, hash{' '}
                    <code className="break-all font-mono text-xs">{detail.report.report_sha256}</code>, input snapshot{' '}
                    <code className="break-all font-mono text-xs">
                        {detail.report.input_snapshot_id ?? 'unavailable'}
                    </code>
                    .
                </div>
                <fieldset>
                    <legend className="text-sm font-semibold">Acceptance scope</legend>
                    <div className="mt-2 grid gap-2 md:grid-cols-3">
                        {(['entire', 'exceptions', 'controls'] as const).map((value) => (
                            <label
                                key={value}
                                className="flex items-center gap-2 rounded-lg border border-slate-200 p-3 text-sm dark:border-slate-800"
                            >
                                <input type="radio" checked={mode === value} onChange={() => setMode(value)} />
                                {value === 'entire'
                                    ? 'Entire exact report'
                                    : value === 'exceptions'
                                      ? 'Selected exceptions'
                                      : 'Selected control totals'}
                            </label>
                        ))}
                    </div>
                </fieldset>
                {mode === 'exceptions' && (
                    <div className="max-h-56 space-y-2 overflow-auto rounded-lg border border-slate-200 p-3 dark:border-slate-800">
                        {openRows.map((row) => (
                            <label key={row.id} className="flex items-start gap-2 text-xs">
                                <input
                                    type="checkbox"
                                    checked={exceptionIds.has(row.id)}
                                    onChange={() => toggle(setExceptionIds, row.id)}
                                />
                                <span>
                                    <span className="font-mono font-semibold">{row.reason_code}</span>
                                    <span className="block">{row.owner_explanation}</span>
                                </span>
                            </label>
                        ))}
                    </div>
                )}
                {mode === 'controls' && (
                    <div className="max-h-56 space-y-2 overflow-auto rounded-lg border border-slate-200 p-3 dark:border-slate-800">
                        {detail.control_totals
                            .filter((row) => row.result === 'documented_difference')
                            .map((row) => (
                                <label key={row.id} className="flex items-start gap-2 text-xs">
                                    <input
                                        type="checkbox"
                                        checked={controlIds.has(row.id)}
                                        onChange={() => toggle(setControlIds, row.id)}
                                    />
                                    <span>
                                        <span className="font-semibold">
                                            {row.report_kind} · {row.subject_key} · {row.measure}
                                        </span>
                                        <span className="block font-mono text-[11px]">{row.id}</span>
                                    </span>
                                </label>
                            ))}
                    </div>
                )}
                <div>
                    <label htmlFor="acceptance-reason" className={labelClass}>
                        Reason <span className="text-red-500">required</span>
                    </label>
                    <textarea
                        id="acceptance-reason"
                        rows={3}
                        maxLength={1800}
                        className={inputClass}
                        value={reason}
                        onChange={(e) => setReason(e.target.value)}
                        placeholder="Explain the documented difference and why it is acceptable"
                    />
                </div>
                <div>
                    <label htmlFor="acceptance-fallback" className={labelClass}>
                        Corrective/fallback expectation <span className="font-normal text-slate-400">optional</span>
                    </label>
                    <textarea
                        id="acceptance-fallback"
                        rows={2}
                        maxLength={1800}
                        className={inputClass}
                        value={fallback}
                        onChange={(e) => setFallback(e.target.value)}
                    />
                </div>
                <div className="rounded-xl border border-slate-200 p-3 dark:border-slate-800">
                    <h3 className="text-sm font-semibold">Exact acceptance_scope payload</h3>
                    <pre className="mt-2 overflow-auto rounded bg-slate-950 p-3 text-xs text-slate-100">
                        {JSON.stringify(scope, null, 2)}
                    </pre>
                </div>
                {error && (
                    <p role="alert" className="text-sm text-red-700 dark:text-red-300">
                        {error}
                    </p>
                )}
            </div>
        </Modal>
    );
}

function TerminalRejectionModal({
    report,
    running,
    onClose,
    onSubmit,
}: {
    report: VerificationReportDetail['report'];
    running: boolean;
    onClose: () => void;
    onSubmit: (status: string, reason: string) => Promise<void>;
}) {
    const [status, setStatus] = useState('failed');
    const [reason, setReason] = useState('');
    return (
        <Modal
            open
            onClose={onClose}
            title="Reject remediation terminally"
            description="Use only when remediation is impossible or rejected. This records terminal blocking chain evidence; it does not hide the failed verification report."
            size="lg"
            mobile="fullscreen"
            footer={
                <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
                    <button type="button" className={buttonSecondary} onClick={onClose}>
                        Cancel
                    </button>
                    <button
                        type="button"
                        className={dangerButton}
                        disabled={running || reason.trim().length === 0}
                        onClick={() => void onSubmit(status, reason.trim())}
                    >
                        {running && <Loader2 className="h-4 w-4 animate-spin" />}Record terminal rejection
                    </button>
                </div>
            }
        >
            <div className="space-y-4 p-4">
                <p className="rounded-lg border border-red-200 bg-red-50 p-3 text-sm text-red-900 dark:border-red-900 dark:bg-red-950/30 dark:text-red-100">
                    Binding to failed/unresolved report <code className="break-all font-mono text-xs">{report.id}</code>{' '}
                    with hash <code className="break-all font-mono text-xs">{report.report_sha256}</code>.
                </p>
                <div>
                    <label htmlFor="terminal-status" className={labelClass}>
                        Terminal status
                    </label>
                    <select
                        id="terminal-status"
                        className={inputClass}
                        value={status}
                        onChange={(e) => setStatus(e.target.value)}
                    >
                        <option value="failed">Failed</option>
                        <option value="quarantined">Quarantined</option>
                        <option value="cancelled">Cancelled</option>
                    </select>
                </div>
                <div>
                    <label htmlFor="terminal-reason" className={labelClass}>
                        Reason <span className="text-red-500">required</span>
                    </label>
                    <textarea
                        id="terminal-reason"
                        rows={4}
                        maxLength={1800}
                        className={inputClass}
                        value={reason}
                        onChange={(e) => setReason(e.target.value)}
                        placeholder="Explain why corrective remediation cannot proceed"
                    />
                </div>
            </div>
        </Modal>
    );
}
