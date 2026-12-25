import { AlertTriangle, ChevronRight, FileSearch, Info, Loader2, RefreshCw, ShieldCheck } from 'lucide-react';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
    agingSummary,
    coverageAssessment,
    decimalControlSummary,
    driftDescription,
    driftLabel,
    effectiveDriftState,
    exactCountDelta,
    parallelAuthorityActive,
    parallelAuthorityPostFlip,
    rowHashSummary,
    stringList,
    type CoverageAssessment,
    type EffectiveDriftState,
    type ParallelComparisonDetail,
    type ParallelComparisonException,
    type ParallelComparisonSummary,
    type ParallelWorkspaceAuthority,
} from '@/components/migration/parallelRun';
import { ExceptionRecoveryEvidence, ExceptionResolutionModal } from '@/components/migration/MigrationVerificationPanel';
import type { ExceptionRecoveryTarget, ExceptionResolutionAction } from '@/components/migration/migrationVerification';
import { getJsonHeaders } from '@/lib/csrf';
import { workspacePath } from '@/types/books';

function cx(...classes: Array<string | false | null | undefined>) {
    return classes.filter(Boolean).join(' ');
}

async function parseError(response: Response, fallback: string): Promise<string> {
    try {
        const body = await response.json();
        if (typeof body?.message === 'string') return body.message;
    } catch {
        // Fall through to bounded HTTP evidence.
    }
    return `${fallback} (HTTP ${response.status})`;
}

function titleize(value: string | null | undefined) {
    if (!value) return 'Unknown';
    return value.replaceAll('_', ' ').replace(/\b\w/g, (char) => char.toUpperCase());
}

function shortHash(hash: string | null | undefined) {
    if (!hash) return 'Unavailable';
    return hash.length <= 18 ? hash : `${hash.slice(0, 12)}…${hash.slice(-6)}`;
}

function boolText(value: boolean | null | undefined) {
    if (value === true) return 'Yes';
    if (value === false) return 'No';
    return 'Unknown';
}

function formatAge(seconds: number | null | undefined) {
    if (seconds === null || seconds === undefined || !Number.isFinite(seconds)) return 'Unknown age';
    const days = Math.floor(seconds / 86_400);
    const hours = Math.floor((seconds % 86_400) / 3600);
    if (days > 0) return `${days}d ${hours}h old`;
    const minutes = Math.floor((seconds % 3600) / 60);
    if (hours > 0) return `${hours}h ${minutes}m old`;
    return `${Math.max(0, minutes)}m old`;
}

function evidenceStateTone(state: 'complete' | 'incomplete' | 'unknown') {
    if (state === 'complete') {
        return 'border-emerald-200 bg-emerald-50 text-emerald-800 dark:border-emerald-900 dark:bg-emerald-950/40 dark:text-emerald-200';
    }
    if (state === 'incomplete') {
        return 'border-amber-200 bg-amber-50 text-amber-900 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-200';
    }
    return 'border-slate-300 bg-slate-100 text-slate-700 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200';
}

function driftTone(state: EffectiveDriftState) {
    switch (state) {
        case 'none':
            return 'border-emerald-200 bg-emerald-50 text-emerald-800 dark:border-emerald-900 dark:bg-emerald-950/40 dark:text-emerald-200';
        case 'operational_write_drift':
            return 'border-red-200 bg-red-50 text-red-800 dark:border-red-900 dark:bg-red-950/40 dark:text-red-200';
        case 'source_change':
            return 'border-sky-200 bg-sky-50 text-sky-800 dark:border-sky-900 dark:bg-sky-950/40 dark:text-sky-200';
        case 'target_correction':
            return 'border-violet-200 bg-violet-50 text-violet-800 dark:border-violet-900 dark:bg-violet-950/40 dark:text-violet-200';
        case 'coverage_incomplete':
        case 'coverage_unknown':
        case 'unresolved':
            return 'border-amber-200 bg-amber-50 text-amber-900 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-200';
        default:
            return 'border-slate-300 bg-slate-100 text-slate-700 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200';
    }
}

function severityTone(severity: string) {
    if (severity === 'critical') {
        return 'border-red-200 bg-red-50 text-red-800 dark:border-red-900 dark:bg-red-950/40 dark:text-red-200';
    }
    if (severity === 'warning') {
        return 'border-amber-200 bg-amber-50 text-amber-900 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-200';
    }
    return 'border-sky-200 bg-sky-50 text-sky-800 dark:border-sky-900 dark:bg-sky-950/40 dark:text-sky-200';
}

function Pill({ children, tone }: { children: React.ReactNode; tone: string }) {
    return (
        <span
            className={cx(
                'inline-flex rounded-full border px-2 py-0.5 text-[11px] font-semibold whitespace-nowrap',
                tone,
            )}
        >
            {children}
        </span>
    );
}

function Fact({ label, value, mono = false }: { label: string; value: React.ReactNode; mono?: boolean }) {
    return (
        <div className="min-w-0">
            <dt className="text-[11px] font-semibold tracking-wide text-slate-500 uppercase dark:text-slate-400">
                {label}
            </dt>
            <dd
                className={cx(
                    'mt-1 text-sm break-words text-slate-900 dark:text-slate-100',
                    mono && 'font-mono text-xs',
                )}
            >
                {value}
            </dd>
        </div>
    );
}

function StringChips({ values, missing = false }: { values: string[]; missing?: boolean }) {
    if (values.length === 0) {
        return <span className="text-xs text-slate-500 dark:text-slate-400">None</span>;
    }
    return (
        <div className="flex flex-wrap gap-1.5">
            {values.map((value) => (
                <span
                    key={value}
                    className={cx(
                        'rounded-full border px-2 py-0.5 text-xs font-medium',
                        missing
                            ? 'border-amber-300 bg-amber-50 text-amber-900 dark:border-amber-800 dark:bg-amber-950/40 dark:text-amber-200'
                            : 'border-slate-300 bg-white text-slate-700 dark:border-slate-700 dark:bg-slate-950 dark:text-slate-200',
                    )}
                >
                    {value}
                </span>
            ))}
        </div>
    );
}

function CoveragePill({ coverage }: { coverage: CoverageAssessment }) {
    return (
        <Pill tone={evidenceStateTone(coverage.state)}>
            {coverage.state === 'complete'
                ? 'Coverage complete'
                : coverage.state === 'incomplete'
                  ? 'Coverage incomplete'
                  : 'Coverage unknown'}
        </Pill>
    );
}

function DriftPill({ state }: { state: EffectiveDriftState }) {
    return <Pill tone={driftTone(state)}>{driftLabel(state)}</Pill>;
}

function canonicalFromSummary(comparison: ParallelComparisonSummary) {
    return {
        coverage_completeness: comparison.coverage_completeness ?? undefined,
        drift: {},
    };
}

