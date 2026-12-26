import { parseReply, withoutUnfinishedCard, type Card } from './catalog';
import { getJsonHeaders } from '@/lib/csrf';
import { workspacePath } from '@/types/books';
import {
    aiRefusal,
    aiFailed,
    aiSetup,
    changed,
    editableField,
    refusal,
    snapshot,
    type AiSetup,
    type ContextItem,
    type Snapshot,
} from './api';
import { startsFromPicker, type Calendar, type TmpOperation } from './operations';
import type { AppliedView, GuidedDraft, Tag } from './tokens';
import {
    cardActionRequest,
    choiceFields,
    editRead,
    includeDraftsDraft,
    metricTitle,
    previewDraftJournal,
    questionView,
    readActivity,
    readQuestion,
    runExploratoryQuery,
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

interface Attachments {
    items: ContextItem[];
    images: string[];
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
    items?: ContextItem[];
    images: string[];
    /** Attachments that are not sent, so that they can go back to the composer. */
    kept?: Attachments;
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
    /** The model stopped before the answer was complete. */
    truncated?: boolean;
    card?: Card;
    decision?: string;
    model?: string;
    error?: string;
    setup?: AiSetup;
}

export interface Thread {
    id: number;
    reference?: string;
    customTitle?: string;
    guided?: GuidedDraft;
    draft: string;
    items: ContextItem[];
    images: string[];
    /** New pictures are on their way to the composer. */
    preparing?: boolean;
    queue: Turn[];
    messages: (Omit<Turn, 'images' | 'view' | 'workflow'> & Reply & { imageCount: number })[];
    unread: boolean;
}

type Message = Thread['messages'][number];

export function newThread(id: number): Thread {
    return { id, draft: '', items: [], images: [], queue: [], messages: [], unread: false };
}

/** The thread with this id or server reference. The list is never empty, so one can always be shown. */
export function pickThread(threads: Thread[], wanted: number | string) {
    return threads.find((t) => t.id === wanted || t.reference === wanted) ?? threads[0];
}

/** Only a thread that is saved on the server has a title to change. */
export function canRename(thread: Thread, saved: { id: string }[]) {
    return saved.some((s) => s.id === thread.reference);
}

export function openThread(threads: Thread[], saved: Thread): Thread[] {
    return threads.some((t) => t.reference === saved.reference) ? threads : [...threads, saved];
}

/** Changes one thread. A thread that was deleted meanwhile does not come back. */
export function updateThread(threads: Thread[], id: number, change: (thread: Thread) => Thread): Thread[] {
    return threads.map((t) => (t.id === id ? change(t) : t));
}

export function dropThread(threads: Thread[], id: number, spare: number): Thread[] {
    const others = threads.filter((t) => t.id !== id);
    return others.length ? others : [newThread(spare)];
}

export function removeSaved(threads: Thread[], reference: string, spare: number): Thread[] {
    const others = threads.filter((t) => t.reference !== reference);
    return others.length ? others : [newThread(spare)];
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

/** Whether the question is about the last result, so that Books needs its scope. */
function followsUp(question: string) {
    if (/\b(?:same|previous|that|it|those)\b/i.test(question)) return true;
    // These words also stand in full questions and in account names. Alone, they can only mean the last result.
    return /^(?:please )?(?:why (?:is this )?lower|(?:why did this|what did) change|what changed|compare(?: periods| (?:to|with) last (?:month|quarter|year))?|(?:(?:show(?: me)?|what (?:is|are)|who are) )?(?:the )?(?:break ?down(?: scope)?|top contributors))(?:,? please)?[?.!]*$/i.test(
        question,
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
    const scope = !thread.queue.length && previous?.length === 1 && followsUp(question) ? previous[0].scope : undefined;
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
        items: attached ? thread.items : undefined,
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
        items: source === 'attachment' ? turn.items : undefined,
        images: source === 'attachment' ? turn.images : [],
        revisions: source === 'attachment' ? turn.revisions : undefined,
        kept: source === 'books' ? { items: turn.items ?? [], images: turn.images } : undefined,
    };
    return { ...thread, queue: [next, ...thread.queue.slice(1)] };
}

export function chooseRead(thread: Thread, turn: Turn, operation: TmpOperation, runnable: string[]): Thread {
    if (
        thread.queue[0] !== turn ||
        turn.source?.kind !== 'books' ||
        !thread.reference ||
        !startsFromPicker(operation) ||
        !runnable.includes(operation.id)
    )
        return thread;
    const request: QuestionRequest = {
        thread: thread.reference,
        turn: turn.source.id,
        expected: operation.id,
        message: { kind: 'operation', operation: operation.id, metric_version: 1, fields: {} },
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

function attachmentReply(turn: Turn, { answer, truncated }: Reply) {
    if (answer) {
        const parsed = parseReply(answer, turn.context, truncated);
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
    return { text: answer && truncated ? withoutUnfinishedCard(answer) : answer };
}

/** Nothing may replace what the user has in the composer. */
function composerInUse({ draft, items, images, preparing }: Thread) {
    return !!draft.trim() || items.length > 0 || images.length > 0 || !!preparing;
}

export function finish(thread: Thread, turn: Turn, result: Reply): Thread {
    if (thread.queue[0] !== turn) return thread;
    if (result.review && (turn.activity || turn.request) && !turn.review)
        return { ...thread, queue: [{ ...turn, review: result.review }, ...thread.queue.slice(1)], unread: true };
    if (turn.request && result.pending)
        return { ...thread, queue: [{ ...turn, pending: result.pending }, ...thread.queue.slice(1)], unread: true };
    const attached = turn.kept ?? { items: turn.items ?? [], images: turn.images };
    const failed = !!result.error && (attached.items.length > 0 || attached.images.length > 0);
    // Retry and guided chat need an empty composer.
    const restored = failed && !result.retryable && !result.fallback && !composerInUse(thread);
    const message = {
        ...result,
        activity: turn.activity,
        request: turn.request,
        retryView: result.retryable ? turn.view : undefined,
        ...(turn.source?.kind === 'attachment'
            ? { ...attachmentReply(turn, result), source: turn.source }
            : !turn.activity && !turn.request && result.answer
              ? parseReply(result.answer, turn.context, result.truncated)
              : {}),
        revisions: turn.revisions,
        question: turn.question,
        context: turn.context,
        imageCount: turn.images.length,
        kept: failed && !restored ? attached : undefined,
    };
    return {
        ...thread,
        ...(restored ? { draft: turn.question, ...attached } : {}),
        messages: [...thread.messages, message],
        queue: thread.queue.slice(1),
        unread: true,
    };
}

export function canPutBack(thread: Thread, message: Message) {
    return !!message.kept && thread.messages.includes(message) && !composerInUse(thread);
}

/** Puts a failed question and its attachments back in the empty composer. */
export function putBack(thread: Thread, message: Message): Thread {
    if (!canPutBack(thread, message)) return thread;
    return {
        ...thread,
        draft: message.question,
        ...message.kept,
        messages: thread.messages.map((m) => (m === message ? { ...m, kept: undefined } : m)),
    };
}

export interface FormValues {
    runYear: number | '';
    runMonth: number | '';
    queryFrom: string;
    queryTo: string;
    draftDate: string;
    draftDescription: string;
    draftAmount: string;
}

/** Dates start on the workspace calendar. What was never entered stays empty. */
export function formDefaults(calendar?: Calendar): FormValues {
    const today = calendar?.today ?? '';
    const [year, month] = today.split('-').map(Number);
    return {
        runYear: year || '',
        runMonth: month || '',
        queryFrom: today && `${today.slice(0, 7)}-01`,
        queryTo: today,
        draftDate: today,
        draftDescription: '',
        draftAmount: '',
    };
}

const connectionLost = 'Connection lost. Try again.';

export async function previewReply(...request: Parameters<typeof previewDraftJournal>): Promise<Reply> {
    try {
        const { preview, error } = await previewDraftJournal(...request);
        return { draftPreview: preview, error };
    } catch {
        return { error: connectionLost };
    }
}

export async function queryReply(...request: Parameters<typeof runExploratoryQuery>): Promise<Reply> {
    try {
        return await runExploratoryQuery(...request);
    } catch {
        return { error: connectionLost };
    }
}

/** Adds the reply to a form. The reference that the thread already has always stays. */
export function addReply(thread: Thread, question: string, reply: Reply, reference?: string): Thread {
    return {
        ...thread,
        reference: thread.reference ?? reference,
        messages: [...thread.messages, { ...reply, question, context: [], imageCount: 0 }],
        unread: false,
    };
}

export function sourceNote({ source, answer, activity, request }: Message) {
    if (source?.kind === 'attachment') return 'Attachment only · Not verified by Books';
    if (answer && !activity && !request) return 'AI answer · Not verified by Books';
}

function readingWords(reading: Metric) {
    const name = metricTitle(reading);
    const [metric] = reading.metrics;
    if (!metric) return name;
    if ('net' in metric && metric.net) return `${name}: ${reading.currency} ${metric.net}`;
    if ('delta' in metric && metric.delta) return `${name}: ${reading.currency} ${metric.delta}`;
    if ('total' in metric && metric.total) return `${name}: ${reading.currency} ${metric.total}`;
    if ('amount' in metric && metric.amount) return `${name}: ${reading.currency} ${metric.amount}`;
    if ('items' in metric && Array.isArray(metric.items) && metric.items[0]) {
        const top = metric.items[0] as { label?: string; amount?: string };
        if (top.label && top.amount) return `${name}: ${top.label} (${reading.currency} ${top.amount})`;
    }
    return name;
}

/** The newest answer in words. Each answer has its own key, also when the words are the same. */
export function spokenReply({ id, messages }: Thread) {
    const last = messages.at(-1);
    if (!last || last.error) return;
    const reading = last.readings?.[0];
    const text = last.text?.trim() || (reading && readingWords(reading));
    return text ? { key: `${id}:${messages.length}:${text}`, text } : undefined;
}

export const spokenProblems = {
    command: 'Not sent. Type a command instead of saying it.',
    upload: 'Not sent. Wait until the images are ready.',
    query: 'Not sent. Wait until the query is done.',
    stale: 'Not sent. Review the changed context first.',
    length: 'Not sent. Shorten your question to 4,000 characters.',
};

/** Why spoken words cannot be sent now. */
export function spokenProblem(
    words: string,
    now: { uploading: boolean; querying: boolean; stale: boolean },
): keyof typeof spokenProblems | undefined {
    if (isCommand(words)) return 'command';
    if (now.uploading) return 'upload';
    if (now.querying) return 'query';
    if (now.stale) return 'stale';
    if (!canSend(words)) return 'length';
}

/** What to read aloud now, given the key of the answer that was heard last. */
export function replyToRead(thread: Thread, heard: string) {
    if (thread.queue.length) return;
    const reply = spokenReply(thread);
    return reply?.key === heard ? undefined : reply;
}

/** The word that heads a Books answer. Only official readings are verified. */
export function readStatus({ error, queryResult, decision, readings }: Message) {
    if (error) return 'Not completed';
    if (queryResult) return 'Exploratory';
    if (decision) return readings ? 'Approved · Verified' : 'Denied';
    return 'Verified';
}

export function respond(thread: Thread, turn: Turn, response: 'approve' | 'revoke'): Thread {
    if (thread.queue[0] !== turn || !turn.review || turn.response) return thread;
    return { ...thread, queue: [{ ...turn, response }, ...thread.queue.slice(1)] };
}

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

/** Why a message has no answer, for this person: with the way on that they really have. */
export function shownError({ error, setup }: Message, runnable: string[], managesAi: boolean) {
    if (setup === 'turned_off') return runnable.length ? `${error} Guided chat still works.` : error;
    return setup && managesAi ? `Choose a ${setup} model in AI settings.` : error;
}

export function readControl(thread: Thread, message: Message, runnable: string[]) {
    if (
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
    const asked = (activity ?? request)?.thread;
    if (asked ? asked !== thread.reference : !message.fallback) return;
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
    const [turn] = thread.queue;
    const rest = turn?.workflow ? cancelWorkflowTurn(thread, turn) : thread;
    return {
        ...rest,
        queue: [],
        messages: [
            ...rest.messages,
            ...rest.queue.map(({ question, context, images, activity }) => ({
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
    const refused = refusal(response);
    if (refused) return { error: refused };
    if (response.status === 422) return { error: 'Check the question and attachment sizes, then try again.' };
    if (response.status === 503) return { error: 'Books could not answer in time. Try again.' };
    if (!response.ok) return { error: 'Could not send. Check your workspace access and try again.' };
    const reply = await response.json();
    if (typeof reply.answer === 'string' && reply.answer.trim())
        return { answer: reply.answer, model: reply.model, truncated: reply.truncated === true };
    const model = images.length ? 'vision' : 'text';
    return {
        error: aiRefusal(reply.error, model) ?? aiFailed,
        setup: aiSetup(reply.error, model),
        fallback: reply.error === 'turned_off' || undefined,
    };
}
