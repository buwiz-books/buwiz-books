import { parseReply, type Card } from './catalog';
import { getJsonHeaders } from '@/lib/csrf';
import { workspacePath } from '@/types/books';
import { changed, snapshot, type ContextItem, type Snapshot } from './api';
import type { AppliedView, GuidedDraft, Tag } from './tokens';
import {
    choiceFields,
    questionView,
    readActivity,
    readQuestion,
    type ActivityRequest,
    type Metric,
    type PendingChoice,
    type QuestionRequest,
} from './activity';

export const questionLimit = 4000;

export function isCommand(draft: string) {
    return /^[!/]/.test(draft.trimStart());
}

export function canSend(draft: string) {
    return draft.length <= questionLimit && draft.trim().length > 0 && !isCommand(draft);
}

interface Turn {
    activity?: ActivityRequest;
    request?: QuestionRequest;
    pending?: PendingChoice;
    view?: AppliedView;
    question: string;
    context: Snapshot[];
    images: string[];
    revisions?: (symbol | undefined)[];
}

interface Reply {
    pending?: PendingChoice;
    readings?: Metric[];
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
    guided?: GuidedDraft;
    draft: string;
    items: ContextItem[];
    images: string[];
    queue: Turn[];
    messages: (Omit<Turn, 'images' | 'view'> & Reply & { imageCount: number })[];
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
        /^[\p{L}\p{N} '-]+[?.!]*$/u.test(single) &&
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
    return { ...thread, reference, draft: '', items: [], images: [], queue: [...thread.queue, turn] };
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

export function finish(thread: Thread, turn: Turn, result: Reply): Thread {
    if (thread.queue[0] !== turn) return thread;
    if (turn.request && result.pending)
        return { ...thread, queue: [{ ...turn, pending: result.pending }, ...thread.queue.slice(1)], unread: true };
    const message = {
        ...result,
        activity: turn.activity,
        ...(!turn.activity && !turn.request && result.answer ? parseReply(result.answer, turn.context) : {}),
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
            ({ answer, activity, readings }) =>
                !activity && !readings && answer && new TextEncoder().encode(answer).length <= 16_384,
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

function needsSeparateRead(question: string) {
    // An attachment can be the source of a printed figure, never of a verified Books read.
    const read =
        /\b(?:activity|posted|ledger|register|workspace|books|reconcile|category total|total transactions|how much in|calculate|sum)\b/i;
    const payment = /\b(?:pay|paid|settle|settled|payment received|cleared|clearing)\b/i;
    const printedStatus = /\b(?:marked|stamped|labelled|labeled|printed|amount)(?: as)? (?:paid|settled|cleared)\b/gi;
    const dueDate =
        /^(?:what date|when|by when) (?:do (?:i|we) (?:need|have) to|(?:must|should) (?:i|we)) pay (?:this|the attached) invoice(?: by)?[?.!]*$/i;
    if (read.test(question) || (payment.test(question.replace(printedStatus, '')) && !dueDate.test(question)))
        return true;
    if (comparesInvoiceLines(question)) return false;
    const amount =
        /\b(?:total balances?|totals?|balances?|how much|spent|spending|net (?:change|movement)|turnover|inflows?|outflows?)\b/i;
    const savedDraft =
        /\bdrafts\b|\bdraft (?:for|transactions?|entries|entry|journals?)\b|\b(?:find|locate|look up|show|open|get|list) (?:the |a |my |our )?draft\b/i;
    if (savedDraft.test(question) || (/\bdraft\b/i.test(question) && amount.test(question))) return true;
    const compare = /\b(?:compare|verify|check|against|versus|match(?:es)?|agree|equal|differ)\b/i;
    if (!amount.test(question))
        return compare.test(question) && /\b(?:accounts?|categor(?:y|ies)|journals?|transactions?)\b/i.test(question);
    const document =
        /\b(?:invoices?|receipts?|files?|documents?|attachments?|images?|photos?|screenshots?|snapshots?|statements?)\b/i;
    if (amount.test(question.replace(amount, '')) || /\bbalance for\b/i.test(question)) return true;
    const otherSource = /\b(?:and|then|also|our|we|my|spent|spending|last|this (?:month|year|quarter))\b|[,;?!].*\w/i;
    const single = question
        .replace(/(\d), (?=\d{4}\b)/g, '$1 ')
        .replace(/(\bas of [\w /-]+),\s*(?=what (?:\w+ )?(?:balance|total)\b)/i, '$1 ')
        .replace(/['’]s\b/gi, '')
        .replace(/\bprinted total (?:excluding|without) (?:vat|tax)\b/gi, 'printed total');
    const source = document.exec(single);
    if (!source || compare.test(single) || otherSource.test(single)) return true;
    // Require the document to be the source, not just a date reference or an excluded invoice.
    const before = single.slice(0, source.index).trimEnd();
    const after = single.slice(source.index + source[0].length).trimStart();
    const fromDocument = /\b(?:on|in|from|of|per)(?: (?:this|the|that))?(?: attached)?$/i.test(before);
    const documentReports = /^(?:shows?|lists?|reports?|displays?|totals?|balances?)\b/i.test(after);
    if (!fromDocument && !documentReports) return true;
    if (/\b(?:as of (?:the )?(?:date|day)|except|exclude|excluding|ignore|ignoring|without)\b/i.test(single))
        return true;
    return /\bfor\b/i.test(after) || /\bfor\b.*\b(?:account|category|journals?|transactions?)\b/i.test(single);
}

export async function ask(slug: string, thread: Thread, signal: AbortSignal): Promise<Reply> {
    const { question, context, images, activity, request, pending } = thread.queue[0];
    if (pending) return { error: 'Waiting for your choice.' };
    if (activity) return readActivity(slug, activity, signal);
    if (isCommand(question)) return { error: 'Slash commands cannot be sent to AI chat.' };
    if (request) return readQuestion(slug, request, signal);
    if ((context.length || images.length) && needsSeparateRead(question))
        return { error: 'Ask for activity separately from attachments.' };
    const response = await fetch(workspacePath(slug, '/assistant/messages'), {
        method: 'POST',
        signal,
        headers: getJsonHeaders(),
        body: JSON.stringify({ question, context, images, history: history(thread) }),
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
