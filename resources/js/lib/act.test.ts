import { readdirSync, readFileSync } from 'node:fs';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ActView, Answer, Blanks, Receipt } from '@/types/act';
import { storageOf } from './testStorage';
import { Act, LOOK_AFTER_MS, type ActOptions, type Filling } from './act';
import { WAIT_MS } from './askPage';
import { markSignOut } from './mayKeep';

const KEEP_AS = 'books.act.1:1:carinderia:cost.save';
const TYPED: Blanks = { what: 'Ice', amount: '90' };
const EMPTY: Blanks = { what: '', amount: '' };
const NEXT: Filling = { blanks: EMPTY, filledFrom: '' };

interface Sent {
    repeat_key: string;
    save: boolean;
    seen_hash: string | null;
    blanks: Blanks;
    answers: object;
}

/** What the server does with one request. */
type Reply = Answer | 'lost' | 'late' | { status: number; body: unknown; headers?: Record<string, string> };

const RECEIPT: Receipt = {
    id: 'receipt-1',
    action: 'cost.save',
    blanks: { what: 'Ice', amount: '90' },
    records: [{ type: 'cost', id: 'cost-1' }],
    created_at: '2027-01-18T12:00:00Z',
};
const READY: Answer = { answer: 'ready', currency: 'PHP', lines: [], seen_hash: 'hash-1' };
const DONE: Answer = { answer: 'done', receipt: RECEIPT };
const ALREADY_DONE: Answer = { answer: 'already_done', receipt: RECEIPT };
const OTHER_VALUES: Answer = {
    answer: 'refused',
    why: 'This was saved before, with other values. Nothing was changed.',
    receipt: RECEIPT,
};
const REFUSED: Answer = { answer: 'refused', why: 'This day is after today.' };
const ANOTHER_ONE: Answer = { answer: 'question', question: 'another_one', words: 'Is this another one?' };
const CLOSED_MONTH: Answer = { answer: 'question', question: 'closed_month', words: 'Write this today?' };
const LOOK_AGAIN: Answer = {
    answer: 'question',
    question: 'look_again',
    words: 'This is not what you saw before. Look at it, and save again.',
    currency: 'PHP',
    lines: [],
    seen_hash: 'hash-2',
};

let sent: Sent[];
let replies: Array<Reply | Promise<Reply>>;
let phone: Map<string, string>;
/** What the tab keeps that the person is in now. */
let tab: Map<string, string>;
let views: ActView[];

beforeEach(() => {
    vi.useFakeTimers();
    sent = [];
    replies = [];
    phone = new Map();
    tab = new Map();
    views = [];
    vi.stubGlobal(
        'localStorage',
        storageOf(() => phone),
    );
    vi.stubGlobal(
        'sessionStorage',
        storageOf(() => tab),
    );
    vi.stubGlobal('document', { querySelector: () => null, cookie: '' });
    vi.stubGlobal('fetch', async (_url: string, request: RequestInit) => {
        sent.push(JSON.parse(request.body as string) as Sent);
        const reply = await replies.shift();
        if (reply === undefined) throw new Error('One request too many');
        if (reply === 'lost') throw new TypeError('Failed to fetch');
        if (reply === 'late') {
            await new Promise((_, stop) =>
                setTimeout(() => stop(new DOMException('Too late', 'TimeoutError')), WAIT_MS),
            );
        }
        const { body, ...init } = typeof reply === 'object' && 'status' in reply ? reply : { status: 200, body: reply };
        return new Response(JSON.stringify(body), init);
    });
});

afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

function open(options: Partial<ActOptions> = {}): Act {
    const act = new Act({ url: '/w/carinderia/act', action: 'cost.save', blanks: EMPTY, keepAs: KEEP_AS, ...options });
    act.open((view) => views.push(view));
    return act;
}

/** A card with the ice on it, as the door showed it. */
async function openWithIce(): Promise<Act> {
    const act = open();
    replies.push(READY);
    act.change(TYPED);
    await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
    expect(act.view.shown?.seen_hash).toBe('hash-1');
    return act;
}

async function press(act: Act, ...next: Reply[]) {
    replies.push(...next);
    const pressed = act.press();
    await vi.advanceTimersByTimeAsync(WAIT_MS);
    await pressed;
}

/** A reload forgets everything but what the tab and the phone keep. */
async function reload(act: Act, reply: Reply): Promise<Act> {
    act.close();
    replies.push(reply);
    const again = open();
    await vi.advanceTimersByTimeAsync(0);
    return again;
}

const inTab = () => JSON.parse(tab.get(KEEP_AS) ?? 'null') as { key: string } | null;
const onPhone = () => [...phone.values()].map((card) => JSON.parse(card) as { key: string });

/**
 * What is true for one card, whatever the server answers: every request has the same key, nothing is saved that was not
 * shown, the tab holds the card until the receipt is on it, and the phone holds it exactly while it is locked.
 */
function assertOneCard(act: Act) {
    expect(new Set(sent.map((request) => request.repeat_key)).size).toBe(1);
    expect(sent.filter((request) => request.save && !request.seen_hash)).toEqual([]);
    expect(replies).toEqual([]);
    const { blanks, isLocked, says } = act.view;
    const card = { key: sent[0].repeat_key, blanks, isLocked };
    if (says?.kind === 'saved') expect(inTab()).toBeNull();
    else expect(inTab()).toMatchObject(card);
    expect(onPhone()).toMatchObject(isLocked ? [card] : []);
}

