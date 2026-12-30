import { AlertTriangle, CheckCircle2, RotateCcw, ShieldCheck, X } from 'lucide-react';
import { formatMoney } from '@/lib/money';
import type {
    ReconciliationMatchPreview,
    ReconciliationMatchReceipt,
    ReconciliationUnmatchPreview,
} from './reconciliationMatchApproval';

interface MatchPreviewCardProps {
    preview: ReconciliationMatchPreview;
    busy: boolean;
    error: string | null;
    onApprove: () => void;
    onDismiss: () => void;
}

export function ReconciliationMatchPreviewCard({ preview, busy, error, onApprove, onDismiss }: MatchPreviewCardProps) {
    const canApprove = Boolean(preview.writes_enabled && preview.review);

    return (
        <section
            data-reconciliation-match-approval-card
            aria-label="Reconciliation match approval preview"
            className="space-y-2.5 rounded-xl border border-amber-200 bg-amber-50/40 p-3 text-xs dark:border-amber-800/70 dark:bg-amber-950/20"
        >
            <div className="flex items-start justify-between gap-2">
                <div className="flex items-center gap-1.5 font-semibold text-slate-900 dark:text-white">
                    <ShieldCheck className="h-3.5 w-3.5 shrink-0 text-[#1E7E5F] dark:text-emerald-400" />
                    <span>Match approval preview</span>
                </div>
                <span
                    className={`shrink-0 rounded-full px-2 py-0.5 text-[10px] font-semibold ${
                        canApprove
                            ? 'bg-amber-100 text-amber-900 dark:bg-amber-900/50 dark:text-amber-200'
                            : 'bg-slate-200 text-slate-700 dark:bg-slate-800 dark:text-slate-300'
                    }`}
                >
                    {canApprove ? 'Approval required' : 'Preview only · Writes off'}
                </span>
            </div>

            <div className="space-y-1.5 rounded-lg border border-slate-200/80 bg-white/90 p-2.5 font-mono text-[11px] dark:border-slate-700/80 dark:bg-slate-900/70">
                <div className="flex flex-col gap-0.5">
                    <span className="font-sans text-[11px] text-slate-500 dark:text-slate-400">Cleared balance</span>
                    <span className="tabular-figures font-semibold text-slate-900 dark:text-white">
                        <span className="whitespace-nowrap">
                            {formatMoney(preview.cleared_balance_before, preview.currency)}
                        </span>{' '}
                        →{' '}
                        <span className="whitespace-nowrap">
                            {formatMoney(preview.cleared_balance_after, preview.currency)}
                        </span>
                    </span>
                </div>
                <div className="flex flex-col gap-0.5">
                    <span className="font-sans text-[11px] text-slate-500 dark:text-slate-400">Difference</span>
                    <span className="tabular-figures font-semibold text-[#1E7E5F] dark:text-emerald-300">
                        <span className="whitespace-nowrap">
                            {formatMoney(preview.difference_before, preview.currency)}
                        </span>{' '}
                        →{' '}
                        <span className="whitespace-nowrap">
                            {formatMoney(preview.difference_after, preview.currency)}
                        </span>
                    </span>
                </div>
                <div className="flex items-center justify-between gap-2 border-t border-slate-100 pt-1.5 text-[10px] text-slate-500 dark:border-slate-800 dark:text-slate-400">
                    <span className="font-sans">Binding hash</span>
                    <span>{preview.binding_hash.slice(0, 12)}</span>
                </div>
            </div>

            <p className="text-[11px] leading-relaxed text-slate-600 dark:text-slate-300">
                {preview.reversibility.summary}
            </p>

            {error && (
                <div
                    role="alert"
                    className="flex items-start gap-1.5 rounded-lg border border-red-200 bg-red-50 px-2.5 py-2 text-[11px] text-red-700 dark:border-red-900/70 dark:bg-red-950/40 dark:text-red-300"
                >
                    <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                    <span>{error}</span>
                </div>
            )}

            {canApprove ? (
                <div className="flex items-center gap-2 pt-0.5">
                    <button
                        type="button"
                        data-approve-gated-match
                        disabled={busy}
                        onClick={onApprove}
                        className="inline-flex flex-1 cursor-pointer items-center justify-center gap-1.5 rounded-lg bg-[#1E7E5F] px-3 py-2 text-xs font-semibold text-white shadow-xs transition-colors hover:bg-[#17654c] disabled:cursor-not-allowed disabled:opacity-50"
                    >
                        <CheckCircle2 className="h-3.5 w-3.5" />
                        {busy ? 'Confirming…' : 'Approve & confirm match'}
                    </button>
                    <button
                        type="button"
                        disabled={busy}
                        onClick={onDismiss}
                        className="inline-flex cursor-pointer items-center justify-center rounded-lg border border-slate-200 bg-white px-2.5 py-2 text-xs font-medium text-slate-600 hover:bg-slate-50 dark:hover:bg-slate-700 disabled:opacity-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-300"
                    >
                        Cancel
                    </button>
                </div>
            ) : (
                <div className="flex items-center justify-between gap-2 rounded-lg bg-slate-100/90 px-2.5 py-2 text-[11px] text-slate-600 dark:bg-slate-800/80 dark:text-slate-300">
                    <span>Enable assistant draft writes to approve directly.</span>
                    <button
                        type="button"
                        onClick={onDismiss}
                        className="cursor-pointer font-semibold text-slate-700 underline-offset-2 hover:underline dark:text-slate-200"
                    >
                        Dismiss
                    </button>
                </div>
            )}
        </section>
    );
}

