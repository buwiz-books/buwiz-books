import { z } from 'zod';
import { workspacePath } from '@/types/books';
import { periodLabel } from '@/lib/businessYear';
import { getJsonHeaders } from '@/lib/csrf';
import { extractErrorMessage } from '@/lib/errorMessage';
import { aiRefusal, aiSetup, refusal as refusalOf } from './api';
import { appliedValues, maxActions, type AppliedView, type GuidedAction, type GuidedDraft, type Tag } from './tokens';
import { evidenceKind, fittingEntries, type TmpOperation } from './operations';

const account = 'ledger.account_activity';
const category = 'accounts.category_activity';
const profitAndLoss = 'reports.profit_and_loss';
const largestExpense = 'ledger.largest_expense';
const largestJournal = 'ledger.largest_journal';
const compare = 'analysis.compare';
const breakdown = 'analysis.breakdown';
const codemodeQuery = 'codemode.query';
const operation = z.enum([
    account,
    category,
    profitAndLoss,
    largestExpense,
    largestJournal,
    compare,
    breakdown,
    codemodeQuery,
]);
const targetOperation = z.enum([account, category, profitAndLoss]);
const release = z
    .strictObject({
        id: z.string().min(1),
        metric_version: z.literal(1),
        effect: z.literal('read_only'),
        evidence: z.array(evidenceKind),
        pilot: z.boolean(),
    })
    .refine((r) => r.evidence.includes('parity_test') && (r.pilot || r.evidence.includes('human_review')));
const catalog = z.strictObject({ version: z.literal(2), operations: z.array(z.unknown()).max(20) });

export function runnableOperations(payload: unknown, listed: TmpOperation[]) {
    const parsed = catalog.safeParse(payload);
    if (!parsed.success) return [];
    const operations = fittingEntries(parsed.data.operations, release);
    if (new Set(operations.map((o) => o.id)).size !== operations.length) return [];
    return operations
        .filter(
            (r) =>
                operation.safeParse(r.id).success &&
                listed.some(
                    (p) =>
                        p.id === r.id &&
                        p.metric_version === r.metric_version &&
                        p.effect === 'read_only' &&
                        p.risk === 'low' &&
                        !p.requires_approval,
                ),
        )
        .map((r) => r.id);
}

const amount = z.string().regex(/^-?\d{1,48}(?:\.\d{1,8})?$/);
const journal = z.strictObject({ id: z.uuid(), number: z.string().min(1).nullable(), date: z.iso.date() });
const recordSchema = z.strictObject({ id: z.uuid(), label: z.string().min(1), detail: z.string() });
const baseSlice = z.strictObject({
    from: z.iso.date(),
    to: z.iso.date(),
    count: z.int().nonnegative(),
    omitted: z.int().nonnegative(),
    journals: z.array(journal).max(10),
});
const slice = baseSlice.extend({ net: amount });
const balance = slice.extend({ debit: amount, credit: amount, opening: amount, closing: amount });
const pnlSlice = slice.extend({
    revenue: amount,
    cost_of_revenue: amount,
    gross_profit: amount,
    expenses: amount,
    operating_income: amount,
    other_income: amount,
    other_expenses: amount,
    net_other_income: amount,
});
const rankingEntry = z.strictObject({
    id: z.uuid(),
    number: z.string().min(1),
    date: z.iso.date(),
    transaction_type: z.string(),
    description: z.string(),
    account_types: z.array(z.string()),
    amount,
});
const rankingSlice = baseSlice.extend({
    amount,
    tied: z.boolean(),
    entries: z.array(rankingEntry).max(10),
});
const comparePeriodBase = z.strictObject({
    from: z.iso.date(),
    to: z.iso.date(),
    net: amount,
    count: z.int().nonnegative(),
});
const compareAccountPeriod = comparePeriodBase.extend({
    debit: amount,
    credit: amount,
    opening: amount,
    closing: amount,
});
const comparePnlPeriod = comparePeriodBase.extend({
    revenue: amount,
    expenses: amount,
});
const compareSlice = z.union([
    baseSlice.extend({
        prior_from: z.iso.date(),
        prior_to: z.iso.date(),
        current: compareAccountPeriod,
        previous: compareAccountPeriod,
        delta: amount,
        debit_delta: amount,
        credit_delta: amount,
        percent: amount.nullable(),
        current_count: z.int().nonnegative(),
        previous_count: z.int().nonnegative(),
    }),
    baseSlice.extend({
        prior_from: z.iso.date(),
        prior_to: z.iso.date(),
        current: comparePnlPeriod,
        previous: comparePnlPeriod,
        delta: amount,
        revenue_delta: amount,
        cost_of_revenue_delta: amount.optional(),
        expenses_delta: amount,
        net_other_income_delta: amount.optional(),
        percent: amount.nullable(),
        current_count: z.int().nonnegative(),
        previous_count: z.int().nonnegative(),
    }),
    baseSlice.extend({
        prior_from: z.iso.date(),
        prior_to: z.iso.date(),
        current: comparePeriodBase,
        previous: comparePeriodBase,
        delta: amount,
        percent: amount.nullable(),
        current_count: z.int().nonnegative(),
        previous_count: z.int().nonnegative(),
    }),
]);
const contributor = z.strictObject({
    id: z.uuid(),
    label: z.string().min(1),
    detail: z.string(),
    amount,
    count: z.int().nonnegative(),
});
const breakdownSlice = baseSlice.extend({
    total: amount,
    contributors: z.array(contributor).max(10),
    remainder: amount,
    remainder_count: z.int().nonnegative(),
});
const accountFilter = z.strictObject({ status: z.enum(['posted', 'draft']) });
const postedFilter = z.strictObject({ status: z.literal('posted') });
const categoryFilter = z.strictObject({ include_children: z.boolean() });
const scopeFilter = z.union([accountFilter, categoryFilter]);
const base = z.strictObject({
    kind: z.enum(['result', 'empty']),
    scope: z.uuid(),
    as_of: z.iso.datetime(),
    currency: z.string().regex(/^[A-Z]{3}$/),
    metric_version: z.literal(1),
});
const baseWithRecord = base.extend({ record: recordSchema });