describe('the table of the answers', () => {
    const wrong = (status: number, message?: string): Reply => ({ status, body: { message } });
    const token = {
        status: 403,
        body: { message: 'CSRF token mismatch.' },
        headers: { 'X-CSRF-Error': 'token-mismatch' },
    };
    const NEEDS_BLANK: Answer = { answer: 'needs_blank', blanks: [{ name: 'what', why: 'Fill this in.' }] };
    it.each<[string, Reply, object, 'shown' | 'hidden', 'locked'?]>([
        ['done', DONE, { kind: 'saved', how: 'done', receipt: RECEIPT, isPressed: true }, 'hidden'],
        [
            'already done',
            ALREADY_DONE,
            { kind: 'saved', how: 'already_done', receipt: RECEIPT, isPressed: true },
            'hidden',
        ],
        [
            'already taken back',
            { answer: 'already_taken_back', receipt: RECEIPT },
            { kind: 'saved', how: 'already_taken_back', receipt: RECEIPT, isPressed: true },
            'hidden',
        ],
        [
            'saved with other values',
            OTHER_VALUES,
            { kind: 'saved', how: 'other_values', receipt: RECEIPT, why: OTHER_VALUES.why, isPressed: true },
            'hidden',
        ],
        [
            'needs a blank',
            NEEDS_BLANK,
            { kind: 'needs_blank', blanks: [{ name: 'what', why: 'Fill this in.' }] },
            'hidden',
        ],
        ['another one?', ANOTHER_ONE, { kind: 'question', question: ANOTHER_ONE }, 'hidden'],
        ['a closed month', CLOSED_MONTH, { kind: 'question', question: CLOSED_MONTH }, 'hidden'],
        ['look again', LOOK_AGAIN, { kind: 'question', question: LOOK_AGAIN }, 'shown'],
        ['refused', REFUSED, { kind: 'refused', why: 'This day is after today.' }, 'hidden'],
        ['answer lost', 'lost', { kind: 'no_answer' }, 'shown', 'locked'],
        ['answer late', 'late', { kind: 'no_answer' }, 'shown', 'locked'],
        ['the server failed', wrong(500), { kind: 'no_answer' }, 'shown', 'locked'],
        ['a page of the network', { status: 200, body: '<html>' }, { kind: 'no_answer' }, 'shown', 'locked'],
        ['401', wrong(401, 'Unauthenticated.'), { kind: 'signed_out' }, 'shown'],
        ['403 for the token of the page', token, { kind: 'signed_out' }, 'shown'],
        ['403', wrong(403, 'No right.'), { kind: 'stopped', why: 'No right.' }, 'shown'],
        ['409', wrong(409, 'It is being moved.'), { kind: 'stopped', why: 'It is being moved.' }, 'shown'],
        ['422', wrong(422, 'Unknown blank.'), { kind: 'stopped', why: 'Unknown blank.' }, 'shown'],
        ['422 without words', wrong(422), { kind: 'stopped', why: null }, 'shown'],
    ])('%s', async (_name, reply, says, lines, lock) => {
        const act = await openWithIce();
        await press(act, reply);

        expect(sent.map(({ save, seen_hash }) => [save, seen_hash])).toEqual([
            [false, null],
            [true, 'hash-1'],
        ]);
        expect(act.view.says).toEqual(says);
        expect(act.view.blanks).toEqual(TYPED);
        expect(act.view.busy).toBe(false);
        expect(act.view.shown !== null).toBe(lines === 'shown');
        expect(act.view.isLocked).toBe(lock === 'locked');
        assertOneCard(act);
    });

    it.each<[string, Reply, string, 'open' | 'locked']>([
        ['done', DONE, 'saved', 'open'],
        ['already done', ALREADY_DONE, 'saved', 'open'],
        ['already taken back', { answer: 'already_taken_back', receipt: RECEIPT }, 'saved', 'open'],
        ['saved with other values', OTHER_VALUES, 'saved', 'open'],
        ['refused', REFUSED, 'refused', 'open'],
        ['another one?', ANOTHER_ONE, 'question', 'open'],
        ['a closed month', CLOSED_MONTH, 'question', 'open'],
        ['look again', LOOK_AGAIN, 'question', 'open'],
        ['needs a blank', NEEDS_BLANK, 'no_answer', 'locked'],
        ['answer lost', 'lost', 'no_answer', 'locked'],
        ['answer late', 'late', 'no_answer', 'locked'],
        ['the server failed', wrong(500), 'no_answer', 'locked'],
        ['401', wrong(401), 'signed_out', 'locked'],
        ['403 for the token of the page', token, 'signed_out', 'locked'],
        ['403', wrong(403, 'No right.'), 'stopped', 'locked'],
        ['409', wrong(409, 'It is being moved.'), 'stopped', 'locked'],
        ['422', wrong(422, 'Unknown blank.'), 'stopped', 'locked'],
    ])('a locked card sends the same request again: %s', async (_name, reply, says, lock) => {
        const act = await openWithIce();
        await press(act, 'lost');
        // Also after a reload, whose own look finds nothing.
        const again = await reload(act, READY);
        for (const card of [again, await reload(again, 'lost')]) {
            const requests = sent.length;
            card.change({ amount: '95' });
            card.load({ blanks: EMPTY, filledFrom: '' });
            card.renew(NEXT);
            await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
            expect(sent).toHaveLength(requests);
            expect(card.view).toMatchObject({ blanks: TYPED, isLocked: true, says: { kind: 'no_answer' } });
            assertOneCard(card);
        }
        const card = await reload(again, 'lost');
        await press(card, reply);
        expect(sent.at(-1)).toEqual(sent[1]);
        expect(card.view.says?.kind).toBe(says);
        expect(card.view.isLocked).toBe(lock === 'locked');
        assertOneCard(card);
    });

    it.each<[string, Reply, 'open' | 'locked']>([
        ['the receipt', ALREADY_DONE, 'open'],
        ['other values', OTHER_VALUES, 'open'],
        ['ready', READY, 'locked'],
        ['refused', REFUSED, 'locked'],
        ['a question', ANOTHER_ONE, 'locked'],
        ['401', wrong(401), 'locked'],
    ])('the look after a reload opens a locked card only with the receipt: %s', async (_name, reply, lock) => {
        const act = await openWithIce();
        await press(act, 'lost');
        const again = await reload(act, reply);
        expect(again.view.isLocked).toBe(lock === 'locked');
        expect(again.view.says?.kind).toBe(lock === 'locked' ? 'no_answer' : 'saved');
        assertOneCard(again);
    });

    const actions: Array<[string, Partial<ActOptions>]> = [
        ...['cost.save', 'shop.save', 'day.close', 'day.rest'].map((action): [string, Partial<ActOptions>] => [
            action,
            { action, keepAs: `books.act.1:1:carinderia:${action}`, isEmpty: () => true },
        ]),
        // Its key is the receipt, so nothing is kept for it.
        ['undo', { action: 'undo', keepAs: undefined, ownKey: 'receipt-1' }],
    ];
    const receipts: Array<[string, Answer]> = [
        ['done', DONE],
        ['already done', ALREADY_DONE],
        ['refused, because it is saved', OTHER_VALUES],
    ];
    const rows = actions.flatMap(([action, options]) =>
        receipts.flatMap(([name, answer]) =>
            (['look', 'save'] as const).map((how) => ({ action, options, name, answer, how })),
        ),
    );
    it.each(rows)(
        'the receipt opens a locked card of $action, by its $how: $name',
        async ({ options, answer, how }) => {
            const opens = async (...next: Reply[]) => {
                replies.push(...next);
                const act = open({ blanks: TYPED, ...options });
                await vi.advanceTimersByTimeAsync(0);
                return act;
            };
            const isUndo = options.ownKey !== undefined;
            const first = await opens(...(isUndo ? [READY] : []));
            if (!isUndo) await press(first, READY);
            await press(first, 'lost');
            expect(first.view).toMatchObject({ isLocked: true, says: { kind: 'no_answer' } });
            expect(phone.size).toBe(isUndo ? 0 : 1);

            let act = first;
            if (how === 'save') {
                await press(act, answer);
            } else {
                act.close();
                act = await opens(answer);
            }
            expect(act.view).toMatchObject({ isLocked: false, busy: false, says: { kind: 'saved' } });
            if (answer === OTHER_VALUES) expect(act.view.says).toMatchObject({ why: OTHER_VALUES.why });
            expect(act.view.heard?.receipt).toEqual(RECEIPT);
            expect(tab.size + phone.size).toBe(0);

            act.close();
            const later = await opens(...(isUndo ? [ALREADY_DONE] : []));
            expect(later.view.isLocked).toBe(false);
            expect(later.view.says?.kind).toBe(isUndo ? 'saved' : undefined);
            if (!isUndo) expect(later.isUntouched).toBe(true);
        },
    );

    it.each<[string, Answer, object, string]>([
        ['another one', ANOTHER_ONE, { another_one: true }, 'hash-1'],
        ['a closed month', CLOSED_MONTH, { write_today: true }, 'hash-1'],
    ])('a question, then its answer: %s', async (_name, question, answers, hash) => {
        const act = await openWithIce();
        await press(act, question);
        replies.push(READY);
        await act.yes();
        expect(act.view.says).toEqual({ kind: 'check' });
        await press(act, DONE);

        expect(sent.slice(2).map((request) => [request.save, request.seen_hash, request.answers])).toEqual([
            [false, null, answers],
            [true, hash, answers],
        ]);
        assertOneCard(act);
    });

    it('look again, then its Save sends what is new on the card', async () => {
        const act = await openWithIce();
        await press(act, LOOK_AGAIN);
        replies.push(DONE);
        await act.yes();

        expect(sent.at(-1)).toMatchObject({ save: true, seen_hash: 'hash-2', answers: {} });
        assertOneCard(act);
    });

    it.each<[string, Answer, 'ends' | 'stays']>([
        ['another one?', ANOTHER_ONE, 'ends'],
        ['a closed month', CLOSED_MONTH, 'stays'],
        ['look again', LOOK_AGAIN, 'stays'],
    ])('No, and what becomes of the card: %s', async (_name, question, card) => {
        const act = await openWithIce();
        await press(act, question);
        act.no(NEXT);
        expect(act.view).toMatchObject({ blanks: card === 'ends' ? EMPTY : TYPED, says: null });
        if (card === 'stays') return assertOneCard(act);
        expect(phone.size).toBe(0);
        expect(act.isUntouched).toBe(true);
        act.close();
        expect(open().view.blanks).toEqual(EMPTY);
        await press(act, READY);
        expect(sent.at(-1)?.repeat_key).not.toBe(sent[0].repeat_key);
    });

    it('No to a question keeps the numbers, and a new number forgets the answer', async () => {
        const act = await openWithIce();
        await press(act, CLOSED_MONTH);
        act.no(NEXT);
        expect(act.view).toMatchObject({ blanks: TYPED, says: null });
        assertOneCard(act);

        await press(act, CLOSED_MONTH);
        replies.push(READY);
        await act.yes();
        replies.push(READY);
        act.change({ amount: '95' });
        await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
        expect(sent.at(-1)).toMatchObject({ save: false, blanks: { amount: '95' }, answers: {} });
    });
});