function ControlAmount({ label, control }: { label: string; control: unknown }) {
    const summary = decimalControlSummary(control);
    if (!summary) {
        return (
            <div className="rounded-lg border border-slate-200 p-3 dark:border-slate-800">
                <div className="text-xs font-semibold text-slate-500 dark:text-slate-400">{label}</div>
                <div className="mt-1 text-sm text-slate-500 dark:text-slate-400">Unavailable in immutable evidence</div>
            </div>
        );
    }
    const matched = summary.result === 'matched';
    return (
        <div className="rounded-lg border border-slate-200 p-3 dark:border-slate-800">
            <div className="flex items-center justify-between gap-2">
                <div className="text-xs font-semibold text-slate-500 dark:text-slate-400">{label}</div>
                <Pill
                    tone={
                        matched
                            ? 'border-emerald-200 bg-emerald-50 text-emerald-800 dark:border-emerald-900 dark:bg-emerald-950/40 dark:text-emerald-200'
                            : 'border-amber-200 bg-amber-50 text-amber-900 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-200'
                    }
                >
                    {titleize(summary.result)}
                </Pill>
            </div>
            <dl className="mt-3 grid gap-2 text-xs sm:grid-cols-3">
                <div>
                    <dt className="text-slate-500 dark:text-slate-400">QuickBooks expected</dt>
                    <dd className="mt-0.5 font-mono text-slate-900 dark:text-slate-100">{summary.expected}</dd>
                </div>
                <div>
                    <dt className="text-slate-500 dark:text-slate-400">Books shadow actual</dt>
                    <dd className="mt-0.5 font-mono text-slate-900 dark:text-slate-100">{summary.actual}</dd>
                </div>
                <div>
                    <dt className="text-slate-500 dark:text-slate-400">Exact delta</dt>
                    <dd className="mt-0.5 font-mono text-slate-900 dark:text-slate-100">{summary.delta}</dd>
                </div>
            </dl>
        </div>
    );
}

function objectValue(value: unknown): Record<string, any> | null {
    return value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, any>) : null;
}

function arrayValue(value: unknown): any[] {
    return Array.isArray(value) ? value : [];
}

function CoverageDetail({ canonical }: { canonical: Record<string, any> }) {
    const coverage = coverageAssessment(canonical);
    const coverageJson = objectValue(canonical.coverage_completeness);
    const objectFamilies = objectValue(coverageJson?.object_families);
    const watermark = objectValue(coverageJson?.watermark);
    const gaps = arrayValue(watermark?.gaps);
    const overlaps = arrayValue(watermark?.overlaps);
    const windows = arrayValue(watermark?.windows);
    const invalidMembers = arrayValue(objectFamilies?.invalid_core_schema_members);

    return (
        <section
            aria-labelledby="parallel-coverage-heading"
            className="rounded-xl border border-slate-200 p-4 dark:border-slate-800"
        >
            <div className="flex flex-col gap-2 sm:flex-row sm:items-start sm:justify-between">
                <div>
                    <h4
                        id="parallel-coverage-heading"
                        className="text-sm font-semibold text-slate-950 dark:text-slate-50"
                    >
                        Coverage completeness evidence
                    </h4>
                    <p className="mt-1 text-xs leading-5 text-slate-500 dark:text-slate-400">
                        Missing members and watermark gaps are unresolved evidence. Absence of a file member is never
                        evidence that QuickBooks had no rows.
                    </p>
                </div>
                <CoveragePill coverage={coverage} />
            </div>

            <div className="mt-4 grid gap-4 lg:grid-cols-2">
                <div className="space-y-3">
                    <div>
                        <div className="text-xs font-semibold text-slate-500 dark:text-slate-400">
                            Required transaction families
                        </div>
                        <div className="mt-1">
                            <StringChips values={coverage.requiredTransactionObjectTypes} />
                        </div>
                    </div>
                    <div>
                        <div className="text-xs font-semibold text-slate-500 dark:text-slate-400">
                            Recognized object families
                        </div>
                        <div className="mt-1">
                            <StringChips values={coverage.recognizedObjectTypes} />
                        </div>
                    </div>
                    <div>
                        <div className="text-xs font-semibold text-slate-500 dark:text-slate-400">
                            Missing required families
                        </div>
                        <div className="mt-1">
                            <StringChips values={coverage.missingTransactionObjectTypes} missing />
                        </div>
                    </div>
                </div>
                <dl className="grid gap-3 sm:grid-cols-2">
                    <Fact label="Object-family completeness" value={boolText(coverage.objectFamiliesComplete)} />
                    <Fact label="Watermark completeness" value={boolText(coverage.watermarkComplete)} />
                    <Fact label="Member metadata present" value={boolText(coverage.memberMetadataPresent)} />
                    <Fact label="Member metadata complete" value={boolText(coverage.memberMetadataComplete)} />
                    <Fact label="Declared members" value={coverage.declaredMemberCount ?? 'Unknown'} />
                    <Fact label="Invalid core schemas" value={coverage.invalidCoreSchemaMemberCount ?? 'Unknown'} />
                    <Fact label="Watermark windows" value={coverage.watermarkWindowCount ?? 'Unknown'} />
                    <Fact
                        label="Gaps / overlaps"
                        value={`${coverage.watermarkGapCount ?? 'Unknown'} / ${coverage.watermarkOverlapCount ?? 'Unknown'}`}
                    />
                    <Fact label="First window start" value={coverage.firstWindowStart ?? 'Unknown'} mono />
                    <Fact label="Latest window end" value={coverage.latestWindowEnd ?? 'Unknown'} mono />
                </dl>
            </div>

            {(gaps.length > 0 || overlaps.length > 0 || invalidMembers.length > 0) && (
                <div className="mt-4 space-y-3 rounded-lg border border-amber-200 bg-amber-50 p-3 text-xs text-amber-950 dark:border-amber-900 dark:bg-amber-950/30 dark:text-amber-100">
                    {gaps.length > 0 && (
                        <div>
                            <div className="font-semibold">Watermark gaps</div>
                            <ul className="mt-1 space-y-1">
                                {gaps.slice(0, 4).map((gap, index) => (
                                    <li key={`gap-${index}`} className="font-mono break-words">
                                        {String(gap.prior_window_end ?? 'unknown end')} → expected{' '}
                                        {String(gap.expected_next_window_start ?? 'unknown')} / actual{' '}
                                        {String(gap.actual_next_window_start ?? gap.reason ?? 'unknown')}
                                    </li>
                                ))}
                                {gaps.length > 4 && (
                                    <li>{gaps.length - 4} additional gap(s) remain in immutable evidence.</li>
                                )}
                            </ul>
                        </div>
                    )}
                    {overlaps.length > 0 && (
                        <div>{overlaps.length} overlapping watermark window(s) make coverage incomplete.</div>
                    )}
                    {invalidMembers.length > 0 && (
                        <div>
                            <div className="font-semibold">Schema-invalid core members</div>
                            <ul className="mt-1 space-y-1">
                                {invalidMembers.slice(0, 4).map((member, index) => (
                                    <li key={`member-${index}`}>
                                        {String(member.member_name ?? 'unknown member')}:{' '}
                                        {stringList(member.missing_required_families).join(', ') ||
                                            'schema evidence invalid'}
                                    </li>
                                ))}
                                {invalidMembers.length > 4 && (
                                    <li>{invalidMembers.length - 4} additional invalid member(s) remain.</li>
                                )}
                            </ul>
                        </div>
                    )}
                </div>
            )}

            {windows.length > 0 && (
                <div className="mt-4 overflow-x-auto">
                    <table
                        className="w-full min-w-[34rem] border-collapse text-left text-xs"
                        aria-label="Comparison watermark windows"
                    >
                        <thead>
                            <tr className="border-b border-slate-200 text-slate-500 dark:border-slate-800 dark:text-slate-400">
                                <th className="py-2 pr-3 font-semibold">Window</th>
                                <th className="py-2 pr-3 font-semibold">Delta batch</th>
                                <th className="py-2 font-semibold">Current</th>
                            </tr>
                        </thead>
                        <tbody>
                            {windows.slice(0, 8).map((window) => (
                                <tr
                                    key={String(window.delta_batch_id)}
                                    className="border-b border-slate-100 last:border-0 dark:border-slate-800"
                                >
                                    <td className="py-2 pr-3 font-mono text-slate-800 dark:text-slate-200">
                                        {String(window.start ?? 'unknown')} → {String(window.end ?? 'unknown')}
                                    </td>
                                    <td className="py-2 pr-3 font-mono text-slate-600 dark:text-slate-300">
                                        {String(window.delta_batch_id)}
                                    </td>
                                    <td className="py-2 text-slate-700 dark:text-slate-200">
                                        {window.current === true ? 'Yes' : 'No'}
                                    </td>
                                </tr>
                            ))}
                        </tbody>
                    </table>
                    {windows.length > 8 && (
                        <p className="mt-2 text-xs text-slate-500 dark:text-slate-400">
                            Window list is bounded in the dashboard; the immutable report retains the complete evidence
                            set.
                        </p>
                    )}
                </div>
            )}
        </section>
    );
}