export const metric = z
    .discriminatedUnion('operation', [
        baseWithRecord.extend({
            operation: z.literal(account),
            filter: accountFilter,
            metrics: z.array(balance).min(1).max(4),
        }),
        baseWithRecord.extend({
            operation: z.literal(category),
            filter: categoryFilter,
            metrics: z.array(slice).min(1).max(4),
        }),
        base.extend({
            operation: z.literal(profitAndLoss),
            filter: postedFilter,
            metrics: z.array(pnlSlice).min(1).max(4),
        }),
        base.extend({
            operation: z.literal(largestExpense),
            filter: postedFilter,
            metrics: z.array(rankingSlice).min(1).max(4),
        }),
        base.extend({
            operation: z.literal(largestJournal),
            filter: postedFilter,
            metrics: z.array(rankingSlice).min(1).max(4),
        }),
        base.extend({
            operation: z.literal(compare),
            target_operation: targetOperation,
            record: recordSchema.optional(),
            filter: scopeFilter,
            metrics: z.array(compareSlice).min(1).max(4),
        }),
        base.extend({
            operation: z.literal(breakdown),
            target_operation: targetOperation,
            record: recordSchema.optional(),
            filter: scopeFilter,
            metrics: z.array(breakdownSlice).min(1).max(4),
        }),
    ])
    .refine((r) => {
        const refs = r.metrics.flatMap((m) => m.journals);
        const uniqueRefs =
            r.operation === compare
                ? r.metrics.every((m) => new Set(m.journals.map((j) => j.id)).size === m.journals.length)
                : new Set(refs.map((j) => j.id)).size === refs.length;
        return (
            refs.length <= 10 &&
            uniqueRefs &&
            (r.kind === 'empty') === r.metrics.every((m) => m.count === 0) &&
            r.metrics.every((m) => {
                if (m.from > m.to || m.count !== m.omitted + m.journals.length) return false;
                if ('prior_from' in m) {
                    return (
                        m.prior_from <= m.prior_to &&
                        m.journals.every(
                            (j) =>
                                (m.from <= j.date && j.date <= m.to) ||
                                (m.prior_from <= j.date && j.date <= m.prior_to),
                        )
                    );
                }
                return m.journals.every((j) => m.from <= j.date && j.date <= m.to);
            })
        );
    });
export type Metric = z.infer<typeof metric>;
export type ComparisonMetric = Extract<Metric, { operation: typeof compare }>;
export type BreakdownMetric = Extract<Metric, { operation: typeof breakdown }>;
export type RankingMetric = Extract<Metric, { operation: typeof largestExpense | typeof largestJournal }>;
export type StandardMetric = Extract<Metric, { operation: typeof account | typeof category | typeof profitAndLoss }>;

export const queryPlanMeasure = z.enum([
    'net_income',
    'balance_change',
    'net_activity',
    'total_debit',
    'total_credit',
    'line_count',
    'journal_count',
]);
export type QueryPlanMeasure = z.infer<typeof queryPlanMeasure>;

export const queryPlanDimension = z.enum([
    'account',
    'account_type',
    'dimension',
    'location',
    'month',
    'transaction_type',
    'currency',
]);
export type QueryPlanDimension = z.infer<typeof queryPlanDimension>;

export const queryRowSchema = z.strictObject({
    group_keys: z.array(z.string()).max(2),
    group_labels: z.array(z.string()).max(2),
    measure_value: z.string(),
    total_debit: z.string(),
    total_credit: z.string(),
    net_activity: z.string(),
    line_count: z.int().nonnegative(),
    journal_count: z.int().nonnegative(),
});

export const querySourceRefSchema = z.strictObject({
    id: z.uuid(),
    entry_number: z.string().min(1),
    entry_date: z.string().regex(/^\d{4}-\d{2}-\d{2}$/),
    href: z.string().regex(/^\/w\/[a-z0-9-]+\/transactions\/[0-9a-f-]+$/i),
});

export const queryResultSchema = z.strictObject({
    kind: z.enum(['result', 'empty']),
    card: z.literal('query_result'),
    operation: z.literal(codemodeQuery),
    exploratory: z.literal(true),
    dataset: z.literal('posted_ledger_lines'),
    measure: queryPlanMeasure,
    measure_label: z.string().min(1),
    group_by: z.array(queryPlanDimension).max(2),
    currency_mode: z.enum(['functional', 'original']),
    functional_currency: z.string().regex(/^[A-Z]{3}$/),
    period_label: z.string().min(1),
    from: z.string().regex(/^\d{4}-\d{2}-\d{2}$/),
    to: z.string().regex(/^\d{4}-\d{2}-\d{2}$/),
    status_scope: z.literal('posted'),
    account_types: z.array(z.string()).optional(),
    transaction_types: z.array(z.string()).optional(),
    account_filter_count: z.int().nonnegative().optional(),
    account_names: z.array(z.string()).max(5).optional(),
    dimension_filter_count: z.int().nonnegative().optional(),
    dimension_names: z.array(z.string()).max(5).optional(),
    exclude_reversals: z.boolean(),
    as_of: z.string().min(1),
    duration_ms: z.int().nonnegative(),
    returned_rows: z.int().nonnegative(),
    rows: z.array(queryRowSchema).max(200),
    rows_truncated: z.boolean(),
    bytes_truncated: z.boolean(),
    total_matching_lines: z.int().nonnegative(),
    total_matching_journals: z.int().nonnegative(),
    scope_net_activity: z.string().nullable(),
    scope_total_debit: z.string().nullable(),
    scope_total_credit: z.string().nullable(),
    source_refs: z.array(querySourceRefSchema).max(10),
    scope: z.uuid().optional(),
});
export type QueryResult = z.infer<typeof queryResultSchema>;

export interface ExploratoryQueryInput {
    thread: string;
    turn: string;
    from: string;
    to: string;
    measure: QueryPlanMeasure;
    groupBy: QueryPlanDimension[];
    currencyMode?: 'functional' | 'original';
    excludeReversals?: boolean;
    limit?: number;
}

const refusal = z.strictObject({
    kind: z.enum(['denied', 'unavailable']),
    reason: z.string().optional(),
    words: z.array(z.string()).optional(),
});
const queryEnvelope = z.strictObject({
    version: z.literal(2),
    thread: z.uuid(),
    turn: z.uuid(),
    invocation: z.uuid(),
    elapsed_ms: z.int().nonnegative(),
    result: z.union([queryResultSchema, refusal]),
});