it('no answer keeps the key and the numbers', async () => {
    const act = await openWithIce();
    await press(act, 'lost');
    await press(act, 'late');
    await press(act, 'lost');
    expect(act.view).toMatchObject({ blanks: TYPED, says: { kind: 'no_answer' } });
    assertOneCard(act);

    const saves = sent.filter((request) => request.save);
    expect(saves).toHaveLength(3);
    expect(saves[2]).toEqual(saves[0]);

    await press(act, ALREADY_DONE);
    expect(act.view.says).toMatchObject({ kind: 'saved', how: 'already_done' });
    assertOneCard(act);
});

it('a reload before the answer sends the same key', async () => {
    const act = await openWithIce();
    replies.push('late');
    void act.press();
    const again = await reload(act, READY);
    expect(again.view).toMatchObject({ blanks: TYPED, says: { kind: 'no_answer' }, shown: { seen_hash: 'hash-1' } });
    await press(again, DONE);
    assertOneCard(again);
});

it('a kept card keeps what is on the card now', async () => {
    const act = open();
    act.change({ what: 'Ice', amount: '900' });
    await press(act, READY);
    await press(act, ANOTHER_ONE);
    act.change({ amount: '90' });
    const again = await reload(act, READY);
    expect(again.view).toMatchObject({ blanks: TYPED, isLocked: false });
    assertOneCard(again);
});

