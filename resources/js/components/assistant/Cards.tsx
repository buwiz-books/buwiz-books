import { createContext, useContext, useId, useRef, useState } from 'react';
import { defineCatalog } from '@json-render/core';
import { defineRegistry, JSONUIProvider, Renderer } from '@json-render/react';
import { schema } from '@json-render/react/schema';
import { z } from 'zod';
import {
    AlertTriangle,
    ArrowLeftRight,
    BookmarkPlus,
    ListChecks,
    PieChart,
    ReceiptText,
    ShieldCheck,
    Trophy,
} from 'lucide-react';
import { choice, financial, type Card } from './catalog';
import { exceptionReportSchema, type ExceptionReport, type MemoryProposal } from './persistence';
import { workspacePath } from '@/types/books';
import {
    draftJournalPreviewSchema,
    metric,
    metricTitle,
    queryResultSchema,
    sourcePath,
    type BreakdownMetric,
    type CardAction,
    type ComparisonMetric,
    type DraftJournalDiscardPreview,
    type DraftJournalPreview,
    type DraftJournalReceipt,
    approveDiscardDraftJournal,
    approveDraftJournalPreview,
    previewDiscardDraftJournal,
    type Metric,
    type QueryResult,
    type RankingMetric,
    type ServerReview,
    type StandardMetric,
    type WorkflowStepStatus,
    type WorkflowSummary,
} from './activity';
import { Link, router } from '@inertiajs/react';
import { TYPE_LABELS } from '@/components/transactions/constants';
import { ACCOUNT_TYPE_LABELS } from '@/lib/coa';
import { formatMoney } from '@/lib/money';
import type { Snapshot } from './api';

const standardResult = metric.refine(
    (r): r is StandardMetric =>
        r.operation === 'ledger.account_activity' ||
        r.operation === 'accounts.category_activity' ||
        r.operation === 'reports.profit_and_loss',
);
const comparisonResult = metric.refine((r): r is ComparisonMetric => r.operation === 'analysis.compare');
const breakdownResult = metric.refine((r): r is BreakdownMetric => r.operation === 'analysis.breakdown');
const rankingResult = metric.refine(
    (r): r is RankingMetric => r.operation === 'ledger.largest_expense' || r.operation === 'ledger.largest_journal',
);

const catalog = defineCatalog(schema, {
    components: {
        Metric: {
            props: z.strictObject({ result: standardResult }),
            description: 'Books activity from a typed read only',
        },
        Comparison: {
            props: z.strictObject({ result: comparisonResult }),
            description: 'Books period comparison on a verified scope',
        },
        Breakdown: {
            props: z.strictObject({ result: breakdownResult }),
            description: 'Books top contributors and remainder on a verified scope',
        },
        Ranking: {
            props: z.strictObject({ result: rankingResult }),
            description: 'Books largest entries with ties preserved',
        },
        Exceptions: {
            props: z.strictObject({ report: exceptionReportSchema }),
            description: 'Books read-only exception report with full server counts grouped by source ID',
        },
        QueryResult: {
            props: z.strictObject({ result: queryResultSchema }),
            description: 'Books exploratory read-only posted-ledger query result',
        },
        ApprovalPreview: {
            props: z.strictObject({ preview: draftJournalPreviewSchema }),
            description: 'Preview-only draft journal approval card with zero posted impact and writes disabled',
        },
        Financial: { props: financial, description: 'A snapshot selected by the user' },
        Choice: { props: choice, description: 'One or several answers and optional free text' },
        Approval: { props: z.strictObject({}), description: 'A Books-controlled, one-time permission request' },
    },
    actions: {},
});

export interface Approval {
    title: string;
    detail: string;
    before?: string;
    after?: string;
    run: () => void;
}
interface Interaction {
    source?: { slug: string; navigate: () => void };
    runnable?: string[];
    actionsDisabled?: boolean;
    onAction?: (result: Metric, action: CardAction) => void;
    snapshots?: Snapshot[];
    approval?: Approval;
    decide: (decision: string, answer?: string) => void;
}
const InteractionContext = createContext<Interaction | null>(null);

function JournalEvidence({
    slug,
    navigate,
    result,
    sliceIndex,
    count,
    omitted,
    journals,
}: {
    slug: string;
    navigate: () => void;
    result: Metric;
    sliceIndex: number;
    count: number;
    omitted: number;
    journals: { id: string; number: string; date: string }[];
}) {
    if (count === 0) return null;
    return (
        <details>
            <summary className="cursor-pointer">
                {count} {count === 1 ? 'journal' : 'journals'}
            </summary>
            {journals.map((j, k) => (
                <Link
                    key={j.id}
                    href={sourcePath(slug, result, sliceIndex, k)}
                    onClick={navigate}
                    className="flex justify-between gap-2 py-1"
                    onSuccess={() => {
                        requestAnimationFrame(() => {
                            const row = document.querySelector<HTMLElement>(`[data-journal-ref="${j.id}"]`);
                            row?.scrollIntoView({ block: 'center' });
                            row?.focus({ preventScroll: true });
                        });
                    }}
                >
                    {j.number}
                    <span>{j.date}</span>
                </Link>
            ))}
            {omitted > 0 && <small>{omitted} more on the source page</small>}
        </details>
    );
}