const connectionLost = 'Connection lost. Try again.';
const tooSlow = 'This took too long. Choose a shorter period.';
const stoppedAtLimit = (result?: { kind: string; reason?: string }) =>
    result?.kind === 'unavailable' && result.reason === 'too_slow';

export async function runExploratoryQuery(
    slug: string,
    input: ExploratoryQueryInput,
    signal: AbortSignal,
): Promise<{ queryResult?: QueryResult; elapsed?: number; error?: string }> {
    const response = await fetch(workspacePath(slug, '/assistant/messages'), {
        method: 'POST',
        headers: getJsonHeaders(),
        credentials: 'same-origin',
        signal,
        body: JSON.stringify({
            version: 2,
            thread: input.thread,
            turn: input.turn,
            message: {
                kind: 'operation',
                operation: codemodeQuery,
                metric_version: 1,
                fields: {
                    period: { mode: 'ranges', ranges: [{ from: input.from, to: input.to }] },
                    plan: {
                        dataset: 'posted_ledger_lines',
                        measure: input.measure,
                        group_by: input.groupBy,
                        filters: { exclude_reversals: input.excludeReversals ?? false },
                        currency_mode: input.currencyMode ?? 'functional',
                        order_by: 'measure_desc',
                        limit: input.limit ?? 50,
                    },
                },
            },
        }),
    }).catch(() => undefined);
    if (!response) return { error: connectionLost };
    const refused = refusalOf(response);
    if (refused) return { error: refused };
    const raw: unknown = await response.json().catch(() => undefined);
    if (response.status >= 500) return { error: 'Books is temporarily unavailable.' };
    if (response.status === 403) return { error: 'You do not have access to exploratory ledger queries.' };
    const parsed = queryEnvelope.safeParse(raw);
    if (!parsed.success || parsed.data.thread !== input.thread || parsed.data.turn !== input.turn) {
        return { error: 'Books could not verify this exploratory query.' };
    }
    const { result, elapsed_ms } = parsed.data;
    if (result.kind === 'denied') return { error: 'You do not have access to exploratory ledger queries.' };
    if (stoppedAtLimit(result)) return { error: tooSlow };
    if (result.kind === 'unavailable' || !('card' in result))
        return { error: 'Exploratory ledger queries are currently unavailable.' };
    return { queryResult: result, elapsed: elapsed_ms };
}

export function metricTitle(result: Metric) {
    if ('record' in result && result.record) return result.record.label;
    if (result.operation === profitAndLoss) return 'Profit & Loss';
    if (result.operation === largestExpense) return 'Largest expense';
    if (result.operation === largestJournal) return 'Largest journal';
    if ((result.operation === compare || result.operation === breakdown) && result.target_operation === profitAndLoss)
        return 'Profit & Loss';
    return 'Books activity';
}

export function cardForMetric(
    result: Metric,
):
    | { type: 'Metric'; result: StandardMetric }
    | { type: 'Comparison'; result: ComparisonMetric }
    | { type: 'Breakdown'; result: BreakdownMetric }
    | { type: 'Ranking'; result: RankingMetric } {
    if (result.operation === compare) return { type: 'Comparison', result };
    if (result.operation === breakdown) return { type: 'Breakdown', result };
    if (result.operation === largestExpense || result.operation === largestJournal) return { type: 'Ranking', result };
    return { type: 'Metric', result };
}

export type CardAction = 'compare' | 'breakdown' | 'include_drafts' | 'plan';

export type WorkflowStepStatus = 'pending' | 'running' | 'done' | 'failed' | 'cancelled' | 'skipped';

export interface WorkflowStepSpec {
    operation: string;
    label: string;
    detail?: string;
    metric_version: 1;
    fields?: Record<string, unknown>;
    bind?: Record<string, { from_step: number; output: 'scope' }>;
}

export interface WorkflowRequest {
    thread: string;
    turn: string;
    steps: WorkflowStepSpec[];
    started: boolean;
}

export interface WorkflowStepSummary {
    index: number;
    operation: string;
    label: string;
    detail?: string;
    status: WorkflowStepStatus;
    reason?: string;
    elapsed_ms?: number;
}

export interface WorkflowSummary {
    status: 'pending' | 'running' | 'completed' | 'failed' | 'cancelled';
    steps: WorkflowStepSummary[];
}

const workflowStepResult = z.object({
    index: z.number().int().min(0).max(3),
    operation: z.string().min(1),
    status: z.enum(['done', 'failed', 'cancelled', 'skipped']),
    reason: z.string().optional(),
    elapsed_ms: z.number().int().nonnegative().optional(),
    result: z.unknown().optional(),
});

export const workflowResult = z.object({
    kind: z.literal('workflow'),
    status: z.enum(['completed', 'failed', 'cancelled']),
    steps: z.array(workflowStepResult).min(2).max(4),
});

const workflowEnvelope = z.object({
    version: z.literal(2),
    thread: z.string().uuid(),
    turn: z.string().uuid(),
    invocation: z.string().uuid(),
    elapsed_ms: z.number().int().nonnegative(),
    result: workflowResult,
});

export function workflowPlanRequest(result: Metric, thread: string, turn: string): WorkflowRequest | undefined {
    if (
        result.metrics.length !== 1 ||
        (result.operation !== account && result.operation !== category && result.operation !== profitAndLoss)
    ) {
        return;
    }
    return {
        thread,
        turn,
        started: false,
        steps: [
            {
                operation: compare,
                label: 'Compare periods',
                detail: 'vs prior period',
                metric_version: 1,
                fields: { scope: result.scope },
            },
            {
                operation: breakdown,
                label: 'Break down scope',
                detail: 'uses step 1 scope',
                metric_version: 1,
                bind: { scope: { from_step: 0, output: 'scope' } },
            },
        ],
    };
}

