import { z } from 'zod';
import { workspacePath } from '@/types/books';
import { getJsonHeaders } from '@/lib/csrf';
import { appliedValues, maxActions, type AppliedView, type GuidedAction, type GuidedDraft, type Tag } from './tokens';
import type { TmpOperation } from './operations';

const account = 'ledger.account_activity';
const category = 'accounts.category_activity';
const operation = z.enum([account, category]);
const release = z
    .strictObject({
        id: z.string().min(1),
        metric_version: z.literal(1),
        effect: z.literal('read_only'),
        evidence: z.array(z.enum(['parity_test', 'human_review'])),
        pilot: z.boolean(),
    })
    .refine((r) => r.evidence.includes('parity_test') && (r.pilot || r.evidence.includes('human_review')));
const catalog = z.strictObject({ version: z.literal(2), operations: z.array(release).max(20) });

export function runnableOperations(payload: unknown, previews: TmpOperation[]) {
    const parsed = catalog.safeParse(payload);
    if (!parsed.success) return [];
    const { operations } = parsed.data;
    if (new Set(operations.map((o) => o.id)).size !== operations.length) return [];
    return operations
        .filter(
            (r) =>
                operation.safeParse(r.id).success &&
                previews.some(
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
const journal = z.strictObject({ id: z.uuid(), number: z.string().min(1), date: z.iso.date() });
const slice = z.strictObject({
    from: z.iso.date(),
    to: z.iso.date(),
    count: z.int().nonnegative(),
    omitted: z.int().nonnegative(),
    journals: z.array(journal).max(10),
    net: amount,
});
const balance = slice.extend({ debit: amount, credit: amount, opening: amount, closing: amount });
const accountFilter = z.strictObject({ status: z.enum(['posted', 'draft']) });
const categoryFilter = z.strictObject({ include_children: z.boolean() });
const base = z.strictObject({
    kind: z.enum(['result', 'empty']),
    scope: z.uuid(),
    as_of: z.iso.datetime(),
    currency: z.string().regex(/^[A-Z]{3}$/),
    metric_version: z.literal(1),
    record: z.strictObject({ id: z.uuid(), label: z.string().min(1), detail: z.string() }),
});
export const metric = z
    .discriminatedUnion('operation', [
        base.extend({
            operation: z.literal(account),
            filter: accountFilter,
            metrics: z.array(balance).min(1).max(4),
        }),
        base.extend({
            operation: z.literal(category),
            filter: categoryFilter,
            metrics: z.array(slice).min(1).max(4),
        }),
    ])
    .refine((r) => {
        const refs = r.metrics.flatMap((m) => m.journals);
        return (
            refs.length <= 10 &&
            new Set(refs.map((j) => j.id)).size === refs.length &&
            (r.kind === 'empty') === r.metrics.every((m) => m.count === 0) &&
            r.metrics.every(
                (m) =>
                    m.from <= m.to &&
                    m.count === m.omitted + m.journals.length &&
                    m.journals.every((j) => m.from <= j.date && j.date <= m.to),
            )
        );
    });
export type Metric = z.infer<typeof metric>;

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
    record: base.shape.record,
    ranges: z
        .array(slice.pick({ from: true, to: true }).refine((r) => r.from <= r.to))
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

export function editRead(result: Metric): GuidedAction {
    const ranges = result.metrics.map(({ from, to }) => ({ from, to }));
    const label = ranges.map(({ from, to }) => (from === to ? from : `${from} – ${to}`)).join(', ');
    const ledger = result.operation === account;
    return {
        operation: result.operation,
        tags: [
            { name: ledger ? 'account' : 'category', label: result.record.label, value: { id: result.record.id } },
            { name: 'period', label, value: { mode: 'ranges', ranges }, ranges },
            ledger
                ? { name: 'status', label: result.filter.status, value: result.filter.status }
                : {
                      name: 'include_children',
                      label: result.filter.include_children ? 'Includes children' : 'This category only',
                      value: result.filter.include_children,
                  },
        ],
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
        const key = op === account ? 'account' : 'category';
        return (
            new Set(missing).size === missing.length &&
            missing.every((f) => f === key || f === 'period') &&
            (!candidates.length || missing.includes(key))
        );
    });
const operationChoice = z
    .strictObject({
        kind: z.literal('choose'),
        missing: z.tuple([z.literal('operation')]),
        operations: z
            .array(z.string().min(1))
            .min(1)
            .max(10)
            .refine((ids) => new Set(ids).size === ids.length),
        candidates: z.tuple([]),
    })
    .transform((value) => ({
        ...value,
        operations: value.operations.filter((id): id is z.infer<typeof operation> => operation.safeParse(id).success),
    }))
    .refine((value) => value.operations.length > 0);
export type PendingChoice = z.infer<typeof choice> | z.infer<typeof operationChoice>;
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
        z.strictObject({ kind: z.enum(['denied', 'unavailable']) }),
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
    const keys = operationId === account ? ['account', 'status', 'period'] : ['category', 'include_children', 'period'];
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
    result: z.union([
        metric,
        review,
        choice,
        operationChoice,
        z.strictObject({ kind: z.enum(['denied', 'unavailable']) }),
    ]),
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

const decisionEnvelope = envelope.extend({ result: z.union([metric, z.strictObject({ kind: z.literal('revoked') })]) });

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
        if (!response.ok) return failure;
        const parsed = decisionEnvelope.safeParse(await response.json());
        if (!parsed.success || parsed.data.thread !== request.thread || parsed.data.turn !== request.turn)
            return failure;
        const { result, elapsed_ms } = parsed.data;
        if (kind === 'revoke')
            return result.kind === 'revoked' ? { decision: 'Denied. No activity was read.' } : failure;
        if (
            result.kind === 'revoked' ||
            result.operation !== card.operation ||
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
    if (response.status >= 500) return { error: 'Books is temporarily unavailable.', retryable: true };
    if (response.status === 429) return { error: 'Too many requests. Try again in a minute.' };
    const raw = response.ok ? await response.json() : undefined;
    const parsed = raw !== undefined ? questionEnvelope.safeParse(raw) : undefined;
    const data =
        parsed?.success && parsed.data.thread === request.thread && parsed.data.turn === request.turn
            ? parsed.data
            : undefined;
    const result = data?.result;
    if (response.status === 403 || result?.kind === 'denied')
        return { error: 'You no longer have access to this activity.' };
    if (result?.kind === 'unavailable') return { error: 'Books couldn’t verify this request.', fallback: true };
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
    if (result.kind === 'choose') return { pending: result };
    if (!('record' in result)) return { error: 'Unexpected response from Books.' };
    const ranges = result.kind === 'approval_required' ? result.ranges : result.metrics;
    for (const tag of request.selected ?? []) {
        if (
            (typeof tag.value === 'object' && 'id' in tag.value && result.record.id !== tag.value.id) ||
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
        if ('record' in result && !matchesAction(result, actions[0])) return;
    }
    return parsed.data;
}

function matchesAction(result: Metric | ServerReview, draft: GuidedAction) {
    if (result.operation !== draft.operation) return false;
    const key = result.operation === account ? 'account' : 'category';
    const input = draft.tags.find((t) => t.name === key)?.value;
    if (typeof input !== 'object' || !('id' in input) || input.id !== result.record.id) return;
    const ranges = draft.tags.find((t) => t.name === 'period')?.ranges;
    if (!ranges || !sameRanges(ranges, result.kind === 'approval_required' ? result.ranges : result.metrics)) return;
    if (result.operation === account) {
        if (result.filter.status !== (draft.tags.find((t) => t.name === 'status')?.value ?? 'posted')) return;
    } else if (
        result.filter.include_children !== (draft.tags.find((t) => t.name === 'include_children')?.value ?? true)
    )
        return;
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
    if (response.status >= 500) return { error: 'Books is temporarily unavailable.', retryable: true };
    const data = response.ok ? checkedActivity(await response.json(), request) : undefined;
    if (response.status === 403 || data?.result.kind === 'denied')
        return { error: 'You no longer have access to this activity.' };
    if (data?.result.kind === 'choose') return { error: 'Select the missing values in guided chat and try again.' };
    if (data?.result.kind === 'batch') return { readings: data.result.results, elapsed: data.elapsed_ms };
    if (data?.result.kind === 'approval_required') return pendingReview(data.result);
    if (!data || !('metrics' in data.result))
        return { error: 'Books couldn’t verify this activity. Check the filters and try again.' };
    return { readings: [data.result], elapsed: data.elapsed_ms };
}

export function sourcePath(slug: string, result: Metric, index: number, journalIndex?: number) {
    const range = result.metrics[index];
    const id = result.record.id;
    const path =
        result.operation === account
            ? `/transactions?account_id=${id}&date_from=${range.from}&date_to=${range.to}&statuses=${result.filter.status}`
            : `/accounts/category/${id}?from=${range.from}&to=${range.to}&include_children=${result.filter.include_children}&tab=transactions`;
    const ref = journalIndex === undefined ? undefined : range.journals[journalIndex];
    return workspacePath(slug, path + (ref ? `#journal-${ref.id}` : ''));
}