it('a locked card can be left after a second try without an answer', async () => {
    const failed: Reply = { status: 500, body: {} };
    const act = await openWithIce();
    await press(act, failed);
    expect(act.view).toMatchObject({ isLocked: true, canLeave: false });
    act.leave(NEXT);
    expect(act.view.blanks).toEqual(TYPED);

    await press(act, failed);
    expect(act.view).toMatchObject({ isLocked: true, canLeave: true });
    await press(act, failed);
    expect(act.view.canLeave).toBe(true);
    assertOneCard(act);

    act.leave(NEXT);
    expect(act.view).toMatchObject({
        blanks: EMPTY,
        busy: false,
        isLocked: false,
        canLeave: false,
        shown: null,
        says: null,
    });
    expect(phone.size).toBe(0);
    act.close();
    const again = open();
    expect(again.view.blanks).toEqual(EMPTY);

    replies.push(READY);
    act.change(TYPED);
    await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
    expect(sent.at(-1)?.repeat_key).not.toBe(sent[0].repeat_key);
});

it('an answer to the second try takes the way out away', async () => {
    const act = await openWithIce();
    await press(act, 'lost');
    await press(act, 'lost');
    await press(act, REFUSED);
    expect(act.view).toMatchObject({ isLocked: false, canLeave: false });
});

it('a save that landed before the reload comes back as the saved card', async () => {
    const act = await openWithIce();
    await press(act, 'lost');
    const again = await reload(act, ALREADY_DONE);
    expect(again.view.says).toMatchObject({ kind: 'saved', how: 'already_done' });
    expect(sent.at(-1)?.save).toBe(false);
    assertOneCard(again);
});

it('a new key comes only after done', async () => {
    const act = await openWithIce();
    act.next(NEXT);
    await press(act, REFUSED);
    act.next(NEXT);
    expect(act.view.blanks).toEqual(TYPED);
    replies.push(READY);
    act.change({ amount: '95' });
    await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
    await press(act, DONE);
    assertOneCard(act);

    act.next(NEXT);
    expect(act.view).toMatchObject({
        blanks: EMPTY,
        busy: false,
        isLocked: false,
        canLeave: false,
        shown: null,
        says: null,
    });
    replies.push(READY);
    act.change(TYPED);
    await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
    expect(new Set(sent.map((request) => request.repeat_key)).size).toBe(2);
});

it('numbers that are not saved stay for the next card', async () => {
    const act = await openWithIce();
    await press(act, OTHER_VALUES);
    act.next(NEXT);
    expect(act.view).toMatchObject({
        blanks: TYPED,
        busy: false,
        isLocked: false,
        canLeave: false,
        shown: null,
        says: null,
    });
});

it('a double tap sends one request', async () => {
    const act = await openWithIce();
    replies.push(DONE);
    await Promise.all([act.press(), act.press()]);
    await act.press();
    expect(sent.filter((request) => request.save)).toHaveLength(1);
    assertOneCard(act);
});

it('a press before the look shows it first', async () => {
    const act = open();
    act.change(TYPED);
    await press(act, READY);
    expect(sent).toHaveLength(1);
    expect(sent[0].save).toBe(false);
    expect(act.view).toMatchObject({ says: { kind: 'check' }, shown: { seen_hash: 'hash-1' } });
    await press(act, DONE);
    assertOneCard(act);
});

it('a look says nothing about a number that is half typed', async () => {
    const act = open();
    for (const reply of [REFUSED, ANOTHER_ONE, 'lost', { status: 401, body: {} }] as Reply[]) {
        replies.push(reply);
        act.change({ amount: '9' });
        await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
        expect(act.view).toMatchObject({ shown: null, says: null });
    }
    expect(phone.size).toBe(0);
});

describe('an answer replaces what the card said', () => {
    const NEEDS_BLANK: Answer = { answer: 'needs_blank', blanks: [{ name: 'what', why: 'Fill this in.' }] };
    const WHY = { kind: 'refused', why: 'This day is after today.' };
    const OTHER: Answer = { answer: 'refused', why: 'A cost is saved for this day.' };
    const BEFORE: Array<[string, Reply]> = [
        ['refused', REFUSED],
        ['needs_blank', NEEDS_BLANK],
        ['question', ANOTHER_ONE],
        ['no_answer', 'lost'],
        ['signed_out', { status: 401, body: {} }],
        ['stopped', { status: 403, body: { message: 'Not you.' } }],
    ];
    /** A press that looks gets the first answer, and then a look without a press the second one. */
    const looksAfter = async (first: Reply, second: Reply, options: Partial<ActOptions> = {}) => {
        const act = open(options);
        act.change(TYPED);
        await press(act, first);
        replies.push(second);
        act.look();
        await vi.advanceTimersByTimeAsync(0);
        return act;
    };

    it.each(BEFORE)('ready takes the sentence away: %s', async (kind, first) => {
        const act = await looksAfter(first, READY);
        expect(views.some(({ says }) => says?.kind === kind)).toBe(true);
        expect(act.view).toMatchObject({ busy: false, says: null, shown: { seen_hash: 'hash-1' } });
    });

    it.each(BEFORE)('another refusal takes its place: %s', async (_kind, first) => {
        const act = await looksAfter(first, OTHER);
        expect(act.view).toMatchObject({
            shown: null,
            says: { kind: 'refused', why: 'A cost is saved for this day.' },
        });
    });

    it.each<[string, Reply, Reply, object | null]>([
        ['the same refusal', REFUSED, REFUSED, WHY],
        ['the same blank', NEEDS_BLANK, NEEDS_BLANK, { kind: 'needs_blank' }],
        ['the same question', ANOTHER_ONE, ANOTHER_ONE, { kind: 'question' }],
        ['a blank after a refusal', REFUSED, NEEDS_BLANK, null],
        ['a question after a refusal', REFUSED, ANOTHER_ONE, null],
        ['a question after a blank', NEEDS_BLANK, CLOSED_MONTH, null],
        ['no answer, so the one before is the newest', REFUSED, 'lost', WHY],
    ])('a look that is not ready: %s', async (_name, first, second, says) => {
        const { view } = await looksAfter(first, second);
        expect(view.shown).toBeNull();
        if (says) expect(view.says).toMatchObject(says);
        else expect(view.says).toBeNull();
    });

    it('the receipt of another card takes it away on an evening', async () => {
        const act = await looksAfter(REFUSED, OTHER_VALUES, { action: 'day.close' });
        expect(act.view).toMatchObject({ blanks: TYPED, shown: null, says: null });
    });
});