export async function runWorkflow(
    slug: string,
    request: WorkflowRequest,
    signal: AbortSignal,
): Promise<{ workflow?: WorkflowSummary; readings?: Metric[]; elapsed?: number; error?: string }> {
    const response = await fetch(workspacePath(slug, '/assistant/messages'), {
        method: 'POST',
        signal,
        headers: getJsonHeaders(),
        body: JSON.stringify({
            version: 2,
            thread: request.thread,
            turn: request.turn,
            message: {
                kind: 'workflow',
                steps: request.steps.map((s) => ({
                    operation: s.operation,
                    metric_version: s.metric_version,
                    ...(s.fields ? { fields: s.fields } : {}),
                    ...(s.bind ? { bind: s.bind } : {}),
                })),
            },
        }),
    });
    const refused = refusalOf(response);
    if (refused) return { error: refused };
    if (response.status === 403) return { error: 'You don’t have access to run this workflow.' };
    if (!response.ok) return { error: 'Books couldn’t run this workflow. Check the steps and try again.' };
    const parsed = workflowEnvelope.safeParse(await response.json());
    if (!parsed.success || parsed.data.thread !== request.thread || parsed.data.turn !== request.turn) {
        return { error: 'Books returned an unreadable workflow response.' };
    }
    const wf = parsed.data.result;
    const readings: Metric[] = [];
    let unreadable = false;
    const steps: WorkflowStepSummary[] = wf.steps.map((step) => {
        const spec = request.steps[step.index];
        const reading = step.status === 'done' ? metric.safeParse(step.result) : undefined;
        if (reading?.success) readings.push(reading.data);
        const failed = reading?.success === false;
        if (failed) unreadable = true;
        return {
            index: step.index,
            operation: step.operation,
            label: spec?.label ?? step.operation,
            detail: spec?.detail,
            status: failed ? 'failed' : step.status,
            reason: failed ? 'Books returned a result this page can’t show. Reload and try again.' : step.reason,
            elapsed_ms: step.elapsed_ms,
        };
    });
    return {
        workflow: { status: unreadable ? 'failed' : wf.status, steps },
        readings: readings.length ? readings : undefined,
        elapsed: parsed.data.elapsed_ms,
    };
}

export function cancelWorkflow(slug: string, request: Pick<WorkflowRequest, 'thread' | 'turn'>) {
    void fetch(workspacePath(slug, '/assistant/messages'), {
        method: 'POST',
        keepalive: true,
        headers: getJsonHeaders(),
        body: JSON.stringify({
            version: 2,
            thread: request.thread,
            turn: request.turn,
            message: { kind: 'cancel' },
        }),
    }).catch(() => {});
}

export function includeDraftsDraft(result: Metric): GuidedDraft | undefined {
    const targetOp =
        result.operation === compare || result.operation === breakdown ? result.target_operation : result.operation;
    if (targetOp !== account || !('record' in result) || !result.record) return;
    if (!('status' in result.filter) || result.filter.status !== 'posted') return;
    const ranges = result.metrics.map(({ from, to }) => ({ from, to }));
    const label = ranges.map(({ from, to }) => periodLabel(from, to)).join(', ');
    const baseTags: Tag[] = [
        { name: 'account', label: result.record.label, value: { id: result.record.id } },
        { name: 'period', label, value: { mode: 'ranges', ranges }, ranges },
    ];
    return {
        active: 0,
        actions: [
            { operation: account, tags: [...baseTags, { name: 'status', label: 'posted', value: 'posted' }] },
            { operation: account, tags: [...baseTags, { name: 'status', label: 'draft', value: 'draft' }] },
        ],
    };
}

export function cardActionRequest(
    result: Metric,
    action: Exclude<CardAction, 'include_drafts'>,
    thread: string,
    turn: string,
): { question: string; request: QuestionRequest } | undefined {
    const label = metricTitle(result);
    if (action === 'compare') {
        if (result.operation !== account && result.operation !== category && result.operation !== profitAndLoss) return;
        return {
            question: `Compare ${label} with prior period`,
            request: {
                thread,
                turn,
                expected: compare,
                message: { kind: 'operation', operation: compare, metric_version: 1, fields: { scope: result.scope } },
            },
        };
    }
    if (
        result.operation !== account &&
        result.operation !== category &&
        result.operation !== profitAndLoss &&
        result.operation !== compare
    )
        return;
    return {
        question: `Break down ${label}`,
        request: {
            thread,
            turn,
            expected: breakdown,
            message: {
                kind: 'operation',
                operation: breakdown,
                metric_version: 1,
                fields: { scope: result.scope },
            },
        },
    };
}

const challenge = z.strictObject({
    kind: z.literal('approval_required'),
    effect: z.literal('read_only'),
    version: z.literal(1),
    action_id: z.uuid(),
    nonce: z.string().regex(/^[A-Za-z0-9]{48}$/),
    expires_at: z.iso.datetime(),
    permission: z.enum([
        'draft_journals',
        'post_journals',
        'reconcile',
        'manage_settings',
        'manage_coa',
        'manage_migration',
    ]),
    record: recordSchema,
    ranges: z
        .array(baseSlice.pick({ from: true, to: true }).refine((r) => r.from <= r.to))
        .min(1)
        .max(4),
});
const review = z.discriminatedUnion('operation', [
    challenge.extend({ operation: z.literal(account), filter: accountFilter }),
    challenge.extend({ operation: z.literal(category), filter: categoryFilter }),
]);
export type ServerReview = z.infer<typeof review>;
export const expiredReview = 'Approval expired. Ask again to review a new request.';
export function reviewExpired(card: ServerReview) {
    return !(Date.parse(card.expires_at) > Date.now());
}
function pendingReview(card: ServerReview) {
    return reviewExpired(card) ? { error: expiredReview } : { review: card };
}