function CardActions({ result, sliceIndex = 0 }: { result: Metric; sliceIndex?: number }) {
    const interaction = useContext(InteractionContext);
    const source = interaction?.source;
    if (!source) return null;
    const { slug, navigate } = source;
    const runnable = interaction.runnable ?? [];
    const onAction = interaction.onAction;
    const disabled = Boolean(interaction.actionsDisabled);
    const singleSlice = result.metrics.length === 1;
    const isScopedTarget =
        result.operation === 'ledger.account_activity' ||
        result.operation === 'accounts.category_activity' ||
        result.operation === 'reports.profit_and_loss';
    const canCompare = Boolean(onAction && singleSlice && isScopedTarget && runnable.includes('analysis.compare'));
    const canBreakdown = Boolean(
        onAction &&
        singleSlice &&
        (isScopedTarget || result.operation === 'analysis.compare') &&
        runnable.includes('analysis.breakdown'),
    );
    const targetOp =
        result.operation === 'analysis.compare' || result.operation === 'analysis.breakdown'
            ? result.target_operation
            : result.operation;
    const canIncludeDrafts = Boolean(
        onAction &&
        targetOp === 'ledger.account_activity' &&
        'record' in result &&
        result.record &&
        'status' in result.filter &&
        result.filter.status === 'posted' &&
        runnable.includes('ledger.account_activity'),
    );

    const canPlan = Boolean(canCompare && canBreakdown);
    const showSource = singleSlice;
    if (!canCompare && !canBreakdown && !canIncludeDrafts && !showSource) return null;

    return (
        <div className="ba-card-actions" role="group" aria-label="Card actions">
            {canCompare && (
                <button
                    type="button"
                    className="ba-card-btn"
                    disabled={disabled}
                    onClick={() => onAction?.(result, 'compare')}
                >
                    Compare
                </button>
            )}
            {canBreakdown && (
                <button
                    type="button"
                    className="ba-card-btn"
                    disabled={disabled}
                    onClick={() => onAction?.(result, 'breakdown')}
                >
                    Break down
                </button>
            )}
            {canPlan && (
                <button
                    type="button"
                    className="ba-card-btn"
                    disabled={disabled}
                    onClick={() => onAction?.(result, 'plan')}
                >
                    Run plan
                </button>
            )}
            {canIncludeDrafts && (
                <button
                    type="button"
                    className="ba-card-btn"
                    disabled={disabled}
                    onClick={() => onAction?.(result, 'include_drafts')}
                >
                    Include drafts
                </button>
            )}
            {showSource && (
                <>
                    <Link className="ba-card-btn" href={sourcePath(slug, result, sliceIndex)} onClick={navigate}>
                        Open source
                    </Link>
                    {result.operation === 'analysis.compare' && (
                        <Link
                            className="ba-card-btn"
                            href={sourcePath(slug, result, sliceIndex, undefined, 'prior')}
                            onClick={navigate}
                        >
                            Prior source
                        </Link>
                    )}
                </>
            )}
        </div>
    );
}

function Financial({ index }: { index: number }) {
    const item = useContext(InteractionContext)?.snapshots?.[index];
    if (!item) return null;
    return (
        <section className="ba-card">
            <h3>
                <ReceiptText size={17} />
                {item.label}
            </h3>
            <p className="ba-note">Attached snapshot · {item.kind}</p>
            <dl>
                {Object.entries(item.data)
                    .filter(([, value]) => value)
                    .map(([key, value]) => (
                        <div key={key}>
                            <dt>{key.replaceAll('_', ' ')}</dt>
                            <dd>{value}</dd>
                        </div>
                    ))}
            </dl>
        </section>
    );
}

function Choice({ question, options, multiple }: z.infer<typeof choice>) {
    const interaction = useContext(InteractionContext)!;
    const id = useId();
    const [picked, setPicked] = useState<string[]>([]);
    const [custom, setCustom] = useState('');
    const response = [...picked, custom.trim()].filter(Boolean).join('; ');
    return (
        <fieldset className="ba-card">
            <legend className="sr-only">{question}</legend>
            <h3>
                <ListChecks size={18} />
                {question}
            </h3>
            <p className="ba-note">{multiple ? 'Choose one or more' : 'Choose one'} or write your own answer.</p>
            {options.map((value) => (
                <label key={value}>
                    <input
                        name={id}
                        type={multiple ? 'checkbox' : 'radio'}
                        checked={picked.includes(value)}
                        onChange={(event) => {
                            if (!multiple) {
                                setCustom('');
                                setPicked([value]);
                            } else
                                setPicked(
                                    event.target.checked ? [...picked, value] : picked.filter((x) => x !== value),
                                );
                        }}
                    />
                    {value}
                </label>
            ))}
            <input
                type="text"
                aria-label="Custom answer"
                placeholder="Your answer"
                value={custom}
                maxLength={500}
                onChange={(event) => {
                    setCustom(event.target.value);
                    if (!multiple) setPicked([]);
                }}
            />
            <div className="ba-actions">
                <button onClick={() => interaction.decide('Dismissed')}>Dismiss</button>
                <button disabled={!response} onClick={() => interaction.decide('Answered', response)}>
                    Send answer
                </button>
            </div>
        </fieldset>
    );
}

const permissions = {
    draft_journals: 'Draft journals',
    post_journals: 'Post journals',
    reconcile: 'Reconcile',
    manage_settings: 'Manage settings',
    manage_coa: 'Manage chart of accounts',
    manage_migration: 'Manage migration',
};

// Only v2 Books responses can reach this component, never a model-authored card.
export function ReviewCard({
    review,
    respond,
    dismiss,
}: {
    review: ServerReview;
    respond: (decision: 'approve' | 'revoke') => void;
    dismiss: () => void;
}) {
    const title = useId();
    const account = review.operation === 'ledger.account_activity';
    const filter = account
        ? review.filter.status === 'posted'
            ? 'Posted entries'
            : 'Draft entries'
        : review.filter.include_children
          ? 'Includes subcategories'
          : 'This category only';
    const expiry = new Date(review.expires_at);
    return (
        <section className="ba-card ba-review" aria-labelledby={title}>
            <h3 id={title}>
                <ShieldCheck size={18} aria-hidden />
                {account ? 'Read account activity?' : 'Read category activity?'}
            </h3>
            <p className="ba-note">
                If you approve, Books will read this activity once and show it here. No records will change.
            </p>
            <dl>
                <div>
                    <dt>{account ? 'Account' : 'Category'}</dt>
                    <dd>
                        <bdi>{review.record.label}</bdi>
                        {review.record.detail && (
                            <small className="block">
                                <bdi>{review.record.detail}</bdi>
                            </small>
                        )}
                    </dd>
                </div>
                <div>
                    <dt>Period</dt>
                    <dd>
                        {review.ranges.map(({ from, to }, i) => (
                            <span className="block" key={i}>
                                <time className="whitespace-nowrap">{from}</time>
                                {from !== to && (
                                    <>
                                        {' '}
                                        – <time className="whitespace-nowrap">{to}</time>
                                    </>
                                )}
                            </span>
                        ))}
                    </dd>
                </div>
                <div>
                    <dt>Filter</dt>
                    <dd>{filter}</dd>
                </div>
                <div>
                    <dt>Permission</dt>
                    <dd>{permissions[review.permission]}</dd>
                </div>
                <div>
                    <dt>Expires</dt>
                    <dd>
                        <time dateTime={review.expires_at}>
                            {expiry.toLocaleTimeString(undefined, {
                                hour: 'numeric',
                                minute: '2-digit',
                                second: '2-digit',
                                timeZoneName: 'short',
                            })}
                        </time>
                    </dd>
                </div>
            </dl>
            <div className="ba-actions">
                <button type="button" onClick={dismiss}>
                    Dismiss
                </button>
                <button type="button" onClick={() => respond('revoke')}>
                    Deny
                </button>
                <button type="button" onClick={() => respond('approve')}>
                    Approve
                </button>
            </div>
        </section>
    );
}

