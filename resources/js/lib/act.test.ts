import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ActView, Answer, Blanks, Receipt } from '@/types/act';
import { Act, LOOK_AFTER_MS, WAIT_MS, type ActOptions, type Filling } from './act';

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
let views: ActView[];

beforeEach(() => {
    vi.useFakeTimers();
    sent = [];
    replies = [];
    phone = new Map();
    views = [];
    vi.stubGlobal('localStorage', {
        getItem: (name: string) => phone.get(name) ?? null,
        setItem: (name: string, value: string) => phone.set(name, value),
        removeItem: (name: string) => phone.delete(name),
    });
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

/** A reload forgets everything but what the phone keeps. */
async function reload(act: Act, reply: Reply): Promise<Act> {
    act.close();
    replies.push(reply);
    const again = open();
    await vi.advanceTimersByTimeAsync(0);
    return again;
}

/**
 * What is true for one card, whatever the server answers: every request has the same key, nothing is saved that was not
 * shown, and the phone keeps the key, the numbers and the lock exactly until the receipt is on the card.
 */
function assertOneCard(act: Act) {
    expect(new Set(sent.map((request) => request.repeat_key)).size).toBe(1);
    expect(sent.filter((request) => request.save && !request.seen_hash)).toEqual([]);
    expect(replies).toEqual([]);
    const key = sent[0].repeat_key;
    const kept = phone.get(`${KEEP_AS}:${key}`);
    const index = JSON.parse(phone.get(KEEP_AS) ?? '[]') as string[];
    expect(index.includes(key)).toBe(kept !== undefined);
    if (act.view.says?.kind === 'saved') {
        expect(kept).toBeUndefined();
    } else {
        expect(JSON.parse(kept ?? 'null')).toMatchObject({
            key,
            blanks: act.view.blanks,
            isLocked: act.view.isLocked,
        });
    }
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
        ['done', DONE, { kind: 'saved', how: 'done', receipt: RECEIPT }, 'hidden'],
        ['already done', ALREADY_DONE, { kind: 'saved', how: 'already_done', receipt: RECEIPT }, 'hidden'],
        [
            'already taken back',
            { answer: 'already_taken_back', receipt: RECEIPT },
            { kind: 'saved', how: 'already_taken_back', receipt: RECEIPT },
            'hidden',
        ],
        ['saved with other values', OTHER_VALUES, { kind: 'saved', how: 'other_values', receipt: RECEIPT }, 'hidden'],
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
            card.follow({ choices: () => ({ what: [] }) });
            card.renew(NEXT);
            await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
            expect(sent).toHaveLength(requests);
            expect(card.view).toMatchObject({ blanks: TYPED, isLocked: true, says: { kind: 'no_answer' } });
            card.follow({});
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
    expect(act.view).toEqual({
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
    expect(act.view).toEqual({ blanks: EMPTY, busy: false, isLocked: false, canLeave: false, shown: null, says: null });
    replies.push(READY);
    act.change(TYPED);
    await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
    expect(new Set(sent.map((request) => request.repeat_key)).size).toBe(2);
});

it('numbers that are not saved stay for the next card', async () => {
    const act = await openWithIce();
    await press(act, OTHER_VALUES);
    act.next(NEXT);
    expect(act.view).toEqual({ blanks: TYPED, busy: false, isLocked: false, canLeave: false, shown: null, says: null });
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
    const people = (...ids: string[]) => ({ choices: () => ({ who_got_it: ids }) });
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

    it('a card that the phone kept stays on its day', async () => {
        const act = open({ blanks: { ...EMPTY, day: MONDAY } });
        replies.push(READY);
        act.change(TYPED);
        await look();
        await press(act, { status: 401, body: {} });
        expect(act.view.says).toEqual({ kind: 'signed_out' });

        const again = await reload(act, READY);
        again.follow(people());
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
        act.follow(people());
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
            act.follow(people('dodong'));
            replies.push(READY);
            act.change(TYPED);
            await look();
            if (which === 'Save again') await press(act, 'lost');
            // The day is over, and the person is not in the business any more.
            const arrives = () => {
                act.follow(people('nena'));
                act.renew({ blanks: { ...EMPTY, day: TUESDAY }, filledFrom: '' });
            };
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
            expect(act.view.blanks).toEqual({ ...typed, amount: '95', who_got_it: '' });
            await look();
        });
    });

    it('a kept choice that is gone stays until the person changes a blank', async () => {
        const gone: Answer = { answer: 'refused', why: 'The person who got it is not in this business.' };
        const act = open({ blanks: typed });
        await press(act, 'lost');
        const again = await reload(act, gone);
        again.follow(people('nena'));
        expect(again.view.blanks).toEqual(typed);
        await press(again, gone);
        expect(again.view.says).toMatchObject({ kind: 'refused' });
        replies.push(READY);
        again.change(TYPED);
        await look();
        expect(again.view.blanks).toEqual({ ...typed, who_got_it: '' });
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
    const keptKeys = () => JSON.parse(phone.get(KEEP_AS) ?? '[]') as string[];

    /** Another tab, which was open before anything was kept, with another cost on it. */
    async function pressWater(tab: Act, ...next: Reply[]) {
        replies.push(READY);
        tab.change(WATER);
        await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
        await press(tab, ...next);
    }

    it('a press in one tab leaves the locked card of the other on the phone', async () => {
        const other = open();
        const act = await openWithIce();
        await press(act, 'lost');
        const ice = sent.at(-1);
        await pressWater(other, 'lost');
        const water = sent.at(-1);
        expect(keptKeys()).toEqual([ice?.repeat_key, water?.repeat_key]);

        const again = await reload(act, READY);
        expect(again.view).toMatchObject({ blanks: TYPED, isLocked: true });
        await press(again, ALREADY_DONE);
        expect(sent.at(-1)).toEqual(ice);
        expect(again.view.says).toMatchObject({ kind: 'saved', how: 'already_done' });
        expect(keptKeys()).toEqual([water?.repeat_key]);

        const next = await reload(again, READY);
        expect(next.view).toMatchObject({ blanks: WATER, isLocked: true });
        await press(next, DONE);
        expect(sent.at(-1)).toEqual(water);
        expect(phone.size).toBe(0);
    });

    it('a locked card comes before an older one that is open', async () => {
        const other = open();
        const act = await openWithIce();
        await press(act, REFUSED);
        await pressWater(other, 'lost');
        const again = await reload(act, READY);
        expect(again.view).toMatchObject({ blanks: WATER, isLocked: true });
    });

    it('a card that another tab has locked stays on the phone when this tab takes another card', async () => {
        const first = await openWithIce();
        await press(first, REFUSED);
        const act = await reload(first, READY);
        const other = await reload(first, READY);
        await press(act, 'lost');
        const locked = phone.get(`${KEEP_AS}:${sent[0].repeat_key}`);

        replies.push(READY, READY);
        other.change(WATER);
        await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
        other.load(NEXT);
        await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
        expect(phone.get(`${KEEP_AS}:${sent[0].repeat_key}`)).toBe(locked);

        const third = await reload(other, READY);
        expect(third.view).toMatchObject({ blanks: TYPED, isLocked: true });
    });

    it('a press on a card that another tab has locked saves nothing else', async () => {
        const first = await openWithIce();
        await press(first, REFUSED);
        const act = await reload(first, READY);
        const other = await reload(first, READY);
        await press(act, 'lost');
        replies.push(READY);
        other.change(WATER);
        await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
        expect(JSON.parse(phone.get(`${KEEP_AS}:${sent[0].repeat_key}`) ?? '')).toMatchObject({
            blanks: TYPED,
            isLocked: true,
        });
        const requests = sent.length;
        await press(other);
        expect(sent).toHaveLength(requests);
        expect(other.view).toMatchObject({ blanks: TYPED, isLocked: true, says: { kind: 'no_answer' } });
        assertOneCard(other);
        await press(other, ALREADY_DONE);
        assertOneCard(other);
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

    it.each<[string, (act: Act, other: Act) => Promise<void>, Partial<ActView>]>([
        [
            'a card brought back from the phone',
            async (act, other) => {
                await press(other, 'lost');
                await press(act);
            },
            { blanks: TYPED, isLocked: true, says: { kind: 'no_answer' } },
        ],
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
        // The other tab has the same card.
        const other = await reload(first, READY);
        const answerOldLook = await lookSlowly(act);
        await replace(act, other);
        expect(act.view).toMatchObject(card);
        await answerOldLook();
        expect(act.view).toMatchObject(card);

        if (!card.isLocked) return;
        await press(act, ALREADY_DONE);
        expect(sent.at(-1)).toMatchObject({ save: true, blanks: TYPED });
        assertOneCard(act);
    });
});

describe('a phone that lacks something', () => {
    it('keeps no card without its place in the index', async () => {
        vi.stubGlobal('localStorage', {
            getItem: () => null,
            removeItem: () => {},
            setItem: (name: string, value: string) => {
                if (name === KEEP_AS) throw new DOMException('No', 'QuotaExceededError');
                phone.set(name, value);
            },
        });
        const act = await openWithIce();
        await press(act, 'lost');
        expect(act.view.isLocked).toBe(true);
        expect(phone.size).toBe(0);
    });

    it('the phone never holds an older card than the page', async () => {
        let isFull = false;
        vi.stubGlobal('localStorage', {
            getItem: (name: string) => phone.get(name) ?? null,
            removeItem: (name: string) => phone.delete(name),
            setItem: (name: string, value: string) => {
                // An index that gets shorter always has room.
                if (isFull && name !== KEEP_AS) throw new DOMException('No', 'QuotaExceededError');
                phone.set(name, value);
            },
        });
        const act = await openWithIce();
        phone.set(KEEP_AS, '["card-other"]');
        await press(act, REFUSED);
        expect(act.isKept).toBe(true);
        isFull = true;
        replies.push(READY);
        act.change({ amount: '95' });
        expect(act.isKept).toBe(false);
        expect([...phone]).toEqual([[KEEP_AS, '["card-other"]']]);
        await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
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
        const act = await openWithIce();
        await press(act, 'lost');
        await press(act, DONE);
        expect(act.view.says).toMatchObject({ kind: 'saved', how: 'done' });
        expect(new Set(sent.map((request) => request.repeat_key)).size).toBe(1);
    });
});