function ControlsDetail({ canonical }: { canonical: Record<string, any> }) {
    const controls = objectValue(canonical.controls);
    const journal = objectValue(controls?.journal);
    const bank = objectValue(controls?.bank);
    const tax = objectValue(controls?.tax);
    const closing = objectValue(controls?.cash_bank_closing_balance);
    const reconciliation = objectValue(controls?.reconciliation);
    const bankAccounts = arrayValue(bank?.accounts);

    return (
        <section
            aria-labelledby="parallel-controls-heading"
            className="rounded-xl border border-slate-200 p-4 dark:border-slate-800"
        >
            <h4 id="parallel-controls-heading" className="text-sm font-semibold text-slate-950 dark:text-slate-50">
                Exact scale-8 period controls
            </h4>
            <p className="mt-1 text-xs leading-5 text-slate-500 dark:text-slate-400">
                Amounts are rendered as immutable decimal strings with zero float coercion. These are period movement
                controls, not cumulative closing-balance claims.
            </p>
            <div className="mt-4 grid gap-3 lg:grid-cols-3">
                <div className="rounded-lg bg-slate-50 p-3 dark:bg-slate-950/60">
                    <div className="text-xs font-semibold text-slate-500 dark:text-slate-400">Journal entries</div>
                    <div className="mt-1 text-lg font-semibold text-slate-950 dark:text-slate-50">
                        {exactCountDelta(typeof journal?.count_delta === 'number' ? journal.count_delta : null)}
                    </div>
                    <div className="text-xs text-slate-500 dark:text-slate-400">
                        count delta (Books actual − QuickBooks expected)
                    </div>
                </div>
                <div className="rounded-lg bg-slate-50 p-3 dark:bg-slate-950/60">
                    <div className="text-xs font-semibold text-slate-500 dark:text-slate-400">Bank transactions</div>
                    <div className="mt-1 text-lg font-semibold text-slate-950 dark:text-slate-50">
                        {exactCountDelta(typeof bank?.count_delta === 'number' ? bank.count_delta : null)}
                    </div>
                    <div className="text-xs text-slate-500 dark:text-slate-400">
                        count delta (Books actual − QuickBooks expected)
                    </div>
                </div>
                <div className="rounded-lg bg-slate-50 p-3 dark:bg-slate-950/60">
                    <div className="text-xs font-semibold text-slate-500 dark:text-slate-400">
                        Zero-tolerance policy
                    </div>
                    <div className="mt-1 text-lg font-semibold text-slate-950 dark:text-slate-50">
                        scale {String(objectValue(canonical.zero_tolerance_policy)?.scale ?? 8)}
                    </div>
                    <div className="text-xs text-slate-500 dark:text-slate-400">
                        exact decimal comparison; no tolerance absorption
                    </div>
                </div>
            </div>
            <div className="mt-4 grid gap-3 xl:grid-cols-2">
                <ControlAmount label="Journal debit movement" control={journal?.debit_total} />
                <ControlAmount label="Journal credit movement" control={journal?.credit_total} />
                <ControlAmount
                    label="Tax-coded movement"
                    control={{
                        expected: tax?.expected_total_movement,
                        actual: tax?.actual_total_movement,
                        delta: tax?.amount_delta,
                        result: tax?.difference_detected === false ? 'matched' : 'documented_difference',
                    }}
                />
                <div className="rounded-lg border border-slate-200 p-3 dark:border-slate-800">
                    <div className="text-xs font-semibold text-slate-500 dark:text-slate-400">
                        Cash/bank closing balance boundary
                    </div>
                    <div className="mt-2 text-sm font-semibold text-slate-900 dark:text-slate-100">
                        {titleize(closing?.result)}
                    </div>
                    <p className="mt-1 text-xs leading-5 text-slate-500 dark:text-slate-400">
                        {typeof closing?.reason === 'string'
                            ? closing.reason
                            : 'Closing balances are not evaluable unless the immutable report says otherwise.'}
                    </p>
                </div>
            </div>

            {bankAccounts.length > 0 && (
                <div className="mt-4 overflow-x-auto">
                    <table
                        className="w-full min-w-[48rem] border-collapse text-left text-xs"
                        aria-label="Bank transaction controls by financial account"
                    >
                        <thead>
                            <tr className="border-b border-slate-200 text-slate-500 dark:border-slate-800 dark:text-slate-400">
                                <th className="py-2 pr-3 font-semibold">Financial account</th>
                                <th className="py-2 pr-3 font-semibold">Count delta</th>
                                <th className="py-2 pr-3 font-semibold">Inflow delta</th>
                                <th className="py-2 pr-3 font-semibold">Outflow delta</th>
                                <th className="py-2 font-semibold">Currency</th>
                            </tr>
                        </thead>
                        <tbody>
                            {bankAccounts.map((account) => {
                                const inflow = decimalControlSummary(account.inflow_total);
                                const outflow = decimalControlSummary(account.outflow_total);
                                return (
                                    <tr
                                        key={String(account.financial_account_id)}
                                        className="border-b border-slate-100 last:border-0 dark:border-slate-800"
                                    >
                                        <td className="py-2 pr-3 font-mono text-slate-700 dark:text-slate-200">
                                            {String(account.financial_account_id)}
                                        </td>
                                        <td className="py-2 pr-3 font-mono text-slate-900 dark:text-slate-100">
                                            {exactCountDelta(account.count_delta)}
                                        </td>
                                        <td className="py-2 pr-3 font-mono text-slate-900 dark:text-slate-100">
                                            {inflow?.delta ?? 'Unavailable'}
                                        </td>
                                        <td className="py-2 pr-3 font-mono text-slate-900 dark:text-slate-100">
                                            {outflow?.delta ?? 'Unavailable'}
                                        </td>
                                        <td className="py-2 text-slate-700 dark:text-slate-200">
                                            {String(account.currency_code ?? 'Unknown')}
                                        </td>
                                    </tr>
                                );
                            })}
                        </tbody>
                    </table>
                </div>
            )}

            <div className="mt-4 rounded-lg border border-slate-200 bg-slate-50 p-3 text-xs leading-5 text-slate-600 dark:border-slate-800 dark:bg-slate-950/50 dark:text-slate-300">
                <span className="font-semibold">Reconciliation control:</span> {titleize(reconciliation?.result)} —{' '}
                {typeof reconciliation?.reason === 'string'
                    ? reconciliation.reason
                    : 'No reconciliation applicability evidence is available.'}
            </div>
        </section>
    );
}