function ApprovalCard() {
    const { approval, decide } = useContext(InteractionContext)!;
    const used = useRef(false);
    return (
        <section className="ba-card">
            <h3>
                <ShieldCheck size={18} />
                {approval?.title ?? 'Draft unavailable'}
            </h3>
            <p className="ba-note">
                {approval?.detail ?? 'Attach the current draft field and ask again. Nothing changed.'}
            </p>
            {approval?.after !== undefined && (
                <dl>
                    <div>
                        <dt>Current</dt>
                        <dd>{approval.before || 'Blank'}</dd>
                    </div>
                    <div>
                        <dt>Proposed</dt>
                        <dd>{approval.after}</dd>
                    </div>
                </dl>
            )}
            <div className="ba-actions">
                <button
                    onClick={() => {
                        used.current = true;
                        decide('Dismissed');
                    }}
                >
                    Dismiss
                </button>
                {approval && (
                    <button
                        onClick={() => {
                            if (used.current) return;
                            used.current = true;
                            decide('Approved');
                            approval.run();
                        }}
                    >
                        Approve once
                    </button>
                )}
            </div>
        </section>
    );
}

const notZero = (amount: string) => /[1-9]/.test(amount);

function MetricCard({ result }: { result: StandardMetric }) {
    const source = useContext(InteractionContext)?.source;
    if (!source) return null;
    const { slug, navigate } = source;
    const value = (amount: string) => formatMoney(amount, result.currency);
    const ledger = result.operation === 'ledger.account_activity';
    const pnl = result.operation === 'reports.profit_and_loss';
    const subtitle = ledger
        ? `${result.filter.status} · Ledger`
        : pnl
          ? 'Posted · Profit & Loss'
          : result.filter.include_children
            ? 'Posted · Includes children'
            : 'Posted · This category only';
    return (
        <section className="ba-card ba-metric">
            <h3>
                <ReceiptText size={18} />
                {metricTitle(result)}
            </h3>
            <p className="ba-note">
                {subtitle} · {result.currency}
            </p>
            {result.metrics.map((m, i) => (
                <div key={m.from} className="mb-2">
                    <div className="flex flex-wrap items-center justify-between gap-x-3">
                        <span>
                            {m.from}
                            {m.to !== m.from && ` – ${m.to}`}
                        </span>
                        {result.metrics.length > 1 && (
                            <Link className="ba-card-btn" href={sourcePath(slug, result, i)} onClick={navigate}>
                                Open source
                            </Link>
                        )}
                    </div>
                    {m.count === 0 ? (
                        <>
                            <p className="ba-note">No matching journals.</p>
                            {'opening' in m && (
                                <dl>
                                    <div>
                                        <dt>Posted opening</dt>
                                        <dd>{value(m.opening)}</dd>
                                    </div>
                                    <div>
                                        <dt>Posted closing</dt>
                                        <dd>{value(m.closing)}</dd>
                                    </div>
                                </dl>
                            )}
                        </>
                    ) : (
                        <>
                            <p className="my-1 text-lg font-semibold tabular-nums">
                                {value(m.net)}{' '}
                                <span className="text-xs font-normal">
                                    {ledger ? 'Net change' : pnl ? 'Net income' : 'Category total'}
                                </span>
                            </p>
                            {'debit' in m && (
                                <dl>
                                    <div>
                                        <dt>Debit</dt>
                                        <dd>{value(m.debit)}</dd>
                                    </div>
                                    <div>
                                        <dt>Credit</dt>
                                        <dd>{value(m.credit)}</dd>
                                    </div>
                                    <div>
                                        <dt>Posted opening</dt>
                                        <dd>{value(m.opening)}</dd>
                                    </div>
                                    <div>
                                        <dt>Posted closing</dt>
                                        <dd>{value(m.closing)}</dd>
                                    </div>
                                </dl>
                            )}
                            {'revenue' in m && (
                                <dl>
                                    <div>
                                        <dt>Revenue</dt>
                                        <dd>{value(m.revenue)}</dd>
                                    </div>
                                    <div>
                                        <dt>Cost of revenue</dt>
                                        <dd>{value(m.cost_of_revenue)}</dd>
                                    </div>
                                    <div>
                                        <dt>Gross profit</dt>
                                        <dd>{value(m.gross_profit)}</dd>
                                    </div>
                                    <div>
                                        <dt>Expenses</dt>
                                        <dd>{value(m.expenses)}</dd>
                                    </div>
                                    {(notZero(m.other_income) || notZero(m.other_expenses)) && (
                                        <>
                                            <div>
                                                <dt>Operating income</dt>
                                                <dd>{value(m.operating_income)}</dd>
                                            </div>
                                            <div>
                                                <dt>Other income</dt>
                                                <dd>{value(m.other_income)}</dd>
                                            </div>
                                            <div>
                                                <dt>Other expenses</dt>
                                                <dd>{value(m.other_expenses)}</dd>
                                            </div>
                                        </>
                                    )}
                                </dl>
                            )}
                            <JournalEvidence
                                slug={slug}
                                navigate={navigate}
                                result={result}
                                sliceIndex={i}
                                count={m.count}
                                omitted={m.omitted}
                                journals={m.journals}
                            />
                        </>
                    )}
                </div>
            ))}
            <CardActions result={result} />
            <small className="ba-note">Books · As of {new Date(result.as_of).toLocaleString()}</small>
        </section>
    );
}