it('an answer about older numbers does not count', async () => {
    const act = open();
    let answer = (_reply: Response) => {};
    vi.stubGlobal('fetch', () => new Promise<Response>((resolve) => (answer = resolve)));
    act.change(TYPED);
    await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
    act.change({ amount: '95' });
    answer(new Response(JSON.stringify(READY)));
    await vi.advanceTimersByTimeAsync(0);
    expect(act.view.shown).toBeNull();
});

it('an Undo has the ID of the receipt as its key, and the phone keeps nothing', async () => {
    const undo = new Act({
        url: '/w/carinderia/act',
        action: 'undo',
        blanks: { receipt: 'receipt-1' },
        ownKey: 'receipt-1',
    });
    replies.push(READY);
    undo.open(() => {});
    await vi.advanceTimersByTimeAsync(0);
    await press(undo, 'lost');
    await press(undo, { answer: 'already_done', receipt: { ...RECEIPT, action: 'undo' } });
    expect(sent.map((request) => request.repeat_key)).toEqual(['receipt-1', 'receipt-1', 'receipt-1']);
    expect(undo.view.says).toMatchObject({ kind: 'saved', how: 'already_done' });
    expect(phone.size).toBe(0);
});

describe('what the page has now', () => {
    const MONDAY = '2027-01-18';
    const TUESDAY = '2027-01-19';
    const typed = { ...TYPED, day: MONDAY, who_got_it: 'dodong' };
    const look = () => vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);

    it('only an untouched card follows the day, and the next one is untouched again', async () => {
        const fresh = (day: string): Filling => ({ blanks: { ...EMPTY, day }, filledFrom: '' });
        const act = open(fresh(MONDAY));
        act.renew(fresh(TUESDAY));
        expect(act.view.blanks.day).toBe(TUESDAY);
        act.renew(fresh(MONDAY));
        replies.push(READY);
        act.change(TYPED);
        await look();
        act.renew(fresh(TUESDAY));
        expect(act.view).toMatchObject({ blanks: { ...TYPED, day: MONDAY }, shown: { seen_hash: 'hash-1' } });
        await press(act, DONE);
        assertOneCard(act);
        act.next(fresh(MONDAY));
        act.renew(fresh(TUESDAY));
        expect(act.view.blanks).toEqual({ ...EMPTY, day: TUESDAY });
        await press(act, READY);
        act.renew(fresh(MONDAY));
        expect(act.view.blanks.day).toBe(TUESDAY);
    });

    it('a kept card stays on its day', async () => {
        const act = open({ blanks: { ...EMPTY, day: MONDAY } });
        replies.push(READY);
        act.change(TYPED);
        await look();
        await press(act, { status: 401, body: {} });
        expect(act.view.says).toEqual({ kind: 'signed_out' });

        const again = await reload(act, READY);
        again.renew({ blanks: { ...EMPTY, day: TUESDAY }, filledFrom: '' });
        expect(again.view.blanks).toEqual({ ...TYPED, day: MONDAY });
        replies.push(READY);
        again.change({ amount: '95' });
        await look();
        await press(again, DONE);
        expect(sent.at(-1)).toMatchObject({ save: true, blanks: { amount: '95', day: MONDAY } });
        assertOneCard(again);
    });

    it('a save before midnight whose answer comes after it is one cost', async () => {
        const act = open({ blanks: { ...typed, ...EMPTY } });
        replies.push(READY);
        act.change(TYPED);
        await look();
        await press(act, 'lost');
        expect(act.view.blanks).toEqual(typed);
        await press(act, ALREADY_DONE);
        expect(sent.at(-1)).toEqual(sent[1]);
        expect(act.view.says).toMatchObject({ kind: 'saved', how: 'already_done' });
        assertOneCard(act);
    });

    const CLOSED: Answer = { answer: 'refused', why: 'The books are closed until today. Open them first.' };
    const NEEDS_BLANK: Answer = { answer: 'needs_blank', blanks: [{ name: 'what', why: 'Fill this in.' }] };
    describe.each(['the first press', 'Save again'])('the answer is shown on the card that was sent: %s', (which) => {
        it.each<[string, Answer, string]>([
            ['done', DONE, 'saved'],
            ['already done', ALREADY_DONE, 'saved'],
            ['already taken back', { answer: 'already_taken_back', receipt: RECEIPT }, 'saved'],
            ['saved with other values', OTHER_VALUES, 'saved'],
            ['another one?', ANOTHER_ONE, 'question'],
            ['a closed month', CLOSED_MONTH, 'question'],
            ['look again', LOOK_AGAIN, 'question'],
            ['refused', CLOSED, 'refused'],
            ['needs a blank', NEEDS_BLANK, which === 'Save again' ? 'no_answer' : 'needs_blank'],
        ])('%s', async (_name, answer, says) => {
            const act = open({ blanks: { ...typed, ...EMPTY } });
            replies.push(READY);
            act.change(TYPED);
            await look();
            if (which === 'Save again') await press(act, 'lost');
            // The day is over.
            const arrives = () => act.renew({ blanks: { ...EMPTY, day: TUESDAY }, filledFrom: '' });
            arrives();
            await press(act, answer);
            arrives();
            await look();
            expect(act.view.says?.kind).toBe(says);
            expect(act.view.blanks).toEqual(typed);
            expect(sent.at(-1)).toMatchObject({ save: true, blanks: typed });
            assertOneCard(act);

            if (says !== 'question' && says !== 'refused') return;
            replies.push(READY);
            act.change({ amount: '95' });
            expect(act.view.blanks).toEqual({ ...typed, amount: '95' });
            await look();
        });
    });

    it('a choice that the door refuses stays until the person takes another one', async () => {
        const gone: Answer = { answer: 'refused', why: 'The person who got it is not in this business.' };
        const act = open({ blanks: typed });
        await press(act, 'lost');
        const again = await reload(act, gone);
        expect(again.view.blanks).toEqual(typed);
        await press(again, gone);
        expect(again.view.says).toMatchObject({ kind: 'refused' });
        replies.push(READY);
        again.change(TYPED);
        await look();
        expect(again.view.blanks).toEqual(typed);
        replies.push(READY);
        again.change({ who_got_it: '' });
        await look();
        await press(again, DONE);
        assertOneCard(again);
    });
});

