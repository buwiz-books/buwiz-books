import { AlertTriangle, CheckCircle2, Loader2, LockKeyhole, RefreshCw, ShieldCheck } from 'lucide-react';
import { useCallback, useEffect, useRef, useState } from 'react';
import {
    buildInitialCommitApprovalPayload,
    canSubmitInitialCommit,
    INITIAL_COMMIT_OPERATION_ORDER,
    initialCommitActionLabel,
    initialCommitTone,
    isInitialCommitCompleted,
    operationLabel,
    type InitialCommitPreview,
    type InitialCommitResult,
} from '@/components/migration/initialCommit';
import { inputClass, labelClass } from '@/components/transactions/constants';
import { useToast } from '@/components/ui/Toast';
import { getJsonHeaders } from '@/lib/csrf';
import { workspacePath } from '@/types/books';

interface InitialCommitPanelProps {
    slug: string;
    batchId: string;
    batchKind: string;
    batchStatus: string;
    canManage: boolean;
    role: string | null;
    onBatchChanged: () => Promise<void>;
}

const buttonPrimary =
    'inline-flex min-h-11 items-center justify-center gap-2 rounded-lg bg-teal-700 px-4 py-2 text-sm font-semibold text-white shadow-sm transition hover:bg-teal-800 focus:outline-none focus:ring-2 focus:ring-teal-500 focus:ring-offset-2 disabled:cursor-not-allowed disabled:opacity-50 dark:focus:ring-offset-slate-950';
const buttonSecondary =
    'inline-flex min-h-11 items-center justify-center gap-2 rounded-lg border border-slate-300 bg-white px-4 py-2 text-sm font-semibold text-slate-700 transition hover:bg-slate-50 focus:outline-none focus:ring-2 focus:ring-teal-500 focus:ring-offset-2 disabled:cursor-not-allowed disabled:opacity-50 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-200 dark:hover:bg-slate-800 dark:focus:ring-offset-slate-950';

const toneBadgeClasses = {
    completed:
        'border-emerald-200 bg-emerald-50 text-emerald-800 dark:border-emerald-900 dark:bg-emerald-950/40 dark:text-emerald-200',
    ready: 'border-teal-200 bg-teal-50 text-teal-800 dark:border-teal-900 dark:bg-teal-950/40 dark:text-teal-200',
    resumable:
        'border-indigo-200 bg-indigo-50 text-indigo-800 dark:border-indigo-900 dark:bg-indigo-950/40 dark:text-indigo-200',
    blocked:
        'border-amber-200 bg-amber-50 text-amber-900 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-200',
};

const toneLabels = {
    completed: 'Committed',
    ready: 'Ready for approval',
    resumable: 'Resume available',
    blocked: 'Not ready',
};

function plural(count: number, singular: string, pluralWord = `${singular}s`): string {
    return `${count} ${count === 1 ? singular : pluralWord}`;
}

async function parseError(response: Response, fallback: string): Promise<string> {
    try {
        const body = await response.json();
        if (typeof body?.message === 'string') return body.message;
    } catch {
        // Fall through to HTTP status fallback.
    }
    return `${fallback} (HTTP ${response.status})`;
}