function ComparisonCard({ result }: { result: ComparisonMetric }) {
    const source = useContext(InteractionContext)?.source;
    if (!source) return null;
    const { slug, navigate } = source;
    const value = (amount: string) => formatMoney(amount, result.currency);
    const signedDelta = (amount: string) => (amount.startsWith('-') ? value(amount) : `+${value(amount)}`);
    return (
        <section className="ba-card ba-metric ba-comparison">
            <h3>
                <ArrowLeftRight size={18} />
                {metricTitle(result)}
            </h3>
            <p className="ba-note">Period comparison · {result.currency}</p>
            {result.metrics.map((m, i) => (
                <div key={m.from} className="mb-2">
                    <div className="flex flex-wrap items-center justify-between gap-x-3">
                        <p className="my-1 text-lg font-semibold tabular-nums">
                            {signedDelta(m.delta)}{' '}
                            {m.percent !== null && (
                                <span className="text-xs font-normal">
                                    ({m.percent.startsWith('-') ? m.percent : `+${m.percent}`}%)
                                </span>
                            )}
                        </p>
                        {result.metrics.length > 1 && (
                            <span className="flex items-center gap-1.5">
                                <Link className="ba-card-btn" href={sourcePath(slug, result, i)} onClick={navigate}>
                                    Open source
                                </Link>
                                <Link
                                    className="ba-card-btn"
                                    href={sourcePath(slug, result, i, undefined, 'prior')}
                                    onClick={navigate}
                                >
                                    Prior source
                                </Link>
                            </span>
                        )}
                    </div>
                    <dl>
                        <div>
                            <dt>
                                Current ({m.from}
                                {m.to !== m.from ? ` – ${m.to}` : ''})
                            </dt>
                            <dd>{value(m.current.net)}</dd>
                        </div>
                        <div>
                            <dt>
                                Prior ({m.prior_from}
                                {m.prior_to !== m.prior_from ? ` – ${m.prior_to}` : ''})
                            </dt>
                            <dd>{value(m.previous.net)}</dd>
                        </div>
                        {'debit_delta' in m && (
                            <>
                                <div>
                                    <dt>Debit change</dt>
                                    <dd>{signedDelta(m.debit_delta)}</dd>
                                </div>
                                <div>
                                    <dt>Credit change</dt>
                                    <dd>{signedDelta(m.credit_delta)}</dd>
                                </div>
                            </>
                        )}
                        {'revenue_delta' in m && (
                            <>
                                <div>
                                    <dt>Revenue change</dt>
                                    <dd>{signedDelta(m.revenue_delta)}</dd>
                                </div>
                                {m.cost_of_revenue_delta && notZero(m.cost_of_revenue_delta) && (
                                    <div>
                                        <dt>Cost of revenue change</dt>
                                        <dd>{signedDelta(m.cost_of_revenue_delta)}</dd>
                                    </div>
                                )}
                                <div>
                                    <dt>Expenses change</dt>
                                    <dd>{signedDelta(m.expenses_delta)}</dd>
                                </div>
                                {m.net_other_income_delta && notZero(m.net_other_income_delta) && (
                                    <div>
                                        <dt>Net other income change</dt>
                                        <dd>{signedDelta(m.net_other_income_delta)}</dd>
                                    </div>
                                )}
                            </>
                        )}
                    </dl>
                    <JournalEvidence
                        slug={slug}
                        navigate={navigate}
                        result={result}
                        sliceIndex={i}
                        count={m.count}
                        omitted={m.omitted}
                        journals={m.journals}
                    />
                </div>
            ))}
            <CardActions result={result} />
            <small className="ba-note">Books · As of {new Date(result.as_of).toLocaleString()}</small>
        </section>
    );
}

function BreakdownCard({ result }: { result: BreakdownMetric }) {
    const source = useContext(InteractionContext)?.source;
    if (!source) return null;
    const { slug, navigate } = source;
    const value = (amount: string) => formatMoney(amount, result.currency);
    return (
        <section className="ba-card ba-metric ba-breakdown">
            <h3>
                <PieChart size={18} />
                {metricTitle(result)}
            </h3>
            <p className="ba-note">Breakdown · {result.currency}</p>
            {result.metrics.map((m, i) => (
                <div key={m.from} className="mb-2">
                    <div className="flex flex-wrap items-center justify-between gap-x-3">
                        <span>
                            {m.from}
                            {m.to !== m.from && ` – ${m.to}`}
                        </span>
                        {result.metrics.length > 1 && (
                            <Link className="ba-card-btn" href={sourcePath(slug, result, i)} onClick={navigate}>
                                Open source
                            </Link>
                        )}
                    </div>
                    {m.count === 0 ? (
                        <p className="ba-note">No matching journals.</p>
                    ) : (
                        <>
                            <p className="my-1 text-lg font-semibold tabular-nums">
                                {value(m.total)} <span className="text-xs font-normal">Total</span>
                            </p>
                            <dl>
                                {m.contributors.map((c) => (
                                    <div key={c.id}>
                                        <dt>
                                            <bdi>{c.label}</bdi>
                                            {c.detail && <small className="block">{c.detail}</small>}
                                        </dt>
                                        <dd>{value(c.amount)}</dd>
                                    </div>
                                ))}
                                {m.remainder_count > 0 && (
                                    <div>
                                        <dt>Remainder ({m.remainder_count} more)</dt>
                                        <dd>{value(m.remainder)}</dd>
                                    </div>
                                )}
                            </dl>
                            <JournalEvidence
                                slug={slug}
                                navigate={navigate}
                                result={result}
                                sliceIndex={i}
                                count={m.count}
                                omitted={m.omitted}
                                journals={m.journals}
                            />
                        </>
                    )}
                </div>
            ))}
            <CardActions result={result} />
            <small className="ba-note">Books · As of {new Date(result.as_of).toLocaleString()}</small>
        </section>
    );
}