function ExceptionRows({
    exceptions,
    canManage,
    ownerOrAccountant,
    onResolutionAction,
}: {
    exceptions: ParallelComparisonException[];
    canManage: boolean;
    ownerOrAccountant: boolean;
    onResolutionAction: (exception: ExceptionRecoveryTarget, action: ExceptionResolutionAction) => void;
}) {
    if (exceptions.length === 0) {
        return (
            <div className="rounded-lg border border-dashed border-slate-300 p-4 text-sm text-slate-500 dark:border-slate-700 dark:text-slate-400">
                No comparison-linked exceptions are recorded in the immutable report.
            </div>
        );
    }
    return (
        <ul className="space-y-3" aria-label="Parallel comparison drift exceptions">
            {exceptions.map((exception) => (
                <li key={exception.id} className="rounded-xl border border-slate-200 p-3 dark:border-slate-800">
                    <div className="flex flex-col gap-2 sm:flex-row sm:items-start sm:justify-between">
                        <div className="flex flex-wrap items-center gap-2">
                            <Pill tone={severityTone(exception.severity)}>{titleize(exception.severity)}</Pill>
                            <span className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                                {titleize(exception.reason_code)}
                            </span>
                        </div>
                        <div className="text-xs text-slate-500 dark:text-slate-400">
                            {formatAge(exception.age_seconds)} · opened{' '}
                            <time dateTime={exception.created_at}>{exception.created_at}</time>
                        </div>
                    </div>
                    <p className="mt-2 text-sm leading-6 text-slate-700 dark:text-slate-300">
                        {exception.owner_explanation}
                    </p>
                    <dl className="mt-3 grid gap-2 text-xs sm:grid-cols-3">
                        <Fact label="Status" value={titleize(exception.status)} />
                        <Fact
                            label="Object identity evidence"
                            value={exception.object_identity_id ?? 'Not object-bound'}
                            mono
                        />
                        <Fact
                            label="Object version evidence"
                            value={exception.migration_object_id ?? 'Not object-bound'}
                            mono
                        />
                    </dl>
                    <div className="mt-3">
                        <ExceptionRecoveryEvidence
                            exception={exception}
                            canManage={canManage}
                            ownerOrAccountant={ownerOrAccountant}
                            onResolutionAction={onResolutionAction}
                        />
                    </div>
                </li>
            ))}
        </ul>
    );
}