describe('the card of a shop', () => {
    const older = '2027-01-18T12:00:00Z';
    const newer = '2027-01-18T12:05:00Z';
    const readyOf = (updated_at: string): Reply => ({ ...READY, shop_now: { updated_at } }) as Answer;
    const shop = { blanks: { shop: 'shop-1', colour: 'teal', closes_at: '20:30' }, filledFrom: older };

    it('a shop that somebody else saved is loaded again before a save', async () => {
        const changed = { kind: 'changed' };
        for (const answer of [readyOf(newer), { ...LOOK_AGAIN, shop_now: { updated_at: newer } } as Answer]) {
            sent = [];
            const act = open(shop);
            replies.push(readyOf(older));
            act.change({ colour: 'blue' });
            await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
            expect(act.view.says).toBeNull();
            await press(act, answer);
            expect(act.view).toMatchObject({ says: changed, shown: null, busy: false });

            const requests = sent.length;
            await act.press();
            act.change({ colour: 'pink' });
            await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
            expect(sent).toHaveLength(requests);
            expect(act.view.says).toEqual(changed);

            replies.push(readyOf(newer));
            act.load({ blanks: { ...shop.blanks, closes_at: '21:00' }, filledFrom: newer });
            expect(phone.size).toBe(0);
            await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
            expect(act.view).toMatchObject({ blanks: { colour: 'teal', closes_at: '21:00' }, says: null });
            await press(act, DONE);
            expect(sent.at(-1)).toMatchObject({ save: true, blanks: { closes_at: '21:00' } });
        }
    });

    it('another shop is another card', async () => {
        const act = open(shop);
        replies.push(readyOf(older), readyOf(newer));
        act.change({ colour: 'blue' });
        await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
        act.load({ blanks: { shop: 'shop-2', colour: 'pink' }, filledFrom: newer });
        await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
        expect(act.view).toMatchObject({ blanks: { shop: 'shop-2', colour: 'pink' }, says: null });
        expect(sent[1].repeat_key).not.toBe(sent[0].repeat_key);
    });

    it('a look says it without a press', async () => {
        const act = open(shop);
        replies.push(readyOf(newer));
        act.change({ colour: 'blue' });
        await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
        expect(act.view.says).toEqual({ kind: 'changed' });
    });

    it('a reload still knows from which save the card was filled', async () => {
        const act = open(shop);
        await press(act, 'lost');
        const again = await reload(act, readyOf(newer));
        expect(again.view.says).toEqual({ kind: 'changed' });
    });

    it('a correction of a shop that was just saved carries the shop', async () => {
        const act = open();
        act.change(TYPED);
        await press(act, OTHER_VALUES);
        replies.push(readyOf(older));
        act.next(NEXT, { blanks: { shop: 'shop-1' }, filledFrom: older });
        await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
        expect(sent.at(-1)?.blanks).toEqual({ ...TYPED, shop: 'shop-1' });
        expect(act.view.shown?.seen_hash).toBe('hash-1');
    });
});