function RankingCard({ result }: { result: RankingMetric }) {
    const source = useContext(InteractionContext)?.source;
    if (!source) return null;
    const { slug, navigate } = source;
    const value = (amount: string) => formatMoney(amount, result.currency);
    return (
        <section className="ba-card ba-metric ba-ranking">
            <h3>
                <Trophy size={18} />
                {metricTitle(result)}
            </h3>
            <p className="ba-note">Posted · {result.currency}</p>
            {result.metrics.map((m, i) => (
                <div key={m.from} className="mb-2">
                    <div className="flex flex-wrap items-center justify-between gap-x-3">
                        <span>
                            {m.from}
                            {m.to !== m.from && ` – ${m.to}`}
                        </span>
                        <span className="flex items-center gap-2">
                            {m.tied && <small className="font-medium">Tied · {m.count} entries</small>}
                            {result.metrics.length > 1 && (
                                <Link className="ba-card-btn" href={sourcePath(slug, result, i)} onClick={navigate}>
                                    Open source
                                </Link>
                            )}
                        </span>
                    </div>
                    {m.count === 0 ? (
                        <p className="ba-note">No matching journals.</p>
                    ) : (
                        <>
                            <p className="my-1 text-lg font-semibold tabular-nums">{value(m.amount)}</p>
                            <dl>
                                {m.entries.map((e) => (
                                    <div key={e.id}>
                                        <dt>
                                            <strong>{e.number}</strong> · {e.date}
                                            {e.description && <small className="block">{e.description}</small>}
                                        </dt>
                                        <dd>{value(e.amount)}</dd>
                                    </div>
                                ))}
                            </dl>
                            <JournalEvidence
                                slug={slug}
                                navigate={navigate}
                                result={result}
                                sliceIndex={i}
                                count={m.count}
                                omitted={m.omitted}
                                journals={m.journals}
                            />
                        </>
                    )}
                </div>
            ))}
            <CardActions result={result} />
            <small className="ba-note">Books · As of {new Date(result.as_of).toLocaleString()}</small>
        </section>
    );
}

function ExceptionsCard({ report }: { report: ExceptionReport }) {
    const interaction = useContext(InteractionContext);
    const slug = interaction?.source?.slug ?? 'default';
    return (
        <section className="ba-card" aria-label={report.title}>
            <div className="ba-card-head">
                <AlertTriangle className="h-3.5 w-3.5 text-amber-600 dark:text-amber-400" />
                <span>{report.title}</span>
                <span className="ml-auto rounded-full bg-amber-100 px-2 py-0.5 text-[11px] font-semibold text-amber-800 dark:bg-amber-900/40 dark:text-amber-200">
                    {report.total_count} total
                </span>
            </div>
            {report.truncated && <p className="ba-note">Showing top 25 items of {report.total_count} on server.</p>}
            {report.groups.length === 0 ? (
                <p className="ba-note">No open exceptions in this category.</p>
            ) : (
                <div className="flex flex-col gap-2">
                    {report.groups.map((group) => (
                        <div
                            key={group.source_id}
                            className="rounded-lg border border-slate-200/80 bg-slate-50/70 p-2 dark:border-slate-700/70 dark:bg-slate-800/40"
                        >
                            <div className="mb-1 flex flex-wrap items-center justify-between gap-2 text-xs">
                                <span className="font-mono text-[11px] text-slate-600 dark:text-slate-300">
                                    Source {group.source_id.slice(0, 8)} · {group.item_count} item
                                    {group.item_count === 1 ? '' : 's'}
                                </span>
                                <Link
                                    href={workspacePath(
                                        slug,
                                        group.review_path === '/review'
                                            ? `/review?proposal_id=${encodeURIComponent(group.source_id)}`
                                            : group.review_path,
                                    )}
                                    className="font-semibold text-[var(--color-app-header-teal)] hover:underline"
                                >
                                    Review →
                                </Link>
                            </div>
                            <ul className="flex flex-col gap-1">
                                {group.items.slice(0, 5).map((item) => (
                                    <li key={item.id} className="text-xs text-slate-700 dark:text-slate-200">
                                        <span className="font-medium">{item.label}</span>
                                        <span className="ml-1.5 text-[11px] text-slate-500 dark:text-slate-400">
                                            {item.detail}
                                            {item.date ? ` · ${item.date}` : ''}
                                            {item.amount ? ` · ${item.amount}` : ''}
                                        </span>
                                    </li>
                                ))}
                            </ul>
                        </div>
                    ))}
                </div>
            )}
        </section>
    );
}

/** The records that a query is limited to: the names that the server sent, and how many more there are. */
function chosen(kind: string, count = 0, names: string[] = []) {
    if (!names.length) return count && `${count} chosen ${kind}${count === 1 ? '' : 's'}`;
    const more = count - names.length;
    return `${kind}${count === 1 ? '' : 's'} ${names.join(', ')}${more > 0 ? ` and ${more} more` : ''}`;
}

function appliedFilters(result: QueryResult) {
    const named = (labels: Record<string, string>, types: string[] = []) =>
        types.map((type) => labels[type] ?? type.replaceAll('_', ' ')).join(', ');
    const accountTypes = named(ACCOUNT_TYPE_LABELS, result.account_types);
    const transactionTypes = named(TYPE_LABELS, result.transaction_types);
    return [
        accountTypes && `account type ${accountTypes}`,
        transactionTypes && `transaction type ${transactionTypes}`,
        chosen('account', result.account_filter_count, result.account_names),
        chosen('dimension', result.dimension_filter_count, result.dimension_names),
    ]
        .filter(Boolean)
        .join(' · ');
}