export function editRead(result: Metric): GuidedAction | undefined {
    if (result.operation === compare || result.operation === breakdown) return;
    const ranges = result.metrics.map(({ from, to }) => ({ from, to }));
    const label = ranges.map(({ from, to }) => periodLabel(from, to)).join(', ');
    const periodTag: Tag = { name: 'period', label, value: { mode: 'ranges', ranges }, ranges };
    if (result.operation === account) {
        return {
            operation: result.operation,
            tags: [
                { name: 'account', label: result.record.label, value: { id: result.record.id } },
                periodTag,
                { name: 'status', label: result.filter.status, value: result.filter.status },
            ],
        };
    }
    if (result.operation === category) {
        return {
            operation: result.operation,
            tags: [
                { name: 'category', label: result.record.label, value: { id: result.record.id } },
                periodTag,
                {
                    name: 'include_children',
                    label: result.filter.include_children ? 'Includes children' : 'This category only',
                    value: result.filter.include_children,
                },
            ],
        };
    }
    return {
        operation: result.operation,
        tags: [periodTag],
    };
}
const choice = z
    .strictObject({
        kind: z.literal('choose'),
        operation,
        draft: z.uuid(),
        missing: z
            .array(z.enum(['account', 'category', 'period']))
            .min(1)
            .max(2),
        candidates: z
            .array(z.strictObject({ value: z.uuid(), label: z.string(), detail: z.string(), version: z.string() }))
            .max(20),
    })
    .refine(({ missing, operation: op, candidates }) => {
        if (new Set(missing).size !== missing.length) return false;
        if (op === account)
            return (
                missing.every((f) => f === 'account' || f === 'period') &&
                (!candidates.length || missing.includes('account'))
            );
        if (op === category)
            return (
                missing.every((f) => f === 'category' || f === 'period') &&
                (!candidates.length || missing.includes('category'))
            );
        return missing.every((f) => f === 'period') && candidates.length === 0;
    });
const operationChoice = z
    .strictObject({
        kind: z.literal('choose'),
        missing: z.tuple([z.literal('operation')]),
        operations: z
            .array(z.string().min(1))
            .min(1)
            .max(20)
            .refine((ids) => new Set(ids).size === ids.length),
        candidates: z.tuple([]),
    })
    .transform((value) => ({
        ...value,
        operations: value.operations.filter((id): id is z.infer<typeof operation> => operation.safeParse(id).success),
    }))
    .refine((value) => value.operations.length > 0);
export type PendingChoice = z.infer<typeof choice> | z.infer<typeof operationChoice>;
const startElsewhere = {
    scope: 'Run an activity first, then press Compare or Break down on its card.',
    plan: 'Open Explore ledger to choose what to add up.',
};
// No picker can fill in a verified scope or a query plan.
const noPicker = z.enum([compare, breakdown, codemodeQuery]);
const elsewhere = z
    .strictObject({
        kind: z.literal('choose'),
        operation: noPicker,
        draft: z.uuid(),
        missing: z.tuple([z.enum(['scope', 'plan'])]),
        candidates: z.tuple([]),
    })
    .transform(({ operation: op, missing: [field] }) => ({
        kind: 'elsewhere' as const,
        operation: op,
        error: startElsewhere[field],
    }));
const noAnswer: Record<string, string> = {
    needs_result: startElsewhere.scope,
    planning_off: 'Books can’t work out this question here. Choose an activity in guided chat.',
    not_released: 'This activity isn’t available here. Choose another one in guided chat.',
    not_supported: 'Books can’t do this from a question. Ask for one total or report instead.',
    too_slow: tooSlow,
    not_understood: 'Books didn’t understand this question. Try asking it in another way.',
};
function unavailable({ reason = '', words }: z.infer<typeof refusal>) {
    if (reason === 'not_covered' && words?.length)
        return `Books can’t use these words: ${words.map((w) => `“${w}”`).join(', ')}. Ask again without them.`;
    return noAnswer[reason] ?? aiRefusal(reason) ?? 'Books couldn’t verify this request.';
}
const envelope = z.strictObject({
    version: z.literal(2),
    thread: z.uuid(),
    turn: z.uuid(),
    invocation: z.uuid(),
    elapsed_ms: z.int().nonnegative(),
    result: z.union([
        metric,
        review,
        choice,
        refusal,
        z.strictObject({ kind: z.literal('batch'), results: z.array(metric).min(2).max(maxActions) }),
    ]),
});

export interface QuestionRequest {
    thread: string;
    turn: string;
    message:
        | { kind: 'question'; question: string; view?: ReturnType<typeof questionView>; scope?: string }
        | { kind: 'operation'; operation: string; metric_version: 1; fields: Record<string, Tag['value']> }
        | { kind: 'resume'; draft: string; fields: Record<string, Tag['value']> };
    expected?: string;
    selected?: Tag[];
}

export function choiceFields(operationId: string, view?: AppliedView) {
    const values = appliedValues(view);
    const keys =
        operationId === account
            ? ['account', 'status', 'period']
            : operationId === category
              ? ['category', 'include_children', 'period']
              : ['period'];
    return Object.fromEntries(keys.flatMap((key) => (values[key] === undefined ? [] : [[key, values[key]] as const])));
}

export function questionView(view?: AppliedView, question = '') {
    const unrelated =
        (view?.page === 'ledger' && /^category (?:activity|total)[?.!]*$/i.test(question)) ||
        (view?.page === 'category' && /^(?:account activity|total transactions)[?.!]*$/i.test(question));
    if (unrelated) {
        const { period } = appliedValues(view);
        return period ? { period } : undefined;
    }
    if (view?.page === 'ledger') {
        const { statuses, account_id, date_from, date_to, ...other } = view.filter;
        if (
            !Array.isArray(statuses) ||
            statuses.length !== 1 ||
            statuses[0] !== 'posted' ||
            Object.values(other).some((v) => (Array.isArray(v) ? v.length : v != null && v !== '')) ||
            !!date_from !== !!date_to ||
            (account_id && typeof account_id !== 'string')
        )
            return null;
    }
    if (view?.page === 'category' && !view.include_children) return null;
    const { account, category, period } = appliedValues(view);
    const id = (value: typeof account) => (typeof value === 'object' && 'id' in value ? value.id : undefined);
    if (
        !period &&
        (view?.page === 'category' || view?.page === 'financials' || (view?.page === 'ledger' && view.filter.date_from))
    )
        return null;
    if (!account && !category && !period) return;
    return { account: id(account), category: id(category), period };
}

const questionEnvelope = envelope.extend({
    result: z.union([metric, queryResultSchema, review, choice, elsewhere, operationChoice, refusal]),
});
const unsupportedOperationEnvelope = z.object({
    version: z.literal(2),
    thread: z.uuid(),
    turn: z.uuid(),
    invocation: z.uuid(),
    elapsed_ms: z.int().nonnegative(),
    result: z.object({
        kind: z.enum(['choose', 'result', 'empty', 'approval_required']),
        operation: z.string().min(1),
    }),
});