function ComparisonDetailView({
    detail,
    summary,
    canManage,
    ownerOrAccountant,
    onResolutionAction,
}: {
    detail: ParallelComparisonDetail;
    summary: ParallelComparisonSummary;
    canManage: boolean;
    ownerOrAccountant: boolean;
    onResolutionAction: (exception: ExceptionRecoveryTarget, action: ExceptionResolutionAction) => void;
}) {
    const canonical = detail.canonical_deltas_json;
    const drift = objectValue(canonical.drift);
    const coverage = coverageAssessment(canonical);
    const effective = effectiveDriftState(summary.drift_classification, canonical);
    const rowHash = rowHashSummary(canonical);
    const rowHashEvidence = objectValue(canonical.row_hash_evidence);
    const missingRows = arrayValue(rowHashEvidence?.missing_in_current_quickbooks_extract);
    const newRows = arrayValue(rowHashEvidence?.new_in_current_quickbooks_extract);
    const aging = agingSummary(canonical);
    const identity = objectValue(canonical.identity_semantics);
    const snapshots = objectValue(canonical.snapshots);
    const scope = objectValue(canonical.scope);
    const evidenceProblems = Array.isArray(drift?.oracle_or_evidence_problems) ? drift.oracle_or_evidence_problems : [];
    const targetProblems = Array.isArray(drift?.target_effect_problem_examples)
        ? drift.target_effect_problem_examples
        : [];
    const backendNoneButUnresolved = summary.drift_classification === 'none' && effective !== 'none';

    return (
        <div className="mt-5 space-y-4 border-t border-slate-200 pt-5 dark:border-slate-800">
            <div className="flex flex-col gap-3 lg:flex-row lg:items-start lg:justify-between">
                <div>
                    <div className="flex flex-wrap items-center gap-2">
                        <h3 className="text-lg font-semibold text-slate-950 dark:text-slate-50">
                            Comparison {summary.comparison_period_start} → {summary.comparison_period_end}
                        </h3>
                        <DriftPill state={effective} />
                        <CoveragePill coverage={coverage} />
                    </div>
                    <p className="mt-2 max-w-3xl text-sm leading-6 text-slate-600 dark:text-slate-300">
                        {driftDescription(effective)}
                    </p>
                    {backendNoneButUnresolved && (
                        <p className="mt-2 rounded-lg border border-amber-200 bg-amber-50 p-2 text-xs text-amber-950 dark:border-amber-900 dark:bg-amber-950/30 dark:text-amber-100">
                            Backend list classification is <span className="font-mono">none</span>, but coverage
                            evidence is not complete; this dashboard correctly treats the cycle as unresolved rather
                            than clean.
                        </p>
                    )}
                </div>
                <dl className="grid min-w-0 gap-2 text-xs sm:grid-cols-2 lg:max-w-md">
                    <Fact label="Report hash" value={shortHash(summary.canonical_comparison_sha256)} mono />
                    <Fact
                        label="Authority event"
                        value={shortHash(
                            typeof canonical.authority_transition_event_id === 'string'
                                ? canonical.authority_transition_event_id
                                : null,
                        )}
                        mono
                    />
                    <Fact
                        label="Comparison epoch"
                        value={String(canonical.comparison_epoch ?? summary.comparison_epoch)}
                    />
                    <Fact label="Root-chain position" value={`#${detail.root_chain_sequence}`} />
                    <Fact label="Root batch evidence" value={detail.root_batch_id} mono />
                    <Fact label="Delta batch evidence" value={detail.delta_batch_id} mono />
                    <Fact label="Report version" value={String(canonical.version ?? 'Unknown')} mono />
                </dl>
            </div>

            <section
                className="rounded-xl border border-sky-200 bg-sky-50 p-4 dark:border-sky-900 dark:bg-sky-950/25"
                aria-labelledby="identity-boundary-heading"
            >
                <div className="flex gap-3">
                    <Info className="mt-0.5 h-5 w-5 shrink-0 text-sky-700 dark:text-sky-300" />
                    <div>
                        <h4
                            id="identity-boundary-heading"
                            className="text-sm font-semibold text-sky-950 dark:text-sky-100"
                        >
                            Hash-only identity boundary
                        </h4>
                        <p className="mt-1 text-sm leading-6 text-sky-900 dark:text-sky-100">
                            {typeof identity?.copy === 'string'
                                ? identity.copy
                                : 'Rows are hash-only file evidence, not exact QuickBooks object identities.'}
                        </p>
                        <ul className="mt-2 grid gap-1 text-xs leading-5 text-sky-900 sm:grid-cols-2 dark:text-sky-100">
                            <li>Hash-only rows are evidence, not QuickBooks object IDs.</li>
                            <li>Edits appear as missing-plus-new candidates.</li>
                            <li>Absence is never a tombstone or automatic deletion.</li>
                            <li>Cumulative closing balances are not evaluable from these periodic exports.</li>
                        </ul>
                    </div>
                </div>
            </section>

            <div className="grid gap-4 xl:grid-cols-2">
                <section
                    className="rounded-xl border border-slate-200 p-4 dark:border-slate-800"
                    aria-labelledby="scope-evidence-heading"
                >
                    <h4 id="scope-evidence-heading" className="text-sm font-semibold text-slate-950 dark:text-slate-50">
                        Immutable scope and snapshot evidence
                    </h4>
                    <dl className="mt-3 grid gap-3 sm:grid-cols-2">
                        <Fact
                            label="Operation scope"
                            value={String(canonical.operation_scope_key ?? summary.operation_scope_key)}
                            mono
                        />
                        <Fact
                            label="Currency / account"
                            value={`${String(scope?.currency_code ?? summary.currency_code)} / ${summary.financial_account_id ? shortHash(summary.financial_account_id) : 'all scoped accounts'}`}
                            mono
                        />
                        <Fact
                            label="QuickBooks snapshot"
                            value={shortHash(
                                typeof snapshots?.quickbooks_sha256 === 'string' ? snapshots.quickbooks_sha256 : null,
                            )}
                            mono
                        />
                        <Fact
                            label="Books snapshot"
                            value={shortHash(
                                typeof snapshots?.books_sha256 === 'string' ? snapshots.books_sha256 : null,
                            )}
                            mono
                        />
                        <Fact
                            label="Verifier"
                            value={String(objectValue(canonical.verification_oracle)?.verifier_version ?? 'Unknown')}
                            mono
                        />
                        <Fact
                            label="Rule"
                            value={String(objectValue(canonical.verification_oracle)?.rule_version ?? 'Unknown')}
                            mono
                        />
                    </dl>
                </section>

                <section
                    className="rounded-xl border border-slate-200 p-4 dark:border-slate-800"
                    aria-labelledby="row-hash-heading"
                >
                    <h4 id="row-hash-heading" className="text-sm font-semibold text-slate-950 dark:text-slate-50">
                        Row-hash drift evidence
                    </h4>
                    <dl className="mt-3 grid gap-3 sm:grid-cols-3">
                        <Fact label="Unchanged rows" value={rowHash.unchangedCount ?? 'Unknown'} />
                        <Fact label="Missing candidates" value={rowHash.missingCount ?? 'Unknown'} />
                        <Fact label="New candidates" value={rowHash.newCount ?? 'Unknown'} />
                        <Fact label="Ordering instability" value={boolText(rowHash.orderingInstability)} />
                        <Fact label="Auto-removed" value={boolText(rowHash.missingRowsAutoRemoved)} />
                        <Fact label="Edit semantics" value={rowHash.changedObjectsSemantics ?? 'Unavailable'} />
                    </dl>
                    {(missingRows.length > 0 || newRows.length > 0) && (
                        <div className="mt-4 space-y-3">
                            {[
                                ['Missing hash-only rows', missingRows, 'missing_hash_instances'],
                                ['New hash-only rows', newRows, 'new_hash_instances'],
                            ].map(([label, rows, countKey]) => {
                                const typedRows = rows as any[];
                                if (typedRows.length === 0) return null;
                                return (
                                    <div
                                        key={String(label)}
                                        className="rounded-lg border border-slate-200 p-3 dark:border-slate-800"
                                    >
                                        <div className="text-xs font-semibold text-slate-700 dark:text-slate-200">
                                            {String(label)}
                                        </div>
                                        <ul className="mt-2 space-y-2">
                                            {typedRows.slice(0, 4).map((row, index) => (
                                                <li
                                                    key={`${String(label)}-${index}`}
                                                    className="text-xs leading-5 text-slate-600 dark:text-slate-300"
                                                >
                                                    <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                                                        <span className="font-semibold text-slate-800 dark:text-slate-100">
                                                            {titleize(row.source_object_type)}
                                                        </span>
                                                        <span className="font-mono">
                                                            {String(row[countKey as string] ?? 'unknown')} instance(s)
                                                        </span>
                                                        <span
                                                            className="font-mono text-slate-500 dark:text-slate-400"
                                                            title={String(row.object_dedupe_sha256 ?? '')}
                                                        >
                                                            {shortHash(row.object_dedupe_sha256)}
                                                        </span>
                                                    </div>
                                                    <div className="mt-0.5 text-slate-500 dark:text-slate-400">
                                                        {String(
                                                            row.semantic ??
                                                                'Hash-only row evidence; no object lineage claimed.',
                                                        )}
                                                    </div>
                                                </li>
                                            ))}
                                        </ul>
                                        {typedRows.length > 4 && (
                                            <div className="mt-2 text-xs text-slate-500 dark:text-slate-400">
                                                {typedRows.length - 4} additional row group(s) remain in immutable
                                                evidence.
                                            </div>
                                        )}
                                    </div>
                                );
                            })}
                        </div>
                    )}
                    <p className="mt-3 text-xs leading-5 text-slate-500 dark:text-slate-400">
                        Missing/new counts are evidence candidates only. They never assert exact object deletion, edit
                        lineage, or stable duplicate identity. Ordering instability is data-quality evidence, not object
                        identity.
                    </p>
                </section>
            </div>

            <CoverageDetail canonical={canonical} />
            <ControlsDetail canonical={canonical} />

            <div className="grid gap-4">
                <section
                    className="rounded-xl border border-slate-200 p-4 dark:border-slate-800"
                    aria-labelledby="aging-heading"
                >
                    <h4 id="aging-heading" className="text-sm font-semibold text-slate-950 dark:text-slate-50">
                        Unresolved exception aging
                    </h4>
                    <dl className="mt-3 grid gap-3 sm:grid-cols-2">
                        <Fact label="Open root-chain exceptions" value={aging.openCount ?? 'Unknown'} />
                        <Fact label="Acknowledged" value={aging.acknowledgedCount ?? 'Unknown'} />
                        <Fact label="Oldest open" value={aging.oldestOpenCreatedAt ?? 'Unknown'} mono />
                        <Fact label="Aging basis" value={aging.agingBasis ?? 'Unavailable'} />
                    </dl>
                    <div className="mt-4 space-y-2 text-xs text-slate-600 dark:text-slate-300">
                        <div>
                            Control differences:{' '}
                            {boolText(
                                typeof drift?.control_difference_detected === 'boolean'
                                    ? drift.control_difference_detected
                                    : null,
                            )}
                        </div>
                        <div>
                            Row-hash differences:{' '}
                            {boolText(
                                typeof drift?.row_hash_difference_detected === 'boolean'
                                    ? drift.row_hash_difference_detected
                                    : null,
                            )}
                        </div>
                        <div>
                            Operational write incident:{' '}
                            {boolText(
                                typeof drift?.operational_write_detected === 'boolean'
                                    ? drift.operational_write_detected
                                    : null,
                            )}
                        </div>
                        <div>
                            Corrective remediation evidence:{' '}
                            {boolText(
                                typeof drift?.corrective_remediation_activity_detected === 'boolean'
                                    ? drift.corrective_remediation_activity_detected
                                    : null,
                            )}
                        </div>
                    </div>
                    <div className="mt-4 rounded-lg border border-slate-200 bg-slate-50 p-3 text-xs leading-5 text-slate-600 dark:border-slate-800 dark:bg-slate-950/50 dark:text-slate-300">
                        Corrective remediation review, acceptance, and outcome evidence remain in the migration
                        verification panel; this dashboard discloses the immutable comparison result without
                        re-adjudicating it. Cutover readiness or checklist completion is not evaluated here, even when a
                        cycle has no drift.
                        <button
                            type="button"
                            onClick={() =>
                                document
                                    .getElementById('migration-verification-panel')
                                    ?.scrollIntoView({ behavior: 'smooth', block: 'start' })
                            }
                            className="mt-2 inline-flex min-h-9 items-center rounded-lg border border-slate-300 bg-white px-3 py-1.5 font-semibold text-slate-700 transition hover:bg-slate-100 focus:outline-none focus:ring-2 focus:ring-teal-500 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-200 dark:hover:bg-slate-800"
                        >
                            Open verification and remediation evidence
                        </button>
                    </div>
                    {evidenceProblems.length > 0 && (
                        <div className="mt-4 rounded-lg border border-amber-200 bg-amber-50 p-3 dark:border-amber-900 dark:bg-amber-950/30">
                            <div className="text-xs font-semibold text-amber-950 dark:text-amber-100">
                                Oracle/input evidence problems
                            </div>
                            <ul className="mt-2 max-h-40 space-y-1 overflow-auto text-xs leading-5 text-amber-900 dark:text-amber-100">
                                {evidenceProblems.slice(0, 8).map((problem, index) => (
                                    <li key={`evidence-${index}`}>{String(problem)}</li>
                                ))}
                            </ul>
                            {evidenceProblems.length > 8 && (
                                <div className="mt-1 text-xs text-amber-900 dark:text-amber-100">
                                    {evidenceProblems.length - 8} additional problem(s) remain in immutable evidence.
                                </div>
                            )}
                        </div>
                    )}
                    {targetProblems.length > 0 && (
                        <div className="mt-3 rounded-lg border border-red-200 bg-red-50 p-3 dark:border-red-900 dark:bg-red-950/30">
                            <div className="text-xs font-semibold text-red-950 dark:text-red-100">
                                Target-effect integrity evidence
                            </div>
                            <ul className="mt-2 max-h-40 space-y-1 overflow-auto text-xs leading-5 text-red-900 dark:text-red-100">
                                {targetProblems.slice(0, 6).map((problem, index) => (
                                    <li key={`target-${index}`}>{String(problem)}</li>
                                ))}
                            </ul>
                            {drift?.target_effect_problem_truncated === true && (
                                <div className="mt-1 text-xs text-red-900 dark:text-red-100">
                                    Target-effect examples are truncated by immutable report policy.
                                </div>
                            )}
                        </div>
                    )}
                </section>

                <section
                    className="rounded-xl border border-slate-200 p-4 dark:border-slate-800"
                    aria-labelledby="exceptions-heading"
                >
                    <h4 id="exceptions-heading" className="text-sm font-semibold text-slate-950 dark:text-slate-50">
                        Drift exceptions and owner explanations
                    </h4>
                    <p className="mt-1 text-xs leading-5 text-slate-500 dark:text-slate-400">
                        Rows are exact comparison-linked exception evidence. Aging is computed by the read API at view
                        time from immutable creation timestamps.
                    </p>
                    <div className="mt-4">
                        <ExceptionRows
                            exceptions={detail.exceptions ?? []}
                            canManage={canManage}
                            ownerOrAccountant={ownerOrAccountant}
                            onResolutionAction={onResolutionAction}
                        />
                    </div>
                </section>
            </div>
        </div>
    );
}