function QueryResultCard({ result }: { result: QueryResult }) {
    const navigate = useContext(InteractionContext)?.source?.navigate;
    const filters = appliedFilters(result);
    const isMonetary = result.measure !== 'line_count' && result.measure !== 'journal_count';
    const formatValue = (value: string) =>
        isMonetary && result.currency_mode === 'functional' ? formatMoney(value, result.functional_currency) : value;
    return (
        <section className="ba-card" aria-label={`Exploratory query: ${result.measure_label}`}>
            <div className="ba-card-head">
                <ReceiptText className="h-3.5 w-3.5 text-slate-600 dark:text-slate-300" />
                <span>{result.measure_label}</span>
                <span className="ml-auto rounded-full bg-amber-100 px-2 py-0.5 text-[11px] font-semibold text-amber-900 dark:bg-amber-900/40 dark:text-amber-200">
                    Exploratory · Read-only
                </span>
            </div>
            <p className="ba-note">
                Posted only · {result.from} to {result.to} ·{' '}
                {result.currency_mode === 'functional'
                    ? `Functional (${result.functional_currency})`
                    : 'Original currency'}
                {result.exclude_reversals ? ' · Reversals excluded' : ' · Includes reversals'} · {result.duration_ms}ms
            </p>
            {filters && <p className="ba-note">Filters: {filters}</p>}
            <div className="flex flex-wrap gap-3 rounded-lg border border-slate-200/80 bg-slate-50/70 px-2.5 py-1.5 text-xs dark:border-slate-700/70 dark:bg-slate-800/40">
                <span>
                    <strong>{result.total_matching_lines}</strong> line{result.total_matching_lines === 1 ? '' : 's'}
                </span>
                <span>
                    <strong>{result.total_matching_journals}</strong> journal
                    {result.total_matching_journals === 1 ? '' : 's'}
                </span>
                {result.scope_total_debit && (
                    <span>
                        Dr <strong>{formatMoney(result.scope_total_debit, result.functional_currency)}</strong>
                    </span>
                )}
                {result.scope_total_credit && (
                    <span>
                        Cr <strong>{formatMoney(result.scope_total_credit, result.functional_currency)}</strong>
                    </span>
                )}
            </div>
            {(result.rows_truncated || result.bytes_truncated) && (
                <p className="ba-note">
                    Showing {result.returned_rows} row{result.returned_rows === 1 ? '' : 's'} (truncated) — scope totals
                    above reflect all {result.total_matching_lines} matching lines across{' '}
                    {result.total_matching_journals} distinct journals.
                </p>
            )}
            {result.kind === 'empty' || result.rows.length === 0 ? (
                <p className="ba-note">No posted ledger lines matched this query scope.</p>
            ) : (
                <div className="overflow-x-auto">
                    <table className="w-full border-collapse text-left text-xs">
                        <thead>
                            <tr className="border-b border-slate-200 text-[11px] text-slate-500 dark:border-slate-700 dark:text-slate-400">
                                {result.group_by.length > 0 ? (
                                    result.group_by.map((dim) => (
                                        <th key={dim} className="py-1 pr-2 font-medium capitalize">
                                            {dim.replace('_', ' ')}
                                        </th>
                                    ))
                                ) : (
                                    <th className="py-1 pr-2 font-medium">Scope</th>
                                )}
                                <th className="py-1 pr-2 text-right font-medium">{result.measure_label}</th>
                                <th className="py-1 text-right font-medium">Lines / Jrnls</th>
                            </tr>
                        </thead>
                        <tbody>
                            {result.rows.map((row, index) => (
                                <tr
                                    key={`${row.group_keys.join('|')}-${index}`}
                                    className="border-b border-slate-100 last:border-b-0 dark:border-slate-800"
                                >
                                    {row.group_labels.length > 0 ? (
                                        row.group_labels.map((label, i) => (
                                            <td key={i} className="py-1 pr-2 text-slate-800 dark:text-slate-200">
                                                {label}
                                            </td>
                                        ))
                                    ) : (
                                        <td className="py-1 pr-2 text-slate-800 dark:text-slate-200">
                                            {filters ? 'Total' : 'All posted'}
                                        </td>
                                    )}
                                    <td className="py-1 pr-2 text-right font-mono font-semibold text-slate-900 dark:text-slate-100">
                                        {formatValue(row.measure_value)}
                                    </td>
                                    <td className="py-1 text-right font-mono text-[11px] text-slate-500 dark:text-slate-400">
                                        {row.line_count} / {row.journal_count}
                                    </td>
                                </tr>
                            ))}
                        </tbody>
                    </table>
                </div>
            )}
            {result.source_refs.length > 0 && (
                <div className="flex flex-wrap items-center gap-1.5 pt-1 text-[11px]">
                    <span className="text-slate-500 dark:text-slate-400">Sources:</span>
                    {result.source_refs.map((ref) => (
                        <Link
                            key={ref.id}
                            href={ref.href}
                            onClick={navigate}
                            className="rounded border border-slate-200 bg-white px-1.5 py-0.5 font-mono text-[11px] text-[var(--color-app-header-teal)] hover:underline dark:border-slate-700 dark:bg-slate-900"
                        >
                            {ref.entry_number}
                        </Link>
                    ))}
                </div>
            )}
        </section>
    );
}

interface DraftCardState {
    receipt: DraftJournalReceipt | null;
    discardPreview: DraftJournalDiscardPreview | null;
    discardReceipt: DraftJournalReceipt | null;
}

const draftCardStates = new Map<string, DraftCardState>();