describe('two tabs', () => {
    const WATER: Blanks = { what: 'Water', amount: '40' };
    let tabA: Map<string, string>;
    let tabB: Map<string, string>;

    beforeEach(() => {
        tabA = new Map();
        tabB = new Map();
        tab = tabA;
    });

    async function typeWater(act: Act) {
        replies.push(READY);
        act.change(WATER);
        await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
    }

    it('each has its own card, and a save without an answer is there for both', async () => {
        const ice = await openWithIce();
        await press(ice, REFUSED);
        replies.push(READY);
        ice.change({ amount: '90' });
        await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);

        tab = tabB;
        const water = open();
        expect(water.view).toMatchObject({ blanks: EMPTY, isLocked: false });
        await typeWater(water);
        const waterKey = sent.at(-1)?.repeat_key;

        tab = tabA;
        await press(ice, 'lost');
        const savedIce = sent.at(-1);
        expect(savedIce?.repeat_key).not.toBe(waterKey);
        expect(onPhone()).toMatchObject([{ key: savedIce?.repeat_key, blanks: TYPED, isLocked: true }]);

        tab = tabB;
        await press(water, 'lost');
        const savedWater = sent.at(-1);
        expect(savedWater).toMatchObject({ save: true, repeat_key: waterKey, blanks: WATER });

        const again = await reload(water, READY);
        expect(again.view).toMatchObject({ blanks: TYPED, isLocked: true, says: { kind: 'no_answer' } });
        expect(inTab()).toMatchObject({ key: waterKey, blanks: WATER });
        await press(again, ALREADY_DONE);
        expect(sent.at(-1)).toEqual(savedIce);
        expect(onPhone()).toMatchObject([{ key: waterKey }]);

        replies.push(ALREADY_DONE);
        again.next(NEXT);
        expect(again.view).toMatchObject({ blanks: WATER, isLocked: true });
        await vi.advanceTimersByTimeAsync(0);
        expect(again.view.says).toMatchObject({ kind: 'saved', how: 'already_done' });
        expect(phone.size + tabB.size).toBe(0);
        again.next(NEXT);
        expect(again.view).toMatchObject({ blanks: EMPTY, says: null });
    });

    it.each<[string, (act: Act) => Promise<void>]>([
        [
            'Leave it',
            async (act) => {
                await press(act, 'lost');
                await press(act, 'lost');
                replies.push(READY);
                act.leave(NEXT);
            },
        ],
        [
            'No to another one',
            async (act) => {
                await press(act, ANOTHER_ONE);
                replies.push(READY);
                act.no(NEXT);
            },
        ],
    ])('the card of this tab is shown after the locked one of another: %s', async (_name, end) => {
        const ice = await openWithIce();
        await press(ice, 'lost');
        tab = tabB;
        tab.set(KEEP_AS, JSON.stringify({ key: 'card-water', blanks: WATER, answers: {}, filledFrom: '' }));
        replies.push(READY);
        const act = open();
        await vi.advanceTimersByTimeAsync(0);
        expect(act.view).toMatchObject({ blanks: TYPED, isLocked: true });
        await end(act);
        expect(act.view).toMatchObject({ blanks: WATER, isLocked: false });
        await vi.advanceTimersByTimeAsync(0);
        expect(sent.at(-1)).toMatchObject({ repeat_key: 'card-water', save: false });
        expect(phone.size).toBe(0);
    });

    it('a locked card of another tab that opens does not take the place of the card that waits', async () => {
        const ice = await openWithIce();
        await press(ice, 'lost');
        tab = tabB;
        const water = JSON.stringify({ key: 'card-water', blanks: WATER, answers: {}, filledFrom: '' });
        tab.set(KEEP_AS, water);
        replies.push(READY);
        const act = open();
        await vi.advanceTimersByTimeAsync(0);
        await press(act, REFUSED);
        replies.push(READY);
        act.change({ amount: '95' });
        await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
        expect(act.isKept).toBe(false);
        expect(tab.get(KEEP_AS)).toBe(water);
        await press(act, DONE);
        replies.push(READY);
        act.next(NEXT);
        expect(act.view.blanks).toEqual(WATER);
        await vi.advanceTimersByTimeAsync(0);
    });

    it('the oldest locked card is shown first', async () => {
        const ice = await openWithIce();
        tab = tabB;
        const water = open();
        await typeWater(water);
        await press(water, 'lost');
        tab = tabA;
        await press(ice, 'lost');
        const again = await reload(ice, READY);
        expect(again.view).toMatchObject({ blanks: WATER, isLocked: true });
    });

    it('after the receipt of a locked card the next one is the other locked card, and then the card of this tab', async () => {
        const ice = await openWithIce();
        await press(ice, 'lost');
        vi.advanceTimersByTime(1);
        phone.set(
            `${KEEP_AS}:card-water`,
            JSON.stringify({ ...inTab(), key: 'card-water', blanks: WATER, at: Date.now() }),
        );
        tab = tabB;
        const bread = { what: 'Bread', amount: '20' };
        tab.set(KEEP_AS, JSON.stringify({ key: 'card-bread', blanks: bread, answers: {}, filledFrom: '' }));
        replies.push(READY);
        const act = open();
        await vi.advanceTimersByTimeAsync(0);
        expect(act.view).toMatchObject({ blanks: TYPED, isLocked: true });
        await press(act, ALREADY_DONE);

        replies.push(READY);
        act.next(NEXT);
        await vi.advanceTimersByTimeAsync(0);
        expect(act.view).toMatchObject({ blanks: WATER, isLocked: true, says: { kind: 'no_answer' } });
        await press(act, DONE);
        expect(sent.at(-1)).toMatchObject({ save: true, repeat_key: 'card-water' });

        replies.push(READY);
        act.next(NEXT);
        await vi.advanceTimersByTimeAsync(0);
        expect(act.view).toMatchObject({ blanks: bread, isLocked: false });
    });
});

describe('an answer that belongs to the card before', () => {
    const WATER: Blanks = { what: 'Water', amount: '40' };

    /** Types the water, and leaves its look on the way. */
    async function lookSlowly(act: Act) {
        let answer = (_reply: Reply) => {};
        replies.push(new Promise<Reply>((resolve) => (answer = resolve)));
        act.change(WATER);
        await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
        return async () => {
            answer(OTHER_VALUES);
            await vi.advanceTimersByTimeAsync(0);
        };
    }

    it.each<[string, (act: Act) => Promise<void>, Partial<ActView>]>([
        [
            'the next card',
            async (act) => {
                await press(act, READY);
                await press(act, DONE);
                act.next(NEXT);
            },
            { blanks: EMPTY, says: null },
        ],
        [
            'the next card with the typed numbers',
            async (act) => {
                await press(act, OTHER_VALUES);
                act.next(NEXT, { blanks: { shop: 'shop-1' }, filledFrom: '' });
            },
            { blanks: { ...WATER, shop: 'shop-1' }, says: null },
        ],
        [
            'another shop, or load again',
            async (act) => act.load({ blanks: { shop: 'shop-2' }, filledFrom: '' }),
            { blanks: { shop: 'shop-2' }, says: null },
        ],
    ])('is ignored: %s', async (_name, replace, card) => {
        const first = await openWithIce();
        await press(first, REFUSED);
        const act = await reload(first, READY);
        const answerOldLook = await lookSlowly(act);
        await replace(act);
        expect(act.view).toMatchObject(card);
        await answerOldLook();
        expect(act.view).toMatchObject(card);
    });
});

