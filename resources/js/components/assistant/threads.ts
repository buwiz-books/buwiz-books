import { parseReply, type Card } from './catalog';
import { getJsonHeaders } from '@/lib/csrf';
import { workspacePath } from '@/types/books';
import { changed, editableField, snapshot, type ContextItem, type Snapshot } from './api';
import type { AppliedView, GuidedDraft, Tag } from './tokens';
import {
    cardActionRequest,
    choiceFields,
    editRead,
    includeDraftsDraft,
    metricTitle,
    questionView,
    readActivity,
    readQuestion,
    runWorkflow,
    submitReview,
    workflowPlanRequest,
    type ActivityRequest,
    type CardAction,
    type DraftJournalPreview,
    type Metric,
    type PendingChoice,
    type QueryResult,
    type QuestionRequest,
    type ServerReview,
    type WorkflowRequest,
    type WorkflowSummary,
} from './activity';

export const questionLimit = 4000;

export interface AssistantBadge {
    count: string;
    state: 'running' | 'ready';
    label: string;
}

export function assistantBadgeSummary(running: number, ready: number): AssistantBadge | null {
    const r = Math.max(0, Math.floor(running));
    const d = Math.max(0, Math.floor(ready));
    if (r === 0 && d === 0) return null;
    const parts: string[] = [];
    if (r > 0) parts.push(`${r} running`);
    if (d > 0) parts.push(`${d} ready`);
    const primary = r > 0 ? r : d;
    return {
        count: primary > 9 ? '9+' : String(primary),
        state: r > 0 ? 'running' : 'ready',
        label: parts.join(', '),
    };
}

export function isCommand(draft: string) {
    return /^[!/]/.test(draft.trimStart());
}

export function canSend(draft: string) {
    return draft.length <= questionLimit && draft.trim().length > 0 && !isCommand(draft);
}

interface Turn {
    source?: { kind: 'choose' | 'books' | 'attachment' | 'mixed'; id: string };
    activity?: ActivityRequest;
    request?: QuestionRequest;
    workflow?: WorkflowRequest;
    pending?: PendingChoice;
    review?: ServerReview;
    response?: 'approve' | 'revoke';
    view?: AppliedView;
    question: string;
    context: Snapshot[];
    images: string[];
    revisions?: (symbol | undefined)[];
}

interface Reply {
    review?: ServerReview;
    workflow?: WorkflowSummary;
    retryable?: boolean;
    retryView?: AppliedView;
    fallback?: boolean;
    pending?: PendingChoice;
    readings?: Metric[];
    queryResult?: QueryResult;
    draftPreview?: DraftJournalPreview;
    elapsed?: number;
    answer?: string;
    text?: string;
    card?: Card;
    decision?: string;
    model?: string;
    error?: string;
}

export interface Thread {
    id: number;
    reference?: string;
    customTitle?: string;
    guided?: GuidedDraft;
    draft: string;
    items: ContextItem[];
    images: string[];
    queue: Turn[];
    messages: (Omit<Turn, 'images' | 'view' | 'workflow'> & Reply & { imageCount: number })[];
    unread: boolean;
}

export function newThread(id: number): Thread {
    return { id, draft: '', items: [], images: [], queue: [], messages: [], unread: false };
}

export function enqueueActivity(
    thread: Thread,
    draft: GuidedDraft,
    label: string,
    threadId: string,
    turn: string,
): Thread {
    if (thread.guided !== draft || thread.items.length || thread.images.length) return thread;
    const reference = thread.reference ?? threadId;
    const activity = { thread: reference, turn, draft: structuredClone(draft) };
    return {
        ...thread,
        reference,
        draft: '',
        guided: undefined,
        queue: [...thread.queue, { activity, question: label, context: [], images: [] }],
    };
}