function ApprovalPreviewCard({ preview }: { preview: DraftJournalPreview }) {
    const source = useContext(InteractionContext)?.source;
    const navigate = source?.navigate;
    const slug = source?.slug;
    const stateKey = `${slug ?? ''}:${preview.review?.review_id ?? preview.binding_hash}`;
    const saved = draftCardStates.get(stateKey);
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const [receipt, setReceipt] = useState<DraftJournalReceipt | null>(saved?.receipt ?? null);
    const [discardPreview, setDiscardPreview] = useState<DraftJournalDiscardPreview | null>(
        saved?.discardPreview ?? null,
    );
    const [discardReceipt, setDiscardReceipt] = useState<DraftJournalReceipt | null>(saved?.discardReceipt ?? null);

    function persistState(next: DraftCardState) {
        draftCardStates.set(stateKey, next);
        setReceipt(next.receipt);
        setDiscardPreview(next.discardPreview);
        setDiscardReceipt(next.discardReceipt);
    }

    const canApproveCreate = Boolean(preview.writes_enabled && preview.review && slug && !receipt);

    async function handleApproveCreate() {
        if (!slug || !preview.review || busy) return;
        setBusy(true);
        setError(null);
        const result = await approveDraftJournalPreview(slug, preview.review.review_id, preview.review.nonce);
        setBusy(false);
        if (result.error) {
            setError(result.error);
            return;
        }
        if (result.receipt) {
            persistState({ receipt: result.receipt, discardPreview: null, discardReceipt: null });
        }
    }

    async function handleRequestDiscardPreview() {
        if (!slug || !receipt || busy) return;
        setBusy(true);
        setError(null);
        const result = await previewDiscardDraftJournal(slug, receipt.receipt_id);
        setBusy(false);
        if (result.error) {
            setError(result.error);
            return;
        }
        if (result.preview) {
            persistState({ receipt, discardPreview: result.preview, discardReceipt });
        }
    }

    async function handleConfirmDiscard() {
        if (!slug || !discardPreview?.review || busy) return;
        setBusy(true);
        setError(null);
        const result = await approveDiscardDraftJournal(
            slug,
            discardPreview.review.review_id,
            discardPreview.review.nonce,
        );
        setBusy(false);
        if (result.error) {
            setError(result.error);
            return;
        }
        if (result.receipt) {
            persistState({ receipt, discardPreview: null, discardReceipt: result.receipt });
            if (
                typeof window !== 'undefined' &&
                receipt &&
                window.location.pathname === workspacePath(slug, `/transactions/${receipt.journal_id}`)
            ) {
                router.visit(workspacePath(slug, '/transactions'), { replace: true });
            }
        }
    }

    const badge = discardReceipt
        ? `Draft discarded · ${formatMoney(discardReceipt.posted_impact, discardReceipt.currency)} posted impact`
        : receipt
          ? `Draft created · ${receipt.entry_number}`
          : preview.writes_enabled
            ? 'Approval required · Draft only'
            : 'Preview only · Writes disabled';

    return (
        <section className="ba-card" aria-label={`Draft journal preview: ${preview.description}`}>
            <div className="ba-card-head">
                <ReceiptText className="h-3.5 w-3.5 text-slate-600 dark:text-slate-300" />
                <span>Draft Journal Preview</span>
                <span className="ml-auto rounded-full bg-amber-100 px-2 py-0.5 text-[11px] font-semibold text-amber-900 dark:bg-amber-900/40 dark:text-amber-200">
                    {badge}
                </span>
            </div>
            <p className="ba-note">
                {preview.entry_date} · {preview.description} · Posted impact:{' '}
                <strong>{formatMoney(preview.posted_impact, preview.currency)}</strong>
            </p>
            <div className="overflow-x-auto">
                <table className="w-full border-collapse text-left text-xs">
                    <thead>
                        <tr className="border-b border-slate-200 text-[11px] text-slate-500 dark:border-slate-700 dark:text-slate-400">
                            <th className="py-1 pr-2 font-medium">Account</th>
                            <th className="py-1 pr-2 text-right font-medium">Debit</th>
                            <th className="py-1 text-right font-medium">Credit</th>
                        </tr>
                    </thead>
                    <tbody>
                        {preview.lines.map((line, idx) => (
                            <tr
                                key={`${line.account_id}-${idx}`}
                                className="border-b border-slate-100 last:border-b-0 dark:border-slate-800"
                            >
                                <td className="py-1 pr-2">
                                    <Link
                                        href={line.href}
                                        onClick={navigate}
                                        className="font-medium text-[var(--color-app-header-teal)] hover:underline"
                                    >
                                        {line.account_number} · {line.account_name}
                                    </Link>
                                    {line.memo && (
                                        <span className="block text-[11px] text-slate-500 dark:text-slate-400">
                                            {line.memo}
                                        </span>
                                    )}
                                </td>
                                <td className="py-1 pr-2 text-right font-mono text-slate-900 dark:text-slate-100">
                                    {line.debit !== '0.00' ? formatMoney(line.debit, preview.currency) : '—'}
                                </td>
                                <td className="py-1 text-right font-mono text-slate-900 dark:text-slate-100">
                                    {line.credit !== '0.00' ? formatMoney(line.credit, preview.currency) : '—'}
                                </td>
                            </tr>
                        ))}
                    </tbody>
                    <tfoot>
                        <tr className="border-t border-slate-200 font-semibold dark:border-slate-700">
                            <td className="py-1 pr-2">Balanced total</td>
                            <td className="py-1 pr-2 text-right font-mono">
                                {formatMoney(preview.total_debit, preview.currency)}
                            </td>
                            <td className="py-1 text-right font-mono">
                                {formatMoney(preview.total_credit, preview.currency)}
                            </td>
                        </tr>
                    </tfoot>
                </table>
            </div>
            <p className="ba-note">
                Reversibility: {preview.reversibility.summary} · Binding{' '}
                <code className="font-mono text-[11px]">{preview.binding_hash.slice(0, 12)}</code>
            </p>
            {error && (
                <p className="ba-note text-rose-700 dark:text-rose-300" role="alert">
                    {error}
                </p>
            )}
            {discardReceipt ? (
                <p className="ba-note">
                    Discarded draft <strong>{discardReceipt.entry_number}</strong> · Posted impact:{' '}
                    <strong>{formatMoney(discardReceipt.posted_impact, discardReceipt.currency)}</strong> · Receipt{' '}
                    <code className="font-mono text-[11px]">{discardReceipt.receipt_id.slice(0, 12)}</code>
                </p>
            ) : receipt ? (
                <div className="space-y-1.5 pt-1">
                    <p className="ba-note">
                        Created draft{' '}
                        <Link
                            href={receipt.href}
                            onClick={navigate}
                            className="font-medium text-[var(--color-app-header-teal)] hover:underline"
                        >
                            {receipt.entry_number}
                        </Link>{' '}
                        · Posted impact: <strong>{formatMoney(receipt.posted_impact, receipt.currency)}</strong> ·
                        Receipt <code className="font-mono text-[11px]">{receipt.receipt_id.slice(0, 12)}</code>
                    </p>
                    {discardPreview?.review ? (
                        <div className="flex flex-wrap items-center gap-2">
                            <button
                                type="button"
                                className="ba-card-btn"
                                disabled={busy}
                                onClick={handleConfirmDiscard}
                            >
                                {busy ? 'Discarding…' : `Confirm discard ${discardPreview.entry_number}`}
                            </button>
                            <button
                                type="button"
                                className="ba-card-btn"
                                disabled={busy}
                                onClick={() => persistState({ receipt, discardPreview: null, discardReceipt })}
                            >
                                Keep draft
                            </button>
                        </div>
                    ) : (
                        <div className="flex flex-wrap items-center gap-2">
                            <button
                                type="button"
                                className="ba-card-btn"
                                disabled={busy || !receipt.can_discard}
                                onClick={handleRequestDiscardPreview}
                            >
                                {busy ? 'Checking draft…' : 'Discard unchanged draft'}
                            </button>
                        </div>
                    )}
                </div>
            ) : (
                <div className="flex flex-wrap items-center gap-2 pt-1">
                    {canApproveCreate ? (
                        <button type="button" className="ba-card-btn" disabled={busy} onClick={handleApproveCreate}>
                            {busy ? 'Creating draft…' : 'Approve & create draft'}
                        </button>
                    ) : (
                        <>
                            <button type="button" className="ba-card-btn" disabled>
                                Approve &amp; create draft (writes disabled)
                            </button>
                            <span className="text-[11px] text-slate-500 dark:text-slate-400">
                                Separate write authorization is required before Books will persist drafts.
                            </span>
                        </>
                    )}
                </div>
            )}
        </section>
    );
}