type TurnRef = Pick<QuestionRequest, 'thread' | 'turn'>;

function postQuestion(slug: string, { thread, turn }: TurnRef, message: unknown, signal?: AbortSignal) {
    return fetch(workspacePath(slug, '/assistant/messages'), {
        method: 'POST',
        headers: getJsonHeaders(),
        signal,
        cache: 'no-store',
        body: JSON.stringify({ version: 2, thread, turn, message }),
    });
}

export function cancelQuestion(slug: string, request: TurnRef, pending?: PendingChoice) {
    const message = pending && 'draft' in pending ? { kind: 'dismiss', draft: pending.draft } : { kind: 'cancel' };
    void postQuestion(slug, request, message).catch(() => {});
}

const decisionEnvelope = envelope.extend({
    result: z.union([metric, refusal, z.strictObject({ kind: z.literal('revoked') })]),
});

export async function submitReview(
    slug: string,
    request: TurnRef,
    card: ServerReview,
    kind: 'approve' | 'revoke',
    signal: AbortSignal,
) {
    if (reviewExpired(card)) return { error: expiredReview };
    const failure = { error: 'Books couldn’t confirm this decision. Ask again for a new review.' };
    const { action_id, nonce } = card;
    try {
        const response = await postQuestion(slug, request, { kind, action_id, nonce }, signal);
        const refused = refusalOf(response);
        if (refused) return { error: refused };
        if (!response.ok) return failure;
        const parsed = decisionEnvelope.safeParse(await response.json());
        if (!parsed.success || parsed.data.thread !== request.thread || parsed.data.turn !== request.turn)
            return failure;
        const { result, elapsed_ms } = parsed.data;
        if (stoppedAtLimit(result)) return { error: tooSlow };
        if (kind === 'revoke')
            return result.kind === 'revoked' ? { decision: 'Denied. No activity was read.' } : failure;
        if (
            !('operation' in result) ||
            result.operation !== card.operation ||
            !('record' in result) ||
            !result.record ||
            result.record.id !== card.record.id ||
            !sameRanges(card.ranges, result.metrics) ||
            (card.operation === account
                ? result.operation !== account || result.filter.status !== card.filter.status
                : result.operation !== category || result.filter.include_children !== card.filter.include_children)
        )
            return failure;
        return { readings: [result], elapsed: elapsed_ms, decision: 'Approved' };
    } catch {
        // The server may already have consumed this review. Never retry it.
        return failure;
    }
}

function sameRanges(a: ServerReview['ranges'], b: ServerReview['ranges']) {
    return a.length === b.length && a.every((r, i) => r.from === b[i].from && r.to === b[i].to);
}

export async function readQuestion(slug: string, request: QuestionRequest, signal: AbortSignal) {
    if (request.message.kind === 'question' && request.message.view === null)
        return { error: 'This view has filters Books can’t use.', fallback: true };
    const response = await postQuestion(slug, request, request.message, signal);
    const refused = refusalOf(response);
    if (refused) return { error: refused };
    if (response.status >= 500) return { error: 'Books is temporarily unavailable.', retryable: true };
    const raw = response.ok ? await response.json() : undefined;
    const parsed = raw !== undefined ? questionEnvelope.safeParse(raw) : undefined;
    const data =
        parsed?.success && parsed.data.thread === request.thread && parsed.data.turn === request.turn
            ? parsed.data
            : undefined;
    const result = data?.result;
    if (response.status === 403 || result?.kind === 'denied')
        return { error: 'You no longer have access to this activity.' };
    if (result?.kind === 'unavailable')
        return { error: unavailable(result), fallback: true, setup: aiSetup(result.reason ?? '') };
    if (!result) {
        const unsupported = unsupportedOperationEnvelope.safeParse(raw);
        if (
            !request.expected &&
            unsupported.success &&
            unsupported.data.thread === request.thread &&
            unsupported.data.turn === request.turn &&
            !operation.safeParse(unsupported.data.result.operation).success
        )
            return { error: 'Books couldn’t verify this request.', fallback: true };
        return { error: 'Books couldn’t verify this request.' };
    }
    if (request.expected && (!('operation' in result) || result.operation !== request.expected))
        return { error: 'Books couldn’t verify this request.' };
    if (result.kind === 'choose') {
        if ('operations' in result && result.operations.every((op) => noPicker.safeParse(op).success)) {
            const field = result.operations.every((op) => op === codemodeQuery) ? 'plan' : 'scope';
            return { error: startElsewhere[field], fallback: true };
        }
        return { pending: result };
    }
    if (result.kind === 'elsewhere') return { error: result.error, fallback: true };
    if ('card' in result && result.card === 'query_result') return { queryResult: result, elapsed: data.elapsed_ms };
    if (result.kind !== 'approval_required' && !('metrics' in result))
        return { error: 'Unexpected response from Books.' };
    const ranges = result.kind === 'approval_required' ? result.ranges : result.metrics;
    const recordId = 'record' in result ? result.record?.id : undefined;
    for (const tag of request.selected ?? []) {
        if (
            (typeof tag.value === 'object' && 'id' in tag.value && recordId !== tag.value.id) ||
            (tag.ranges && !sameRanges(tag.ranges, ranges))
        )
            return { error: 'The result doesn’t match your selection.' };
    }
    if (result.kind === 'approval_required') return pendingReview(result);
    return { readings: [result], elapsed: data.elapsed_ms };
}
export interface ActivityRequest {
    thread: string;
    turn: string;
    draft: GuidedDraft;
}
export function checkedActivity(raw: unknown, { thread, turn, draft }: ActivityRequest) {
    const parsed = envelope.safeParse(raw);
    if (!parsed.success || parsed.data.thread !== thread || parsed.data.turn !== turn) return;
    const { result } = parsed.data;
    const { actions } = draft;
    if (result.kind === 'batch') {
        if (
            result.results.length !== actions.length ||
            new Set(result.results.map((r) => r.scope)).size !== actions.length ||
            !result.results.every((r, i) => matchesAction(r, actions[i]))
        )
            return;
    } else if ('operation' in result) {
        if (actions.length !== 1 || actions[0].operation !== result.operation) return;
        if (result.kind !== 'choose' && !matchesAction(result, actions[0])) return;
    }
    return parsed.data;
}