interface MatchReceiptCardProps {
    receipt: ReconciliationMatchReceipt;
    unmatchPreview: ReconciliationUnmatchPreview | null;
    busy: boolean;
    error: string | null;
    readOnly: boolean;
    onRequestUnmatchPreview: () => void;
    onApproveUnmatch: () => void;
    onCancelUnmatchPreview: () => void;
}

export function ReconciliationMatchReceiptCard({
    receipt,
    unmatchPreview,
    busy,
    error,
    readOnly,
    onRequestUnmatchPreview,
    onApproveUnmatch,
    onCancelUnmatchPreview,
}: MatchReceiptCardProps) {
    return (
        <section
            data-reconciliation-match-receipt-card
            aria-label="Approved reconciliation match receipt"
            className="space-y-2.5 rounded-xl border border-emerald-200 bg-emerald-50/40 p-3 text-xs dark:border-emerald-800/60 dark:bg-emerald-950/20"
        >
            <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-1.5 font-semibold text-slate-900 dark:text-white">
                    <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-[#1E7E5F] dark:text-emerald-400" />
                    <span>Approved match receipt</span>
                </div>
                <span className="rounded-full bg-emerald-100 px-2 py-0.5 text-[10px] font-semibold text-emerald-800 dark:bg-emerald-900/50 dark:text-emerald-200">
                    {receipt.replayed ? 'Replayed' : 'Matched · Reversible'}
                </span>
            </div>

            <div className="space-y-1 rounded-lg border border-emerald-200/70 bg-white/90 p-2 font-mono text-[11px] dark:border-emerald-900/60 dark:bg-slate-900/70">
                <div className="flex flex-col gap-0.5">
                    <span className="font-sans text-slate-500 dark:text-slate-400">Difference</span>
                    <span className="tabular-figures font-semibold text-slate-900 dark:text-white">
                        <span className="whitespace-nowrap">
                            {formatMoney(receipt.difference_before, receipt.currency)}
                        </span>{' '}
                        →{' '}
                        <span className="whitespace-nowrap">
                            {formatMoney(receipt.difference_after, receipt.currency)}
                        </span>
                    </span>
                </div>
                <div className="flex items-center justify-between gap-2 text-[10px] text-slate-500 dark:text-slate-400">
                    <span className="font-sans">Receipt ID</span>
                    <span>{receipt.receipt_id.slice(0, 8)}</span>
                </div>
            </div>

            {error && (
                <div
                    role="alert"
                    className="flex items-start gap-1.5 rounded-lg border border-red-200 bg-red-50 px-2.5 py-2 text-[11px] text-red-700 dark:border-red-900/70 dark:bg-red-950/40 dark:text-red-300"
                >
                    <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                    <span>{error}</span>
                </div>
            )}

            {!readOnly && receipt.can_unmatch && !unmatchPreview && (
                <button
                    type="button"
                    data-preview-gated-unmatch
                    disabled={busy}
                    onClick={onRequestUnmatchPreview}
                    className="inline-flex w-full cursor-pointer items-center justify-center gap-1.5 rounded-lg border border-amber-300 bg-white px-3 py-2 text-xs font-semibold text-amber-900 transition-colors hover:bg-amber-50 disabled:opacity-50 dark:border-amber-700 dark:bg-slate-900 dark:text-amber-200 dark:hover:bg-amber-950/40"
                >
                    <RotateCcw className="h-3.5 w-3.5" />
                    {busy ? 'Preparing unmatch preview…' : 'Preview reversible unmatch'}
                </button>
            )}

            {!readOnly && unmatchPreview && (
                <div
                    data-reconciliation-unmatch-preview-card
                    className="space-y-2 rounded-lg border border-amber-300 bg-amber-50/70 p-2.5 dark:border-amber-700 dark:bg-amber-950/30"
                >
                    <div className="flex items-center justify-between gap-2">
                        <span className="font-semibold text-amber-950 dark:text-amber-200">Fresh unmatch approval</span>
                        <span className="font-mono text-[10px] text-amber-800 dark:text-amber-300">
                            {unmatchPreview.binding_hash.slice(0, 12)}
                        </span>
                    </div>
                    <div className="flex flex-col gap-0.5 font-mono text-[11px]">
                        <span className="font-sans text-slate-600 dark:text-slate-300">Difference</span>
                        <span className="tabular-figures font-semibold text-slate-900 dark:text-white">
                            <span className="whitespace-nowrap">
                                {formatMoney(unmatchPreview.difference_before, unmatchPreview.currency)}
                            </span>{' '}
                            →{' '}
                            <span className="whitespace-nowrap">
                                {formatMoney(unmatchPreview.difference_after, unmatchPreview.currency)}
                            </span>
                        </span>
                    </div>
                    <div className="flex items-center gap-2">
                        <button
                            type="button"
                            data-approve-gated-unmatch
                            disabled={busy || !unmatchPreview.review}
                            onClick={onApproveUnmatch}
                            className="inline-flex flex-1 cursor-pointer items-center justify-center gap-1.5 rounded-lg bg-red-600 px-3 py-1.5 text-xs font-semibold text-white hover:bg-red-700 disabled:opacity-50"
                        >
                            {busy ? 'Unmatching…' : 'Approve unmatch'}
                        </button>
                        <button
                            type="button"
                            disabled={busy}
                            onClick={onCancelUnmatchPreview}
                            className="inline-flex cursor-pointer items-center justify-center rounded-lg border border-slate-200 bg-white px-2.5 py-1.5 text-xs font-medium text-slate-600 hover:bg-slate-50 dark:hover:bg-slate-700 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-300"
                        >
                            Cancel
                        </button>
                    </div>
                </div>
            )}
        </section>
    );
}

interface UnmatchReceiptBannerProps {
    receipt: ReconciliationMatchReceipt;
    onDismiss: () => void;
}

export function ReconciliationUnmatchReceiptBanner({ receipt, onDismiss }: UnmatchReceiptBannerProps) {
    return (
        <div
            data-reconciliation-unmatch-receipt
            className="flex items-start justify-between gap-2 rounded-xl border border-slate-200 bg-slate-50 p-2.5 text-xs dark:border-slate-700 dark:bg-slate-800/70"
        >
            <div className="space-y-0.5">
                <p className="font-semibold text-slate-900 dark:text-white">Match reversed via fresh approval</p>
                <p className="font-mono text-[11px] text-slate-600 dark:text-slate-300">
                    Difference: {formatMoney(receipt.difference_before, receipt.currency)} →{' '}
                    {formatMoney(receipt.difference_after, receipt.currency)}
                </p>
            </div>
            <button
                type="button"
                aria-label="Dismiss unmatch receipt"
                onClick={onDismiss}
                className="cursor-pointer rounded p-0.5 text-slate-400 hover:text-slate-700 dark:hover:text-slate-200"
            >
                <X className="h-3.5 w-3.5" />
            </button>
        </div>
    );
}