const { registry } = defineRegistry(catalog, {
    components: {
        Metric: ({ props }) => <MetricCard {...props} />,
        Comparison: ({ props }) => <ComparisonCard {...props} />,
        Breakdown: ({ props }) => <BreakdownCard {...props} />,
        Ranking: ({ props }) => <RankingCard {...props} />,
        Exceptions: ({ props }) => <ExceptionsCard {...props} />,
        QueryResult: ({ props }) => <QueryResultCard {...props} />,
        ApprovalPreview: ({ props }) => <ApprovalPreviewCard {...props} />,
        Financial: ({ props }) => <Financial {...props} />,
        Choice: ({ props }) => <Choice {...props} />,
        Approval: ApprovalCard,
    },
});

export type RenderableCard =
    | Card
    | { type: 'Approval' }
    | { type: 'Metric'; result: StandardMetric }
    | { type: 'Comparison'; result: ComparisonMetric }
    | { type: 'Breakdown'; result: BreakdownMetric }
    | { type: 'Ranking'; result: RankingMetric }
    | { type: 'Exceptions'; report: ExceptionReport }
    | { type: 'QueryResult'; result: QueryResult }
    | { type: 'ApprovalPreview'; preview: DraftJournalPreview };

export function BooksCard({ card, ...interaction }: Interaction & { card: RenderableCard }) {
    const { type, ...values } = card;
    const props = type === 'Approval' ? {} : values;
    return (
        <InteractionContext.Provider value={interaction}>
            <JSONUIProvider registry={registry}>
                <Renderer registry={registry} spec={{ root: 'card', elements: { card: { type, props } } }} />
            </JSONUIProvider>
        </InteractionContext.Provider>
    );
}

const stepStatusLabel: Record<WorkflowStepStatus, string> = {
    pending: 'Pending',
    running: 'Running',
    done: 'Done',
    failed: 'Failed',
    cancelled: 'Cancelled',
    skipped: 'Skipped',
};

const workflowStatusLabel: Record<WorkflowSummary['status'], string> = {
    pending: 'Ready',
    running: 'Running',
    completed: 'Completed',
    failed: 'Stopped',
    cancelled: 'Cancelled',
};

export function WorkflowChecklist({
    workflow,
    cancelling,
    onStart,
    onCancel,
}: {
    workflow: WorkflowSummary;
    cancelling?: boolean;
    onStart?: () => void;
    onCancel?: () => void;
}) {
    return (
        <section className="ba-card ba-workflow" aria-label="Workflow plan">
            <header className="flex items-center justify-between gap-2">
                <span className="flex items-center gap-2">
                    <ListChecks size={15} aria-hidden />
                    <strong>
                        Plan · {workflow.steps.length} {workflow.steps.length === 1 ? 'step' : 'steps'}
                    </strong>
                </span>
                <span className={`ba-task-badge ba-wf-status ba-wf-${workflow.status}`}>
                    {cancelling ? 'Cancelling…' : workflowStatusLabel[workflow.status]}
                </span>
            </header>
            <ol className="ba-workflow-steps">
                {workflow.steps.map((step) => (
                    <li key={step.index} className="ba-workflow-step" data-step-status={step.status}>
                        <div className="min-w-0 flex-1">
                            <strong>
                                {step.index + 1}. {step.label}
                            </strong>
                            {(step.detail || step.reason) && (
                                <small className="block">{step.reason ?? step.detail}</small>
                            )}
                        </div>
                        <div className="flex shrink-0 items-center gap-2">
                            {step.elapsed_ms !== undefined && (
                                <small className="tabular-nums">{step.elapsed_ms} ms</small>
                            )}
                            <span className={`ba-task-badge ba-wf-status ba-wf-${step.status}`}>
                                {stepStatusLabel[step.status]}
                            </span>
                        </div>
                    </li>
                ))}
            </ol>
            {(workflow.status === 'pending' || workflow.status === 'running') && (
                <div className="ba-card-actions" role="group" aria-label="Plan actions">
                    {workflow.status === 'pending' && onStart && (
                        <button type="button" className="ba-card-btn ba-primary" onClick={onStart}>
                            Run plan
                        </button>
                    )}
                    {onCancel && (
                        <button type="button" className="ba-card-btn" disabled={cancelling} onClick={onCancel}>
                            {cancelling ? 'Cancelling…' : 'Cancel'}
                        </button>
                    )}
                </div>
            )}
        </section>
    );
}

export function RememberCard({
    proposal,
    saving,
    onApprove,
    onDismiss,
}: {
    proposal: MemoryProposal;
    saving?: boolean;
    onApprove: () => void;
    onDismiss: () => void;
}) {
    return (
        <section className="ba-card ba-remember" aria-label="Remember this?">
            <header className="flex items-center justify-between gap-2">
                <div className="flex min-w-0 items-center gap-1.5">
                    <BookmarkPlus size={14} className="shrink-0" />
                    <strong className="truncate">Remember this?</strong>
                </div>
                <span className="ba-task-badge">{proposal.kind}</span>
            </header>
            <dl className="ba-remember-fields">
                <div>
                    <dt>Key</dt>
                    <dd>
                        <code>{proposal.key}</code>
                    </dd>
                </div>
                <div>
                    <dt>Value</dt>
                    <dd>{proposal.value}</dd>
                </div>
            </dl>
            <small className="block opacity-75">
                Saved only if you approve. User preferences never override verified Books numbers.
            </small>
            <div className="ba-card-actions" role="group" aria-label="Memory approval actions">
                <button type="button" className="ba-card-btn ba-primary" disabled={saving} onClick={onApprove}>
                    {saving ? 'Saving…' : 'Save memory'}
                </button>
                <button type="button" className="ba-card-btn" disabled={saving} onClick={onDismiss}>
                    Dismiss
                </button>
            </div>
        </section>
    );
}