function matchesAction(result: Metric | ServerReview, draft: GuidedAction) {
    if (result.operation !== draft.operation) return false;
    if (result.operation === compare || result.operation === breakdown) return true;
    const ranges = draft.tags.find((t) => t.name === 'period')?.ranges;
    if (!ranges || !sameRanges(ranges, result.kind === 'approval_required' ? result.ranges : result.metrics)) return;
    if (result.operation === account) {
        const input = draft.tags.find((t) => t.name === 'account')?.value;
        if (typeof input !== 'object' || !('id' in input) || input.id !== result.record.id) return;
        if (result.filter.status !== (draft.tags.find((t) => t.name === 'status')?.value ?? 'posted')) return;
        return true;
    }
    if (result.operation === category) {
        const input = draft.tags.find((t) => t.name === 'category')?.value;
        if (typeof input !== 'object' || !('id' in input) || input.id !== result.record.id) return;
        if (result.filter.include_children !== (draft.tags.find((t) => t.name === 'include_children')?.value ?? true))
            return;
        return true;
    }
    return true;
}

export async function readActivity(slug: string, request: ActivityRequest, signal: AbortSignal) {
    const { draft, thread, turn } = request;
    const actions = draft.actions.map(({ operation, tags }) => ({
        operation,
        metric_version: 1,
        fields: Object.fromEntries(tags.map((t) => [t.name, t.value])),
    }));
    if (
        !actions.length ||
        actions.length > maxActions ||
        actions.some((action, i) => Object.keys(action.fields).length !== draft.actions[i].tags.length)
    )
        return { error: 'Check each action and its values before running.' };
    const response = await fetch(workspacePath(slug, '/assistant/messages'), {
        method: 'POST',
        signal,
        headers: getJsonHeaders(),
        cache: 'no-store',
        body: JSON.stringify({
            version: 2,
            thread,
            turn,
            message: actions.length === 1 ? { kind: 'operation', ...actions[0] } : { kind: 'batch', actions },
        }),
    });
    const refused = refusalOf(response);
    if (refused) return { error: refused };
    if (response.status >= 500) return { error: 'Books is temporarily unavailable.', retryable: true };
    const data = response.ok ? checkedActivity(await response.json(), request) : undefined;
    if (response.status === 403 || data?.result.kind === 'denied')
        return { error: 'You no longer have access to this activity.' };
    if (stoppedAtLimit(data?.result)) return { error: tooSlow };
    if (data?.result.kind === 'choose') return { error: 'Select the missing values in guided chat and try again.' };
    if (data?.result.kind === 'batch') return { readings: data.result.results, elapsed: data.elapsed_ms };
    if (data?.result.kind === 'approval_required') return pendingReview(data.result);
    if (!data || !('metrics' in data.result))
        return { error: 'Books couldn’t verify this activity. Check the filters and try again.' };
    return { readings: [data.result], elapsed: data.elapsed_ms };
}

export const draftJournalPreviewLineSchema = z.strictObject({
    account_id: z.string(),
    account_number: z.string(),
    account_name: z.string(),
    account_type: z.string(),
    debit: z.string(),
    credit: z.string(),
    memo: z.string().nullable(),
    href: z.string(),
});

export const draftWriteReviewSchema = z.strictObject({
    review_id: z.string().uuid(),
    nonce: z.string().min(1),
    expires_at: z.string(),
});

export const draftJournalPreviewSchema = z.strictObject({
    kind: z.literal('draft_journal_preview'),
    operation: z.literal('journals.create_draft'),
    mode: z.enum(['preview_only', 'approval_gated_write']),
    writes_enabled: z.boolean(),
    execution_status: z.enum(['disabled_pending_write_authorization', 'approval_required']),
    posted_impact: z.literal('0.00'),
    currency: z.string(),
    entry_date: z.string(),
    description: z.string(),
    balanced: z.literal(true),
    total_debit: z.string(),
    total_credit: z.string(),
    lines: z.array(draftJournalPreviewLineSchema).min(2),
    reversibility: z.strictObject({
        kind: z.literal('discard_unchanged_draft'),
        requires_fresh_approval: z.literal(true),
        summary: z.string(),
    }),
    binding_hash: z.string(),
    review: draftWriteReviewSchema.optional(),
});

export type DraftJournalPreview = z.infer<typeof draftJournalPreviewSchema>;

export const draftJournalReceiptSchema = z.strictObject({
    kind: z.literal('draft_journal_receipt'),
    operation: z.enum(['journals.create_draft', 'journals.discard_draft']),
    status: z.enum(['created_draft', 'discarded_draft']),
    receipt_id: z.string().uuid(),
    review_id: z.string().uuid(),
    journal_id: z.string().uuid(),
    posted_impact: z.string(),
    currency: z.string(),
    replayed: z.boolean(),
    can_discard: z.boolean(),
    href: z.string(),
});

export type DraftJournalReceipt = z.infer<typeof draftJournalReceiptSchema>;

export const draftJournalDiscardPreviewSchema = z.strictObject({
    kind: z.literal('draft_journal_discard_preview'),
    operation: z.literal('journals.discard_draft'),
    writes_enabled: z.boolean(),
    execution_status: z.enum(['disabled_pending_write_authorization', 'approval_required']),
    receipt_id: z.string().uuid(),
    journal_id: z.string().uuid(),
    entry_date: z.string(),
    description: z.string(),
    posted_impact: z.literal('0.00'),
    currency: z.string(),
    binding_hash: z.string(),
    review: draftWriteReviewSchema.optional(),
});

export type DraftJournalDiscardPreview = z.infer<typeof draftJournalDiscardPreviewSchema>;