export function ParallelRunPanel({
    slug,
    batchId,
    batchKind,
    workspaceAuthority,
    canManage,
    role,
}: {
    slug: string;
    batchId: string;
    batchKind: string;
    workspaceAuthority: ParallelWorkspaceAuthority | null;
    canManage: boolean;
    role: string | null;
}) {
    const [comparisons, setComparisons] = useState<ParallelComparisonSummary[]>([]);
    const [loading, setLoading] = useState(true);
    const [error, setError] = useState<string | null>(null);
    const [selectedComparisonId, setSelectedComparisonId] = useState<string | null>(null);
    const [detail, setDetail] = useState<ParallelComparisonDetail | null>(null);
    const [detailLoading, setDetailLoading] = useState(false);
    const [detailError, setDetailError] = useState<string | null>(null);
    const [resolutionRequest, setResolutionRequest] = useState<{
        exceptionId: string;
        action: ExceptionResolutionAction;
    } | null>(null);
    const detailRequest = useRef(0);

    const listPath = useMemo(() => {
        const resource = batchKind === 'delta_refresh' ? 'delta-refresh-batches' : 'batches';
        return workspacePath(slug, `/migration/${resource}/${batchId}/parallel-comparisons`);
    }, [batchId, batchKind, slug]);

    const loadComparisons = useCallback(async () => {
        setLoading(true);
        setError(null);
        try {
            const response = await fetch(listPath, { credentials: 'same-origin', headers: getJsonHeaders() });
            if (!response.ok) throw new Error(await parseError(response, 'Could not load parallel comparison cycles'));
            const body = (await response.json()) as { parallel_comparisons?: ParallelComparisonSummary[] };
            const rows = body.parallel_comparisons ?? [];
            setComparisons(rows);
            setSelectedComparisonId((current) =>
                rows.some((row) => row.id === current) ? current : (rows.at(-1)?.id ?? null),
            );
        } catch (loadError) {
            setComparisons([]);
            setSelectedComparisonId(null);
            setError(loadError instanceof Error ? loadError.message : 'Could not load parallel comparison cycles');
        } finally {
            setLoading(false);
        }
    }, [listPath]);

    useEffect(() => {
        setDetail(null);
        setDetailError(null);
        void loadComparisons();
    }, [loadComparisons]);

    const loadDetail = useCallback(
        async (comparisonId: string) => {
            const request = ++detailRequest.current;
            setDetailLoading(true);
            setDetailError(null);
            try {
                const response = await fetch(workspacePath(slug, `/migration/parallel-comparisons/${comparisonId}`), {
                    credentials: 'same-origin',
                    headers: getJsonHeaders(),
                });
                if (!response.ok)
                    throw new Error(await parseError(response, 'Could not load parallel comparison evidence'));
                const body = (await response.json()) as { parallel_comparison?: ParallelComparisonDetail };
                if (request !== detailRequest.current) return;
                setDetail(body.parallel_comparison ?? null);
            } catch (loadError) {
                if (request !== detailRequest.current) return;
                setDetail(null);
                setDetailError(
                    loadError instanceof Error ? loadError.message : 'Could not load parallel comparison evidence',
                );
            } finally {
                if (request === detailRequest.current) setDetailLoading(false);
            }
        },
        [slug],
    );

    useEffect(() => {
        if (!selectedComparisonId) {
            detailRequest.current += 1;
            setDetail(null);
            setDetailError(null);
            return;
        }
        void loadDetail(selectedComparisonId);
    }, [selectedComparisonId, loadDetail]);

    const refreshComparisonEvidence = useCallback(async () => {
        await loadComparisons();
        if (selectedComparisonId) await loadDetail(selectedComparisonId);
    }, [loadComparisons, loadDetail, selectedComparisonId]);
    const resolutionException = resolutionRequest
        ? (detail?.exceptions.find((exception) => exception.id === resolutionRequest.exceptionId) ?? null)
        : null;
    const ownerOrAccountant = role === 'owner' || role === 'accountant';

    const active = parallelAuthorityActive(workspaceAuthority);
    const postFlip = parallelAuthorityPostFlip(workspaceAuthority);
    const selectedSummary = comparisons.find((comparison) => comparison.id === selectedComparisonId) ?? null;
    const activationEventId =
        typeof detail?.canonical_deltas_json?.authority_transition_event_id === 'string'
            ? detail.canonical_deltas_json.authority_transition_event_id
            : null;
    const unresolvedCycleCount = comparisons.filter((comparison) => {
        const state = effectiveDriftState(comparison.drift_classification, canonicalFromSummary(comparison));
        return state !== 'none';
    }).length;

    return (
        <section
            id="parallel-run-dashboard"
            className="rounded-2xl border border-slate-200 bg-white shadow-sm dark:border-slate-800 dark:bg-slate-900"
            aria-labelledby="parallel-run-heading"
        >
            <div className="border-b border-slate-200 p-4 dark:border-slate-800">
                <div className="flex flex-col gap-3 lg:flex-row lg:items-start lg:justify-between">
                    <div className="max-w-3xl">
                        <div className="flex flex-wrap items-center gap-2">
                            <h2
                                id="parallel-run-heading"
                                className="text-base font-semibold text-slate-950 dark:text-slate-50"
                            >
                                Parallel-run comparison dashboard
                            </h2>
                            {postFlip ? (
                                <Pill tone="border-emerald-200 bg-emerald-50 text-emerald-800 dark:border-emerald-900 dark:bg-emerald-950/40 dark:text-emerald-200">
                                    Cutover committed · Books authoritative
                                </Pill>
                            ) : active ? (
                                <Pill tone="border-teal-200 bg-teal-50 text-teal-800 dark:border-teal-900 dark:bg-teal-950/40 dark:text-teal-200">
                                    Shadow active · hard read-only
                                </Pill>
                            ) : (
                                <Pill tone="border-slate-300 bg-slate-100 text-slate-700 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200">
                                    Shadow not proven active
                                </Pill>
                            )}
                        </div>
                        <p className="mt-1 text-sm leading-6 text-slate-600 dark:text-slate-300">
                            {postFlip
                                ? 'Books is now authoritative. Parallel-run comparisons below are immutable historical evidence only; they are not a write-back, synchronization, or shadow-write workflow.'
                                : 'QuickBooks remains authoritative during parallel run. Books is a frozen shadow: no write-back, no bidirectional synchronization, and no operational write workflow for migrated scope.'}
                        </p>
                    </div>
                    <button
                        type="button"
                        onClick={() => void loadComparisons()}
                        disabled={loading}
                        className="inline-flex min-h-10 items-center justify-center gap-2 rounded-lg border border-slate-300 bg-white px-3 py-2 text-sm font-semibold text-slate-700 transition hover:bg-slate-50 focus:outline-none focus:ring-2 focus:ring-teal-500 disabled:cursor-not-allowed disabled:opacity-50 dark:border-slate-700 dark:bg-slate-950 dark:text-slate-200 dark:hover:bg-slate-800"
                    >
                        <RefreshCw className={cx('h-4 w-4', loading && 'animate-spin')} />
                        Refresh evidence
                    </button>
                </div>
            </div>

            <div className="p-4">
                <div
                    className={cx(
                        'mb-4 rounded-xl border p-3 text-sm',
                        active || postFlip
                            ? 'border-teal-200 bg-teal-50 text-teal-950 dark:border-teal-900 dark:bg-teal-950/25 dark:text-teal-100'
                            : 'border-amber-200 bg-amber-50 text-amber-950 dark:border-amber-900 dark:bg-amber-950/25 dark:text-amber-100',
                    )}
                    role={active || postFlip ? 'status' : 'alert'}
                >
                    <div className="flex gap-2">
                        {active || postFlip ? (
                            <ShieldCheck className="mt-0.5 h-5 w-5 shrink-0" />
                        ) : (
                            <AlertTriangle className="mt-0.5 h-5 w-5 shrink-0" />
                        )}
                        <div>
                            {postFlip ? (
                                <>
                                    <div className="font-semibold">
                                        Books is authoritative; parallel-run evidence is historical only.
                                    </div>
                                    <div className="mt-1 text-xs leading-5">
                                        Authority epoch {workspaceAuthority?.comparison_epoch ?? 'unknown'} · authority{' '}
                                        {workspaceAuthority?.current_authoritative_system ?? 'unknown'} · mode{' '}
                                        {workspaceAuthority?.migration_interaction_mode ?? 'unknown'} · no active
                                        hard-read-only shadow policy. These comparisons remain immutable pre-flip proof
                                        and do not synchronize or write back to QuickBooks.
                                    </div>
                                </>
                            ) : active ? (
                                <>
                                    <div className="font-semibold">
                                        QuickBooks is authoritative; Books is hard read-only shadow evidence.
                                    </div>
                                    <div className="mt-1 text-xs leading-5">
                                        Authority epoch {workspaceAuthority?.comparison_epoch ?? 'unknown'} · policy{' '}
                                        {workspaceAuthority?.parallel_run_write_policy ?? 'unavailable'}
                                        {activationEventId
                                            ? ` · activation event ${shortHash(activationEventId)}`
                                            : ' · activation event evidence is loading or unavailable'}
                                    </div>
                                </>
                            ) : (
                                <>
                                    <div className="font-semibold">
                                        Hard-read-only shadow activation is not proven for the selected batch evidence.
                                    </div>
                                    <div className="mt-1 text-xs leading-5">
                                        Current authority{' '}
                                        {workspaceAuthority?.current_authoritative_system ?? 'unknown'} · mode{' '}
                                        {workspaceAuthority?.migration_interaction_mode ?? 'unknown'} · policy{' '}
                                        {workspaceAuthority?.parallel_run_write_policy ?? 'none recorded'}. Do not infer
                                        write-back or synchronization from this dashboard.
                                    </div>
                                </>
                            )}
                            {!postFlip && (
                                <div className="mt-2 text-xs leading-5">
                                    Books cannot yet take over rows that are entered in QuickBooks after the import. The
                                    cutover starts only when the later QuickBooks files have no such rows. QuickBooks
                                    stays the official record until then, and Books stays read-only during the
                                    comparison period.
                                </div>
                            )}
                        </div>
                    </div>
                </div>

                {loading ? (
                    <div className="flex items-center gap-2 rounded-xl border border-dashed border-slate-300 p-5 text-sm text-slate-500 dark:border-slate-700 dark:text-slate-400">
                        <Loader2 className="h-4 w-4 animate-spin" /> Loading immutable comparison cycles…
                    </div>
                ) : error ? (
                    <div
                        role="alert"
                        className="rounded-xl border border-red-200 bg-red-50 p-4 text-sm text-red-800 dark:border-red-900 dark:bg-red-950/40 dark:text-red-200"
                    >
                        {error}
                    </div>
                ) : comparisons.length === 0 ? (
                    <div className="rounded-xl border border-dashed border-slate-300 p-6 text-center dark:border-slate-700">
                        <FileSearch className="mx-auto h-9 w-9 text-slate-300 dark:text-slate-600" />
                        <h3 className="mt-2 text-sm font-semibold text-slate-900 dark:text-slate-100">
                            No comparison cycles yet
                        </h3>
                        <p className="mx-auto mt-1 max-w-xl text-sm text-slate-500 dark:text-slate-400">
                            Weekly or monthly parallel comparisons appear here after delta evidence is imported and
                            compared. Empty state does not imply clean drift or complete coverage.
                        </p>
                    </div>
                ) : (
                    <>
                        <div className="mb-4 grid gap-3 sm:grid-cols-3">
                            <div className="rounded-xl bg-slate-50 p-3 dark:bg-slate-950/60">
                                <div className="text-xs font-semibold text-slate-500 dark:text-slate-400">
                                    Comparison cycles
                                </div>
                                <div className="mt-1 text-xl font-semibold text-slate-950 dark:text-slate-50">
                                    {comparisons.length}
                                </div>
                            </div>
                            <div className="rounded-xl bg-slate-50 p-3 dark:bg-slate-950/60">
                                <div className="text-xs font-semibold text-slate-500 dark:text-slate-400">
                                    Unresolved or drifted cycles
                                </div>
                                <div className="mt-1 text-xl font-semibold text-slate-950 dark:text-slate-50">
                                    {unresolvedCycleCount}
                                </div>
                            </div>
                            <div className="rounded-xl bg-slate-50 p-3 dark:bg-slate-950/60">
                                <div className="text-xs font-semibold text-slate-500 dark:text-slate-400">
                                    Latest epoch
                                </div>
                                <div className="mt-1 text-xl font-semibold text-slate-950 dark:text-slate-50">
                                    {comparisons.at(-1)?.comparison_epoch ?? 'Unknown'}
                                </div>
                            </div>
                        </div>

                        <div className="overflow-x-auto rounded-xl border border-slate-200 dark:border-slate-800">
                            <table
                                className="w-full min-w-[62rem] border-collapse text-left text-sm"
                                aria-label="Parallel comparison cycles"
                            >
                                <thead className="bg-slate-50 text-xs text-slate-500 dark:bg-slate-950/60 dark:text-slate-400">
                                    <tr>
                                        <th className="px-3 py-2 font-semibold">Cycle / watermark window</th>
                                        <th className="px-3 py-2 font-semibold">Scope</th>
                                        <th className="px-3 py-2 font-semibold">Epoch</th>
                                        <th className="px-3 py-2 font-semibold">Coverage</th>
                                        <th className="px-3 py-2 font-semibold">Drift</th>
                                        <th className="px-3 py-2 font-semibold">Journal Δ</th>
                                        <th className="px-3 py-2 font-semibold">Bank Δ</th>
                                        <th className="px-3 py-2 font-semibold">Exceptions</th>
                                        <th className="px-3 py-2 font-semibold">Report</th>
                                    </tr>
                                </thead>
                                <tbody>
                                    {comparisons.map((comparison) => {
                                        const coverage = coverageAssessment(canonicalFromSummary(comparison));
                                        const drift = effectiveDriftState(
                                            comparison.drift_classification,
                                            canonicalFromSummary(comparison),
                                        );
                                        const selected = comparison.id === selectedComparisonId;
                                        return (
                                            <tr
                                                key={comparison.id}
                                                className={cx(
                                                    'border-t border-slate-200 dark:border-slate-800',
                                                    selected && 'bg-teal-50/70 dark:bg-teal-950/20',
                                                )}
                                            >
                                                <td className="px-3 py-3">
                                                    <button
                                                        type="button"
                                                        onClick={() => setSelectedComparisonId(comparison.id)}
                                                        aria-pressed={selected}
                                                        className="inline-flex items-center gap-1 rounded-md font-semibold text-slate-900 underline-offset-4 hover:underline focus:outline-none focus:ring-2 focus:ring-teal-500 dark:text-slate-100"
                                                    >
                                                        <ChevronRight
                                                            className={cx(
                                                                'h-4 w-4 transition',
                                                                selected && 'rotate-90',
                                                            )}
                                                        />
                                                        {comparison.comparison_period_start} →{' '}
                                                        {comparison.comparison_period_end}
                                                    </button>
                                                    <div className="mt-1 text-xs text-slate-500 dark:text-slate-400">
                                                        Inclusive exact watermark boundaries
                                                    </div>
                                                </td>
                                                <td className="px-3 py-3">
                                                    <div className="font-mono text-xs text-slate-800 dark:text-slate-200">
                                                        {comparison.operation_scope_key}
                                                    </div>
                                                    <div className="mt-1 text-xs text-slate-500 dark:text-slate-400">
                                                        {comparison.currency_code} ·{' '}
                                                        {comparison.financial_account_id
                                                            ? 'account scoped'
                                                            : 'all scoped accounts'}
                                                    </div>
                                                </td>
                                                <td className="px-3 py-3 text-slate-700 dark:text-slate-200">
                                                    <div>{comparison.comparison_epoch}</div>
                                                    <div className="mt-1 text-xs text-slate-500 dark:text-slate-400">
                                                        root-chain {comparison.root_chain_sequence}
                                                    </div>
                                                </td>
                                                <td className="px-3 py-3">
                                                    <CoveragePill coverage={coverage} />
                                                </td>
                                                <td className="px-3 py-3">
                                                    <DriftPill state={drift} />
                                                </td>
                                                <td className="px-3 py-3 font-mono text-xs text-slate-800 dark:text-slate-200">
                                                    {exactCountDelta(comparison.journal_count_delta)}
                                                </td>
                                                <td className="px-3 py-3 font-mono text-xs text-slate-800 dark:text-slate-200">
                                                    {exactCountDelta(comparison.bank_transaction_count_delta)}
                                                </td>
                                                <td className="px-3 py-3 text-slate-700 dark:text-slate-200">
                                                    {comparison.exception_count}
                                                </td>
                                                <td
                                                    className="px-3 py-3 font-mono text-xs text-slate-500 dark:text-slate-400"
                                                    title={comparison.canonical_comparison_sha256}
                                                >
                                                    {shortHash(comparison.canonical_comparison_sha256)}
                                                </td>
                                            </tr>
                                        );
                                    })}
                                </tbody>
                            </table>
                        </div>

                        {detailLoading ? (
                            <div className="mt-5 flex items-center gap-2 border-t border-slate-200 pt-5 text-sm text-slate-500 dark:border-slate-800 dark:text-slate-400">
                                <Loader2 className="h-4 w-4 animate-spin" /> Loading exact immutable comparison detail…
                            </div>
                        ) : detailError ? (
                            <div
                                role="alert"
                                className="mt-5 rounded-xl border border-red-200 bg-red-50 p-4 text-sm text-red-800 dark:border-red-900 dark:bg-red-950/40 dark:text-red-200"
                            >
                                {detailError}
                            </div>
                        ) : detail && selectedSummary ? (
                            <ComparisonDetailView
                                detail={detail}
                                summary={selectedSummary}
                                canManage={canManage}
                                ownerOrAccountant={ownerOrAccountant}
                                onResolutionAction={(exception, action) =>
                                    setResolutionRequest({ exceptionId: exception.id, action })
                                }
                            />
                        ) : (
                            <div className="mt-5 border-t border-slate-200 pt-5 text-sm text-slate-500 dark:border-slate-800 dark:text-slate-400">
                                Select a comparison cycle to inspect exact evidence.
                            </div>
                        )}
                    </>
                )}
            </div>
            {resolutionRequest && resolutionException && (
                <ExceptionResolutionModal
                    slug={slug}
                    exception={resolutionException}
                    action={resolutionRequest.action}
                    canManage={canManage}
                    ownerOrAccountant={ownerOrAccountant}
                    onClose={() => setResolutionRequest(null)}
                    onRefreshEvidence={refreshComparisonEvidence}
                    onComplete={async () => {
                        setResolutionRequest(null);
                        await refreshComparisonEvidence();
                    }}
                />
            )}
        </section>
    );
}