describe('a phone that lacks something', () => {
    it('a card that the tab can not write lives in memory', async () => {
        const act = await openWithIce();
        expect(act.isKept).toBe(true);
        const full = () => {
            throw new DOMException('No', 'QuotaExceededError');
        };
        vi.stubGlobal('sessionStorage', {
            getItem: () => tab.get(KEEP_AS),
            setItem: full,
            removeItem: () => tab.clear(),
        });
        replies.push(READY);
        act.change({ amount: '95' });
        await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
        expect(act.isKept).toBe(false);
        expect(act.view.blanks.amount).toBe('95');
        expect(tab.size + phone.size).toBe(0);
    });

    it('a card that the phone may not keep is locked in its tab after a reload, with the newest numbers', async () => {
        phone.set('books.signed_out.1:1', JSON.stringify({ at: Date.now() }));
        const act = open({ userId: '1' });
        act.change(TYPED);
        await press(act, READY);
        replies.push(READY);
        act.change({ amount: '95' });
        await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
        await press(act, 'lost');
        expect([...phone.keys()]).toEqual(['books.signed_out.1:1']);
        expect(inTab()).toMatchObject({ blanks: { amount: '95' }, isLocked: true });
        const again = await reload(act, READY);
        expect(again.view).toMatchObject({ blanks: { amount: '95' }, isLocked: true, says: { kind: 'no_answer' } });
        await press(again, DONE);
        expect(sent.at(-1)).toMatchObject({ save: true, blanks: { amount: '95' } });
        expect(tab.size).toBe(0);
    });

    it('makes the key on plain http', async () => {
        vi.stubGlobal('crypto', { getRandomValues: crypto.getRandomValues.bind(crypto) });
        const act = await openWithIce();
        await press(act, DONE);
        assertOneCard(act);
        act.next(NEXT);
        expect(sent[0].repeat_key).toMatch(/^card-\d+-\d+-\d+-\d+$/);
    });

    it.each(['getItem', 'setItem', 'removeItem'])('saves when %s of the storage throws', async (broken) => {
        const storage = {
            getItem: (name: string) => phone.get(name) ?? null,
            setItem: (name: string, value: string) => phone.set(name, value),
            removeItem: (name: string) => phone.delete(name),
            [broken]: () => {
                throw new DOMException('No', 'QuotaExceededError');
            },
        };
        vi.stubGlobal('localStorage', storage);
        vi.stubGlobal('sessionStorage', storage);
        const act = await openWithIce();
        await press(act, 'lost');
        await press(act, DONE);
        expect(act.view.says).toMatchObject({ kind: 'saved', how: 'done' });
        expect(new Set(sent.map((request) => request.repeat_key)).size).toBe(1);
    });
});

/** The card of a cost whose words name a second one, with its save on its way. */
async function saveTheFirstOfTwo(come: Promise<Reply>): Promise<{ act: Act; pressed: Promise<void> }> {
    const act = open({ userId: '1' });
    replies.push(READY);
    const read = { is_read: true, new_people: [], open: [], not_money: [], taken_back: [], weak: [] };
    const waiting = [{ what: 'Soap', amount: '250' }];
    const words = { turn_id: 'turn-1', text: 'Ice 90 and soap 250', read: { ...read, waiting } };
    act.load({ blanks: TYPED, filledFrom: '', words });
    await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
    replies.push(come);
    const pressed = act.press();
    await vi.advanceTimersByTimeAsync(0);
    return { act, pressed };
}

it.each([
    ['the tab has no other card', false],
    ['the tab has a card of its own', true],
])('a Sign out in another tab before the answer leaves nothing of the person: %s', async (_name, hasOther) => {
    for (const isSignedOut of [false, true]) {
        phone.clear();
        tab.clear();
        let come: (reply: Reply) => void = () => {};
        const { act, pressed } = await saveTheFirstOfTwo(new Promise((resolve) => (come = resolve)));
        if (hasOther) tab.set(KEEP_AS, JSON.stringify({ key: 'card-other', blanks: EMPTY }));
        if (isSignedOut) {
            phone.clear();
            markSignOut('1');
        }
        come(DONE);
        await pressed;
        const everything = JSON.stringify([[...phone], [...tab]]);
        expect(everything.includes('Soap')).toBe(!isSignedOut);
        if (isSignedOut) expect([...phone.keys()]).toEqual(['books.signed_out.1:1']);
        act.close();
    }
});

it('only one place writes to the phone for a person', () => {
    const root = 'resources/js';
    const files = readdirSync(root, { recursive: true, encoding: 'utf8' }).filter((name) =>
        /(?<!\.test|testStorage)\.tsx?$/.test(name),
    );
    const filesWith = (words: RegExp) =>
        files.filter((name) => words.test(readFileSync(`${root}/${name}`, 'utf8'))).sort();
    expect(filesWith(/phoneStorage\s*(\.set\b|\[)/)).toEqual(['lib/mayKeep.ts']);
    // The look of the page, the voice and the columns of a list are no card.
    expect(filesWith(/\blocalStorage\b/)).toEqual([
        'components/ThemeContext.tsx',
        'components/assistant/speech.ts',
        'components/evening/testEvening.tsx',
        'components/ledger/ledgerColumns.ts',
        'lib/phoneStorage.ts',
    ]);
});