export async function previewDraftJournal(
    slug: string,
    payload: {
        entry_date: string;
        description: string;
        lines: Array<{ account_id: string; debit: string; credit: string; memo?: string }>;
    },
    signal?: AbortSignal,
): Promise<{ preview?: DraftJournalPreview; error?: string }> {
    try {
        const response = await fetch(workspacePath(slug, '/assistant/draft-journal-preview'), {
            method: 'POST',
            signal,
            headers: getJsonHeaders(),
            cache: 'no-store',
            body: JSON.stringify(payload),
        });
        const refused = refusalOf(response);
        if (refused) return { error: refused };
        if (!response.ok) {
            if (response.status === 403) return { error: 'You are not permitted to preview draft journals.' };
            if (response.status === 422) {
                const text = await response.text().catch(() => '');
                return { error: extractErrorMessage(text, 'Draft journal preview failed validation.') };
            }
            return { error: 'Books could not validate this draft journal preview.' };
        }
        const parsed = draftJournalPreviewSchema.safeParse(await response.json());
        if (!parsed.success) return { error: 'Books returned an unexpected draft preview response.' };
        return { preview: parsed.data };
    } catch {
        return { error: connectionLost };
    }
}

/** The body of a refused request. A server error has no words for the user, so its body stays out. */
async function refusalText(response: Response) {
    return response.status >= 500 ? '' : response.text().catch(() => '');
}

export async function approveDraftJournalPreview(
    slug: string,
    reviewId: string,
    nonce: string,
    signal?: AbortSignal,
): Promise<{ receipt?: DraftJournalReceipt; error?: string }> {
    try {
        const response = await fetch(workspacePath(slug, `/assistant/draft-journal-preview/${reviewId}/approve`), {
            method: 'POST',
            signal,
            headers: getJsonHeaders(),
            cache: 'no-store',
            body: JSON.stringify({ nonce }),
        });
        const refused = refusalOf(response);
        if (refused) return { error: refused };
        if (!response.ok) {
            const text = await refusalText(response);
            if (response.status === 403)
                return { error: extractErrorMessage(text, 'Assistant draft writes are disabled or unauthorized.') };
            if (response.status === 409)
                return {
                    error: extractErrorMessage(text, 'Preview is stale or already consumed. Request a new preview.'),
                };
            return { error: extractErrorMessage(text, 'Books could not create this draft journal.') };
        }
        const parsed = draftJournalReceiptSchema.safeParse(await response.json());
        if (!parsed.success) return { error: 'Books returned an unexpected draft receipt response.' };
        return { receipt: parsed.data };
    } catch {
        return { error: 'Connection lost. Press again to check; Books will not create it twice.' };
    }
}

export async function previewDiscardDraftJournal(
    slug: string,
    receiptId: string,
    signal?: AbortSignal,
): Promise<{ preview?: DraftJournalDiscardPreview; error?: string }> {
    try {
        const response = await fetch(
            workspacePath(slug, `/assistant/draft-journal-receipts/${receiptId}/discard-preview`),
            {
                method: 'POST',
                signal,
                headers: getJsonHeaders(),
                cache: 'no-store',
            },
        );
        const refused = refusalOf(response);
        if (refused) return { error: refused };
        if (!response.ok) {
            const text = await refusalText(response);
            if (response.status === 409)
                return { error: extractErrorMessage(text, 'Draft can no longer be discarded via assistant.') };
            return { error: extractErrorMessage(text, 'Books could not prepare a discard preview.') };
        }
        const parsed = draftJournalDiscardPreviewSchema.safeParse(await response.json());
        if (!parsed.success) return { error: 'Books returned an unexpected discard preview response.' };
        return { preview: parsed.data };
    } catch {
        return { error: connectionLost };
    }
}

export async function approveDiscardDraftJournal(
    slug: string,
    reviewId: string,
    nonce: string,
    signal?: AbortSignal,
): Promise<{ receipt?: DraftJournalReceipt; error?: string }> {
    try {
        const response = await fetch(workspacePath(slug, `/assistant/draft-journal-discard/${reviewId}/approve`), {
            method: 'POST',
            signal,
            headers: getJsonHeaders(),
            cache: 'no-store',
            body: JSON.stringify({ nonce }),
        });
        const refused = refusalOf(response);
        if (refused) return { error: refused };
        if (!response.ok) {
            const text = await refusalText(response);
            if (response.status === 403)
                return { error: extractErrorMessage(text, 'Assistant draft writes are disabled or unauthorized.') };
            if (response.status === 409)
                return { error: extractErrorMessage(text, 'Discard review is stale or draft was modified.') };
            return { error: extractErrorMessage(text, 'Books could not discard this draft journal.') };
        }
        const parsed = draftJournalReceiptSchema.safeParse(await response.json());
        if (!parsed.success) return { error: 'Books returned an unexpected discard receipt response.' };
        return { receipt: parsed.data };
    } catch {
        return { error: 'Connection lost. Press again to check; Books will not discard it twice.' };
    }
}

export function sourcePath(
    slug: string,
    result: Metric,
    index: number,
    journalIndex?: number,
    period: 'current' | 'prior' = 'current',
) {
    const range = result.metrics[index];
    const ref = journalIndex === undefined ? undefined : range.journals[journalIndex];
    const usePrior = 'prior_from' in range && (period === 'prior' || (ref !== undefined && ref.date < range.from));
    const from = usePrior ? range.prior_from : range.from;
    const to = usePrior ? range.prior_to : range.to;
    const targetOp =
        result.operation === compare || result.operation === breakdown ? result.target_operation : result.operation;
    let path: string;
    if (targetOp === account && 'record' in result && result.record) {
        const status = 'status' in result.filter ? result.filter.status : 'posted';
        path = `/transactions?account_id=${result.record.id}&date_from=${from}&date_to=${to}&statuses=${status}`;
    } else if (targetOp === category && 'record' in result && result.record) {
        const includeChildren = 'include_children' in result.filter ? result.filter.include_children : true;
        path = `/accounts/category/${result.record.id}?from=${from}&to=${to}&include_children=${includeChildren}&tab=transactions`;
    } else if (targetOp === profitAndLoss) {
        if (ref) return workspacePath(slug, `/transactions/${ref.id}`);
        path = `/financials?tab=profit-loss&from=${from}&to=${to}`;
    } else {
        if (ref) return workspacePath(slug, `/transactions/${ref.id}`);
        path = `/transactions?date_from=${from}&date_to=${to}&statuses=posted`;
    }
    return workspacePath(slug, path + (ref ? `#journal-${ref.id}` : ''));
}