export function InitialCommitPanel({
    slug,
    batchId,
    batchKind,
    batchStatus,
    canManage,
    role,
    onBatchChanged,
}: InitialCommitPanelProps) {
    const { showToast } = useToast();
    const [preview, setPreview] = useState<InitialCommitPreview | null>(null);
    const [loading, setLoading] = useState(false);
    const [previewError, setPreviewError] = useState<string | null>(null);
    const [explicitApproval, setExplicitApproval] = useState(false);
    const [approvalNote, setApprovalNote] = useState('');
    const [submitting, setSubmitting] = useState(false);
    const [commitError, setCommitError] = useState<string | null>(null);
    const [commitResult, setCommitResult] = useState<InitialCommitResult | null>(null);
    const requestCounter = useRef(0);
    const lastApprovalHash = useRef<string | null>(null);

    const loadPreview = useCallback(async () => {
        if (batchKind !== 'initial_migration') return;
        const requestId = ++requestCounter.current;
        setLoading(true);
        setPreviewError(null);
        try {
            const response = await fetch(workspacePath(slug, `/migration/batches/${batchId}/initial-commit-preview`), {
                headers: { Accept: 'application/json' },
            });
            if (!response.ok) {
                throw new Error(await parseError(response, 'Unable to load initial commit preview'));
            }
            const body = (await response.json()) as { preview?: InitialCommitPreview };
            if (requestId !== requestCounter.current) return;
            const nextPreview = body.preview ?? null;
            setPreview(nextPreview);
            if (nextPreview?.approval_hash !== lastApprovalHash.current) {
                lastApprovalHash.current = nextPreview?.approval_hash ?? null;
                setExplicitApproval(false);
            }
        } catch (error) {
            if (requestId !== requestCounter.current) return;
            setPreview(null);
            setPreviewError(error instanceof Error ? error.message : 'Unable to load initial commit preview.');
        } finally {
            if (requestId === requestCounter.current) {
                setLoading(false);
            }
        }
    }, [batchId, batchKind, slug]);

    useEffect(() => {
        setExplicitApproval(false);
        setApprovalNote('');
        setCommitError(null);
        setCommitResult(null);
        lastApprovalHash.current = null;
    }, [batchId]);

    useEffect(() => {
        void loadPreview();
    }, [loadPreview, batchStatus]);

    if (batchKind !== 'initial_migration') {
        return null;
    }

    const tone = preview ? initialCommitTone(preview) : 'blocked';
    const completed = preview ? isInitialCommitCompleted(preview.batch_status) : false;
    const completedOps = new Set(preview?.completed_operations ?? []);
    const canSubmit = canSubmitInitialCommit({
        canManage,
        preview,
        explicitApproval,
        submitting,
        loading,
    });

    async function handleCommit() {
        if (!preview) return;
        const payload = buildInitialCommitApprovalPayload(preview, explicitApproval, approvalNote);
        if (!payload) return;

        setSubmitting(true);
        setCommitError(null);
        try {
            const response = await fetch(workspacePath(slug, `/migration/batches/${batchId}/initial-commit`), {
                method: 'POST',
                headers: getJsonHeaders(),
                body: JSON.stringify(payload),
            });
            if (!response.ok) {
                const message = await parseError(response, 'Unable to commit initial migration batch');
                setCommitError(message);
                showToast(message, { icon: 'error' });
                if (response.status === 409) {
                    await loadPreview();
                }
                return;
            }
            const body = (await response.json()) as { commit: InitialCommitResult };
            setCommitResult(body.commit);
            setExplicitApproval(false);
            showToast(
                body.commit.idempotent_replay
                    ? 'Initial migration commit receipt replayed idempotently.'
                    : body.commit.resumed
                      ? 'Initial migration commit resumed and completed.'
                      : 'Initial migration batch committed to Books.',
                { icon: 'success' },
            );
            await Promise.all([loadPreview(), onBatchChanged()]);
        } catch (error) {
            const message = error instanceof Error ? error.message : 'Unable to commit initial migration batch.';
            setCommitError(message);
            showToast(message, { icon: 'error' });
        } finally {
            setSubmitting(false);
        }
    }

    return (
        <section
            className="rounded-2xl border border-slate-200 bg-white shadow-sm dark:border-slate-800 dark:bg-slate-900"
            aria-label="Initial commit approval"
        >
            <div className="border-b border-slate-200 p-4 dark:border-slate-800">
                <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
                    <div>
                        <div className="flex flex-wrap items-center gap-2">
                            <h2 className="text-base font-semibold text-slate-950 dark:text-slate-50">
                                Initial commit approval
                            </h2>
                            {preview && (
                                <span
                                    className={`inline-flex items-center rounded-full border px-2.5 py-0.5 text-xs font-semibold ${toneBadgeClasses[tone]}`}
                                >
                                    {toneLabels[tone]}
                                </span>
                            )}
                        </div>
                        <p className="mt-1 max-w-3xl text-sm leading-6 text-slate-600 dark:text-slate-300">
                            Commits approved reference data, historical journals, and bank transactions in one atomic,
                            resumable transaction bound to the latest passing pre-commit verification report and
                            deterministic approval hash.
                        </p>
                    </div>
                    <button
                        type="button"
                        onClick={() => void loadPreview()}
                        disabled={loading || submitting}
                        className={buttonSecondary}
                    >
                        <RefreshCw className={`h-4 w-4 ${loading ? 'animate-spin' : ''}`} />
                        Refresh preview
                    </button>
                </div>
            </div>

            <div className="space-y-4 p-4">
                {previewError && (
                    <div
                        role="alert"
                        className="flex items-start gap-2.5 rounded-xl border border-red-200 bg-red-50 p-3 text-sm text-red-800 dark:border-red-900/60 dark:bg-red-950/40 dark:text-red-200"
                    >
                        <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
                        <span>{previewError}</span>
                    </div>
                )}

                {loading && !preview && (
                    <div className="flex items-center gap-2 text-sm text-slate-500 dark:text-slate-400">
                        <Loader2 className="h-4 w-4 animate-spin" />
                        Loading initial commit preview…
                    </div>
                )}

                {preview && (
                    <>
                        <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                            <div className="rounded-xl border border-slate-200 bg-slate-50/70 p-3 dark:border-slate-800 dark:bg-slate-950/50">
                                <div className="text-xs font-medium text-slate-500 dark:text-slate-400">
                                    Reference objects
                                </div>
                                <div className="mt-1 text-xl font-semibold tabular-nums text-slate-950 dark:text-slate-50">
                                    {preview.reference_object_count}
                                </div>
                            </div>
                            <div className="rounded-xl border border-slate-200 bg-slate-50/70 p-3 dark:border-slate-800 dark:bg-slate-950/50">
                                <div className="text-xs font-medium text-slate-500 dark:text-slate-400">
                                    Journal objects
                                </div>
                                <div className="mt-1 text-xl font-semibold tabular-nums text-slate-950 dark:text-slate-50">
                                    {preview.journal_object_count}
                                </div>
                            </div>
                            <div className="rounded-xl border border-slate-200 bg-slate-50/70 p-3 dark:border-slate-800 dark:bg-slate-950/50">
                                <div className="text-xs font-medium text-slate-500 dark:text-slate-400">
                                    Bank objects
                                </div>
                                <div className="mt-1 text-xl font-semibold tabular-nums text-slate-950 dark:text-slate-50">
                                    {preview.bank_object_count}
                                </div>
                            </div>
                        </div>

                        <div className="rounded-xl border border-slate-200 p-3 dark:border-slate-800">
                            <div className="text-xs font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
                                Atomic commit steps
                            </div>
                            <ol className="mt-2 grid grid-cols-1 gap-2 sm:grid-cols-3">
                                {INITIAL_COMMIT_OPERATION_ORDER.map((stepKey, index) => {
                                    const done = completed || completedOps.has(stepKey);
                                    return (
                                        <li
                                            key={stepKey}
                                            className={`flex items-center gap-2 rounded-lg border px-3 py-2 text-xs font-medium ${
                                                done
                                                    ? 'border-emerald-200 bg-emerald-50/70 text-emerald-900 dark:border-emerald-900/60 dark:bg-emerald-950/30 dark:text-emerald-200'
                                                    : 'border-slate-200 bg-slate-50/50 text-slate-700 dark:border-slate-800 dark:bg-slate-950/40 dark:text-slate-300'
                                            }`}
                                        >
                                            {done ? (
                                                <CheckCircle2 className="h-4 w-4 shrink-0 text-emerald-600 dark:text-emerald-400" />
                                            ) : (
                                                <span className="inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-full border border-slate-300 text-[10px] tabular-nums text-slate-500 dark:border-slate-700 dark:text-slate-400">
                                                    {index + 1}
                                                </span>
                                            )}
                                            <span>{operationLabel(stepKey)}</span>
                                        </li>
                                    );
                                })}
                            </ol>
                        </div>

                        <dl className="grid grid-cols-1 gap-3 rounded-xl border border-slate-200 bg-slate-50/50 p-3 text-xs sm:grid-cols-2 dark:border-slate-800 dark:bg-slate-950/40">
                            <div>
                                <dt className="font-medium text-slate-500 dark:text-slate-400">
                                    Pre-commit verification report
                                </dt>
                                <dd className="mt-1 break-all font-mono text-slate-800 dark:text-slate-200">
                                    {preview.pre_commit_verification_report_id ?? 'Not generated yet'}
                                    {preview.pre_commit_verification_result
                                        ? ` (${preview.pre_commit_verification_result})`
                                        : ''}
                                </dd>
                            </div>
                            <div>
                                <dt className="font-medium text-slate-500 dark:text-slate-400">
                                    Deterministic approval hash
                                </dt>
                                <dd className="mt-1 break-all font-mono text-slate-800 dark:text-slate-200">
                                    {preview.approval_hash ?? 'Unavailable until pre-commit validation passes'}
                                </dd>
                            </div>
                        </dl>

                        {!completed && preview.blocking_reason && (
                            <div
                                role="status"
                                className="flex items-start gap-2.5 rounded-xl border border-amber-200 bg-amber-50 p-3 text-sm text-amber-900 dark:border-amber-900/60 dark:bg-amber-950/40 dark:text-amber-200"
                            >
                                <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
                                <span>{preview.blocking_reason}</span>
                            </div>
                        )}

                        {commitError && (
                            <div
                                role="alert"
                                className="flex items-start gap-2.5 rounded-xl border border-red-200 bg-red-50 p-3 text-sm text-red-800 dark:border-red-900/60 dark:bg-red-950/40 dark:text-red-200"
                            >
                                <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
                                <span>{commitError}</span>
                            </div>
                        )}

                        {preview.can_commit && !completed && (
                            <div className="space-y-3 rounded-xl border border-teal-200 bg-teal-50/40 p-4 dark:border-teal-900/60 dark:bg-teal-950/20">
                                {canManage ? (
                                    <>
                                        <label className="flex cursor-pointer items-start gap-2.5 text-sm text-slate-800 dark:text-slate-200">
                                            <input
                                                type="checkbox"
                                                checked={explicitApproval}
                                                onChange={(event) => setExplicitApproval(event.target.checked)}
                                                disabled={submitting}
                                                className="mt-1 h-4 w-4 rounded border-slate-300 text-teal-700 focus:ring-teal-500 dark:border-slate-700 dark:bg-slate-900"
                                            />
                                            <span>
                                                I reviewed the pre-commit verification report, object counts, and
                                                deterministic approval hash above, and explicitly approve{' '}
                                                {preview.resumable ? 'resuming' : 'committing'} this initial migration
                                                batch to Books.
                                            </span>
                                        </label>

                                        <div>
                                            <label htmlFor={`initial-commit-note-${batchId}`} className={labelClass}>
                                                Approval note (optional)
                                            </label>
                                            <input
                                                id={`initial-commit-note-${batchId}`}
                                                type="text"
                                                value={approvalNote}
                                                onChange={(event) => setApprovalNote(event.target.value)}
                                                disabled={submitting}
                                                placeholder="e.g. Verified trial balance and bank inventory against QBO export"
                                                className={inputClass}
                                            />
                                        </div>

                                        <div className="flex flex-wrap items-center gap-3">
                                            <button
                                                type="button"
                                                onClick={() => void handleCommit()}
                                                disabled={!canSubmit}
                                                className={buttonPrimary}
                                            >
                                                {submitting ? (
                                                    <Loader2 className="h-4 w-4 animate-spin" />
                                                ) : (
                                                    <ShieldCheck className="h-4 w-4" />
                                                )}
                                                {submitting ? 'Committing…' : initialCommitActionLabel(preview)}
                                            </button>
                                            <span className="text-xs text-slate-500 dark:text-slate-400">
                                                Batch version {preview.batch_version} · Single-transaction rollback on
                                                validation failure
                                            </span>
                                        </div>
                                    </>
                                ) : (
                                    <div className="flex items-start gap-2.5 text-sm text-slate-700 dark:text-slate-300">
                                        <LockKeyhole className="mt-0.5 h-4 w-4 shrink-0 text-slate-500" />
                                        <span>
                                            Signed in with role{' '}
                                            <strong className="font-semibold">{role ?? 'viewer'}</strong>. Only members
                                            with migration management permission can approve and commit this batch.
                                        </span>
                                    </div>
                                )}
                            </div>
                        )}

                        {commitResult && (
                            <div
                                role="status"
                                className="rounded-xl border border-emerald-200 bg-emerald-50/70 p-4 text-sm text-emerald-950 dark:border-emerald-900/60 dark:bg-emerald-950/30 dark:text-emerald-100"
                            >
                                <div className="flex flex-wrap items-center gap-2 font-semibold">
                                    <CheckCircle2 className="h-4 w-4 text-emerald-600 dark:text-emerald-400" />
                                    <span>
                                        Initial commit complete ({commitResult.batch_status})
                                        {commitResult.resumed ? ' · Resumed' : ''}
                                        {commitResult.idempotent_replay ? ' · Idempotent replay' : ''}
                                    </span>
                                </div>
                                <dl className="mt-3 grid grid-cols-1 gap-3 text-xs sm:grid-cols-3">
                                    <div>
                                        <dt className="font-medium text-emerald-800/80 dark:text-emerald-300/80">
                                            Reference data
                                        </dt>
                                        <dd className="mt-0.5 tabular-nums">
                                            {commitResult.reference_data.created_count} created ·{' '}
                                            {commitResult.reference_data.reused_existing_count} reused
                                        </dd>
                                    </div>
                                    <div>
                                        <dt className="font-medium text-emerald-800/80 dark:text-emerald-300/80">
                                            Journal history
                                        </dt>
                                        <dd className="mt-0.5 tabular-nums">
                                            {plural(commitResult.journal_history.journal_count, 'journal')} ·{' '}
                                            {plural(commitResult.journal_history.line_count, 'line')}
                                        </dd>
                                    </div>
                                    <div>
                                        <dt className="font-medium text-emerald-800/80 dark:text-emerald-300/80">
                                            Bank staging
                                        </dt>
                                        <dd className="mt-0.5 tabular-nums">
                                            {plural(commitResult.bank_staging.envelope_count, 'envelope')} ·{' '}
                                            {plural(commitResult.bank_staging.item_count, 'item')}
                                        </dd>
                                    </div>
                                </dl>
                            </div>
                        )}
                    </>
                )}
            </div>
        </section>
    );
}