function plainConversation(question: string) {
    const single = question
        .replace(/^(?:please|hi|hey|hello),?\s+/i, '')
        .replace(/,\s*(?:please|thanks|thank you)[?.!]*$/i, '');
    if (/^(?:hi|hello|hey|thanks|thank you|help|choose|what can you do|how are you)[!.? ]*$/i.test(question))
        return true;
    const help = /^(?:where (?:do i|can i|to) (?:find|see|open|locate)|how (?:do i|can i|to)|explain how to)\b/i;
    const definition =
        /^(?:what is (?:a|an) .+|what does .+ mean|explain what .+ (?:means|is)|explain how .+ works)[?.!]*$/i;
    const scoped = /\b(?:activity|balance|transactions?|totals?)\s+(?:for|in|of|from|on|during|as of|this|last)\b/i;
    return (
        (help.test(single) || (definition.test(single) && !scoped.test(single))) &&
        /^[\p{L}\p{N} '&-]+[?.!]*$/u.test(single) &&
        !/\b(?:and|then|also|how much|calculate|sum|my|our|this month|last month|can you|could you|please show)\b/i.test(
            question,
        )
    );
}

export function enqueue(
    thread: Thread,
    available: Map<string, ContextItem>,
    view?: AppliedView,
    ids: { thread: string; turn: string } = { thread: crypto.randomUUID(), turn: crypto.randomUUID() },
): Thread {
    const question = thread.draft.trim();
    if (!canSend(thread.draft) || thread.items.some((item) => changed(item, available.get(item.id)))) return thread;
    const revisions = thread.items.map((item) => (item.keep ? undefined : item.revision));
    const attached = thread.items.length || thread.images.length;
    const reference = thread.reference ?? ids.thread;
    const previous = thread.messages.at(-1)?.readings;
    const hint = questionView(view && structuredClone(view), question);
    const scope =
        !thread.queue.length && previous?.length === 1 && /\b(?:same|previous|that|it|those)\b/i.test(question)
            ? previous[0].scope
            : undefined;
    const request: QuestionRequest | undefined =
        !attached && !plainConversation(question)
            ? {
                  thread: reference,
                  turn: ids.turn,
                  message: { kind: 'question', question, view: hint, scope },
              }
            : undefined;
    const turn: Turn = {
        request,
        revisions,
        question,
        context: thread.items.map(snapshot),
        images: thread.images,
        view: view && structuredClone(view),
    };
    if (attached) {
        const kind = attachmentRoute(question, thread.items);
        if (kind) turn.source = { kind, id: ids.turn };
    }
    return { ...thread, reference, draft: '', items: [], images: [], queue: [...thread.queue, turn] };
}

export function waitingForSource(turn: Turn) {
    return turn.source?.kind === 'choose' || turn.source?.kind === 'books';
}

export function chooseSource(thread: Thread, turn: Turn, source: 'attachment' | 'books'): Thread {
    if (thread.queue[0] !== turn || turn.source?.kind !== 'choose') return thread;
    const next: Turn = {
        question: turn.question,
        source: { kind: source, id: turn.source.id },
        context: source === 'attachment' ? turn.context : [],
        images: source === 'attachment' ? turn.images : [],
        revisions: source === 'attachment' ? turn.revisions : undefined,
    };
    return { ...thread, queue: [next, ...thread.queue.slice(1)] };
}

export function chooseRead(thread: Thread, turn: Turn, operation: string, runnable: string[]): Thread {
    if (
        thread.queue[0] !== turn ||
        turn.source?.kind !== 'books' ||
        !thread.reference ||
        operation === 'codemode.query' ||
        !runnable.includes(operation)
    )
        return thread;
    const request: QuestionRequest = {
        thread: thread.reference,
        turn: turn.source.id,
        expected: operation,
        message: { kind: 'operation', operation, metric_version: 1, fields: {} },
    };
    return { ...thread, queue: [{ ...turn, source: undefined, request }, ...thread.queue.slice(1)] };
}

export function answerChoice(thread: Thread, turn: Turn, answer: Tag | string): Thread {
    const { request, pending } = turn;
    if (thread.queue[0] !== turn || !request || !pending) return thread;
    let next: QuestionRequest;
    if ('operations' in pending) {
        if (typeof answer !== 'string' || !pending.operations.some((id) => id === answer)) return thread;
        next = {
            ...request,
            expected: answer,
            message: {
                kind: 'operation',
                operation: answer,
                metric_version: 1,
                // Compound questions can name a different record or period for each operation.
                fields: /^activity[?.!]*$/i.test(turn.question) ? choiceFields(answer, turn.view) : {},
            },
        };
    } else {
        if (typeof answer === 'string' || !pending.missing.some((field) => field === answer.name)) return thread;
        next = {
            ...request,
            expected: pending.operation,
            selected: [...(request.selected ?? []).filter((t) => t.name !== answer.name), answer],
            message: { kind: 'resume', draft: pending.draft, fields: { [answer.name]: answer.value } },
        };
    }
    return { ...thread, queue: [{ ...turn, request: next, pending: undefined }, ...thread.queue.slice(1)] };
}

function attachmentReply(turn: Turn, answer?: string) {
    if (answer) {
        const parsed = parseReply(answer, turn.context);
        const card = parsed.card;
        if (
            card?.type === 'Approval' &&
            turn.context.some(
                (item, i) =>
                    turn.revisions?.[i] &&
                    item.kind === 'Draft field' &&
                    item.data.status === 'unsaved draft' &&
                    item.label === card.field,
            )
        )
            return parsed;
    }
    return { text: answer };
}

export function finish(thread: Thread, turn: Turn, result: Reply): Thread {
    if (thread.queue[0] !== turn) return thread;
    if (result.review && (turn.activity || turn.request) && !turn.review)
        return { ...thread, queue: [{ ...turn, review: result.review }, ...thread.queue.slice(1)], unread: true };
    if (turn.request && result.pending)
        return { ...thread, queue: [{ ...turn, pending: result.pending }, ...thread.queue.slice(1)], unread: true };
    const message = {
        ...result,
        activity: turn.activity,
        request: turn.request,
        retryView: result.retryable ? turn.view : undefined,
        ...(turn.source?.kind === 'attachment'
            ? { ...attachmentReply(turn, result.answer), source: turn.source }
            : !turn.activity && !turn.request && result.answer
              ? parseReply(result.answer, turn.context)
              : {}),
        revisions: turn.revisions,
        question: turn.question,
        context: turn.context,
        imageCount: turn.images.length,
    };
    return {
        ...thread,
        messages: [...thread.messages, message],
        queue: thread.queue.slice(1),
        unread: true,
    };
}

export function respond(thread: Thread, turn: Turn, response: 'approve' | 'revoke'): Thread {
    if (thread.queue[0] !== turn || !turn.review || turn.response) return thread;
    return { ...thread, queue: [{ ...turn, response }, ...thread.queue.slice(1)] };
}

type Message = Thread['messages'][number];

export function enqueueCardAction(
    thread: Thread,
    result: Metric,
    action: CardAction,
    ids: { thread: string; turn: string } = { thread: crypto.randomUUID(), turn: crypto.randomUUID() },
): Thread {
    if (thread.queue.length) return thread;
    const reference = thread.reference ?? ids.thread;
    if (action === 'plan') {
        const workflow = workflowPlanRequest(result, reference, ids.turn);
        if (!workflow) return thread;
        return {
            ...thread,
            reference,
            queue: [
                ...thread.queue,
                { workflow, question: `Run plan for ${metricTitle(result)}`, context: [], images: [] },
            ],
        };
    }
    if (action === 'include_drafts') {
        const draft = includeDraftsDraft(result);
        if (!draft) return thread;
        const activity = { thread: reference, turn: ids.turn, draft };
        return {
            ...thread,
            reference,
            queue: [
                ...thread.queue,
                { activity, question: `Include drafts for ${metricTitle(result)}`, context: [], images: [] },
            ],
        };
    }
    const built = cardActionRequest(result, action, reference, ids.turn);
    if (!built) return thread;
    return {
        ...thread,
        reference,
        queue: [...thread.queue, { request: built.request, question: built.question, context: [], images: [] }],
    };
}

export function startWorkflow(thread: Thread, turn: Turn): Thread {
    if (thread.queue[0] !== turn || !turn.workflow || turn.workflow.started) return thread;
    return {
        ...thread,
        queue: [{ ...turn, workflow: { ...turn.workflow, started: true } }, ...thread.queue.slice(1)],
    };
}

export function cancelWorkflowTurn(thread: Thread, turn: Turn): Thread {
    if (thread.queue[0] !== turn || !turn.workflow) return thread;
    return finish(thread, turn, {
        workflow: {
            status: 'cancelled',
            steps: turn.workflow.steps.map((step, index) => ({
                index,
                operation: step.operation,
                label: step.label,
                detail: step.detail,
                status: 'cancelled',
            })),
        },
    });
}

export function readControl(thread: Thread, message: Message, runnable: string[]) {
    if (
        !thread.reference ||
        !thread.messages.includes(message) ||
        !runnable.length ||
        thread.queue.length ||
        thread.draft ||
        thread.guided ||
        thread.images.length ||
        thread.items.length
    )
        return;
    const { activity, request, readings } = message;
    if ((activity ?? request)?.thread !== thread.reference) return;
    if (readings?.length && readings.every((r) => editRead(r) !== undefined && runnable.includes(r.operation)))
        return 'Edit';
    if (activity && !activity.draft.actions.every((a) => runnable.includes(a.operation))) return;
    if (request?.expected && !runnable.includes(request.expected)) return;
    if (message.retryable && request?.message.kind !== 'resume') return 'Retry';
    if (message.fallback || (message.retryable && request?.message.kind === 'resume')) return 'Use guided chat';
}

export function reopenRead(thread: Thread, message: Message, runnable: string[], turn: string): Thread {
    const control = readControl(thread, message, runnable);
    if (!control) return thread;
    if (control === 'Edit' && message.readings) {
        const actions = message.readings.map(editRead).filter((a): a is NonNullable<typeof a> => a !== undefined);
        if (actions.length !== message.readings.length) return thread;
        return { ...thread, draft: '!', guided: { active: 0, actions } };
    }
    if (control === 'Use guided chat') return { ...thread, draft: '!' };
    const { activity, request, question } = message;
    if (!turn || turn === (activity ?? request)?.turn) return thread;
    return {
        ...thread,
        queue: [
            {
                question,
                context: [],
                images: [],
                view: message.retryView,
                activity: activity && { ...activity, turn },
                request: request && { ...request, turn },
            },
        ],
    };
}

export function decide(thread: Thread, index: number, decision: string, answer?: string): Thread {
    const message = thread.messages[index];
    if (!message?.card || message.decision) return thread;
    const messages = thread.messages.map((m, i) => (i === index ? { ...m, decision } : m));
    if (!answer || message.card.type !== 'Choice') return { ...thread, messages };
    const raw = `${message.card.question} ${answer}`;
    const turn = { question: isCommand(raw) ? `Choice: ${raw}` : raw, context: [], images: [] };
    return { ...thread, messages, queue: [...thread.queue, turn] };
}

export function stop(thread: Thread): Thread {
    return {
        ...thread,
        queue: [],
        messages: [
            ...thread.messages,
            ...thread.queue.map(({ question, context, images, activity }) => ({
                activity,
                question,
                context,
                imageCount: images.length,
                error: 'Stopped',
            })),
        ],
    };
}

export function history(thread: Thread) {
    return thread.messages
        .filter(
            ({ answer, activity, readings, source }) =>
                !activity && !readings && !source && answer && new TextEncoder().encode(answer).length <= 16_384,
        )
        .slice(-4)
        .map(({ question, context, answer }) => ({ question, context, answer }));
}

function comparesInvoiceLines(question: string) {
    // Both operands must be on the document. Never discard an unknown qualifier or extra clause.
    if (!/\b(?:invoice|receipt)\b/i.test(question)) return false;
    const operands = question
        .toLowerCase()
        .replace(/\s+/g, ' ')
        .replace(/^(?:please )?(?:does|do|compare|check|verify) (?:if |whether )?/, '')
        .replace(/[?.!]+$/, '')
        .split(/ (?:match(?:es)?|equal|agree with|against|with|to|versus) /);
    if (operands.length !== 2) return false;
    const [left, right] = operands.map((part) =>
        part
            .replace(/\b(?:on |in |of )?(?:the |this )?(?:attached )?(?:invoice|receipt)\b/g, '')
            .replace(/\b(?:the|its|printed|shown|listed)\b/g, '')
            .replace(/\s+/g, ' ')
            .trim(),
    );
    const total = /^(?:grand )?total$/;
    const lines = /^line[ -]items$/;
    return (total.test(left) && lines.test(right)) || (lines.test(left) && total.test(right));
}

function attachmentRoute(question: string, items: ContextItem[]): 'mixed' | 'choose' | undefined {
    if (comparesInvoiceLines(question)) return;
    const edit =
        /^(?:change|edit|proofread|find typos in) (?:the|this) draft (description|reference)(?: and suggest a replacement)?[?.!]*$/i.exec(
            question,
        );
    if (edit && items.some((item) => editableField(item) && item.label.toLowerCase() === edit[1].toLowerCase())) return;
    // A record name alone isn't a second source: statements also list accounts and transactions.
    const externalTarget =
        /\b(?:books|workspace|ledger|posted|activity|in (?:the )?register|in cash|spent|spending)\b/i;
    const record =
        /\b(?:register|(?:checking|bank|cash|savings|my|our) accounts?|(?:my|our|any|account) transactions?|(?:transactions?|entries|payments?|deposits?) (?:in|from|for|on|under|recorded in)|journal entries|(?:bank|cash|account) balances?)\b/i;
    const comparison =
        /\b(?:compar(?:e[sd]?|ing)|verif(?:y|ies|ying)|against|versus|vs|match(?:es|ed|ing)?|agree[sd]?|equal(?:s|ed|ing)?|differ(?:s|ed|ence)?|reconcil(?:e[sd]?|ing)|same as|consistent with|higher than|lower than|more than|less than|lines? up with|ties? out to)\b|=/i;
    const paymentLookup =
        /\b(?:did (?:i|we) pay|have (?:i|we) (?:already )?paid|pay .+ again|was .+ settled|has .+ cleared)\b/i;
    const document =
        /\b(?:invoices?|receipts?|files?|documents?|attachments?|images?|photos?|screenshots?|statements?)\b/i;
    const local =
        /^(?:(?:explain|read|summarize|describe|transcribe)(?: (?:this|the attached)(?: (?:invoice|receipt|statement|image|file|document))?)?|compare these two (?:invoices|receipts))[?.!]*$/i;
    if (local.test(question)) return;
    // A source qualifier can apply to the entire question, not just its nearest operand.
    const documentScope =
        /\b(?:pages?|pp|sections?|columns?|rows?|lines?)\s+(?:\d+|one|two|three|four|[a-z])\b|\b(?:first|second|last|next|previous) (?:page|section|column|row)\b/i;
    const explicitSource =
        /\b(?:using|from|based on|according to|within) (?:only|just) (?:this |the |my )?(?:attached )?(?:statements?|receipts?|invoices?|documents?|images?|attachments?)\b/i;
    const sides = question.split(comparison).flatMap((part) => part.split(/\b(?:with|to|and|between|using)\b/i));
    const separateRecord =
        document.test(question) &&
        !explicitSource.test(question) &&
        sides.some((side) => record.test(side) && !document.test(side) && !documentScope.test(side));
    if (
        (comparison.test(question) && (externalTarget.test(question) || separateRecord)) ||
        (document.test(question) &&
            (paymentLookup.test(question) ||
                /\b(?:posted|workspace|books|activity|excluding this|find .+ in the register)\b/i.test(question)))
    )
        return 'mixed';

    // Only self-contained document prompts bypass the choice. Do not infer the source from dates or punctuation.
    const printed =
        /^(?:what(?: is)?|read|show) (?:the )?(?:printed )?(?:total|balance|amount) (?:is )?(?:(?:printed|shown) )?(?:on|in) (?:this|the|the attached) (?:invoice|receipt|statement|image|screenshot)[?.!]*$/i;
    if (printed.test(question)) return;
    return 'choose';
}

export async function ask(slug: string, thread: Thread, signal: AbortSignal): Promise<Reply> {
    const turn = thread.queue[0];
    const { question, context, images, activity, request, pending, source } = turn;
    if (turn.review) {
        const ref = activity ?? request;
        if (!ref || !turn.response) return { error: 'Waiting for your decision.' };
        return submitReview(slug, ref, turn.review, turn.response, signal);
    }
    if (pending || waitingForSource(turn)) return { error: 'Waiting for your choice.' };
    if (turn.workflow) {
        if (!turn.workflow.started) return { error: 'Waiting to start plan.' };
        return runWorkflow(slug, turn.workflow, signal);
    }
    if (activity) return readActivity(slug, activity, signal);
    if (isCommand(question)) return { error: 'Slash commands cannot be sent to AI chat.' };
    if (request) return readQuestion(slug, request, signal);
    if (source?.kind === 'mixed') return { error: 'Ask for activity separately from attachments.' };
    const response = await fetch(workspacePath(slug, '/assistant/messages'), {
        method: 'POST',
        signal,
        headers: getJsonHeaders(),
        body: JSON.stringify({ question, context, images, history: source ? [] : history(thread) }),
    });
    if (response.status === 429) return { error: 'Too many requests. Try again in a minute.' };
    if (response.status === 422) return { error: 'Check the question and attachment sizes, then try again.' };
    if (!response.ok) return { error: 'Could not send. Check your workspace access and try again.' };
    const reply = await response.json();
    if (typeof reply.answer === 'string' && reply.answer.trim()) return { answer: reply.answer, model: reply.model };
    const errors: Record<string, string> = {
        unconfigured: `Ask an admin to set a default ${thread.queue[0].images.length ? 'vision' : 'text'} model in AI settings.`,
        budget: 'The workspace AI budget is exhausted.',
        auth: 'Ask an admin to check the AI connection.',
        rate_limited: 'The AI provider is busy. Try again shortly.',
    };
    return { error: errors[reply.error] ?? 'The AI provider could not answer. Try again.' };
}
