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
type Reply = Answer | 'lost' | 'late' | { status: number; body: unknown };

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
let replies: Reply[];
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
    vi.stubGlobal('fetch', async (_url: string, init: RequestInit) => {
        sent.push(JSON.parse(init.body as string) as Sent);
        const reply = replies.shift();
        if (reply === undefined) throw new Error('One request too many');
        if (reply === 'lost') throw new TypeError('Failed to fetch');
        if (reply === 'late') {
            await new Promise((_, stop) =>
                setTimeout(() => stop(new DOMException('Too late', 'TimeoutError')), WAIT_MS),
            );
        }
        const { status, body } = typeof reply === 'object' && 'status' in reply ? reply : { status: 200, body: reply };
        return new Response(JSON.stringify(body), { status });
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
 * shown, and the phone keeps the key and the numbers exactly until the receipt is on the card.
 */
function assertOneCard(act: Act) {
    expect(new Set(sent.map((request) => request.repeat_key)).size).toBe(1);
    expect(sent.filter((request) => request.save && !request.seen_hash)).toEqual([]);
    expect(replies).toEqual([]);
    const kept = phone.get(KEEP_AS);
    if (act.view.says?.kind === 'saved') {
        expect(kept).toBeUndefined();
    } else {
        expect(JSON.parse(kept ?? 'null')).toMatchObject({ key: sent[0].repeat_key, blanks: act.view.blanks });
    }
}

describe('the table of the answers', () => {
    const wrong = (status: number, message?: string): Reply => ({ status, body: { message } });
    it.each<[string, Reply, object, 'shown' | 'hidden']>([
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
            { answer: 'needs_blank', blanks: [{ name: 'what', why: 'Fill this in.' }] },
            { kind: 'needs_blank', blanks: [{ name: 'what', why: 'Fill this in.' }] },
            'hidden',
        ],
        ['another one?', ANOTHER_ONE, { kind: 'question', question: ANOTHER_ONE }, 'hidden'],
        ['a closed month', CLOSED_MONTH, { kind: 'question', question: CLOSED_MONTH }, 'hidden'],
        ['look again', LOOK_AGAIN, { kind: 'question', question: LOOK_AGAIN }, 'shown'],
        ['refused', REFUSED, { kind: 'refused', why: 'This day is after today.' }, 'hidden'],
        ['answer lost', 'lost', { kind: 'no_answer' }, 'shown'],
        ['answer late', 'late', { kind: 'no_answer' }, 'shown'],
        ['the server failed', wrong(500), { kind: 'no_answer' }, 'shown'],
        ['a page of the network', { status: 200, body: '<html>' }, { kind: 'no_answer' }, 'shown'],
        ['401', wrong(401, 'Unauthenticated.'), { kind: 'signed_out' }, 'shown'],
        ['403', wrong(403, 'No right.'), { kind: 'stopped', why: 'No right.' }, 'shown'],
        ['409', wrong(409, 'It is being moved.'), { kind: 'stopped', why: 'It is being moved.' }, 'shown'],
        ['422', wrong(422, 'Unknown blank.'), { kind: 'stopped', why: 'Unknown blank.' }, 'shown'],
        ['422 without words', wrong(422), { kind: 'stopped', why: null }, 'shown'],
    ])('%s', async (_name, reply, says, lines) => {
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
        assertOneCard(act);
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

    it('No to a question keeps the numbers, and a new number forgets the answer', async () => {
        const act = await openWithIce();
        await press(act, CLOSED_MONTH);
        act.no();
        expect(act.view).toMatchObject({ blanks: TYPED, says: null });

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
    expect(act.view).toEqual({ blanks: EMPTY, busy: false, shown: null, says: null });
    replies.push(READY);
    act.change(TYPED);
    await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
    expect(new Set(sent.map((request) => request.repeat_key)).size).toBe(2);
});

it('numbers that are not saved stay for the next card', async () => {
    const act = await openWithIce();
    await press(act, OTHER_VALUES);
    act.next(NEXT);
    expect(act.view).toEqual({ blanks: TYPED, busy: false, shown: null, says: null });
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

    it('a day that nobody touched follows the day of the business', async () => {
        const act = open({ blanks: { ...EMPTY, day: MONDAY } });
        act.follow({ follows: { day: MONDAY } });
        replies.push(READY, READY);
        act.change(TYPED);
        await look();
        act.follow({ follows: { day: TUESDAY } });
        expect(act.view).toMatchObject({ blanks: { ...TYPED, day: TUESDAY }, shown: null });
        await look();
        expect(sent.at(-1)?.blanks.day).toBe(TUESDAY);
        await press(act, DONE);
        assertOneCard(act);
        act.next({ blanks: { ...EMPTY, day: MONDAY }, filledFrom: '' });
        expect(act.view.blanks.day).toBe(TUESDAY);
    });

    it('a day that the person picked stays', async () => {
        const act = open({ blanks: { ...EMPTY, day: MONDAY } });
        act.change({ day: '2027-01-16' });
        act.follow({ follows: { day: TUESDAY } });
        expect(act.view.blanks.day).toBe('2027-01-16');
        await press(act, 'lost');
        const again = await reload(act, READY);
        again.follow({ follows: { day: TUESDAY } });
        expect(again.view.blanks.day).toBe('2027-01-16');
    });

    it('a save without an answer keeps the day and the choices that it sent', async () => {
        const act = open({ blanks: { ...typed, ...EMPTY } });
        replies.push(READY);
        act.change(TYPED);
        await look();
        await press(act, 'lost');
        act.follow({ follows: { day: TUESDAY }, ...people() });
        expect(act.view.blanks).toEqual(typed);
        await press(act, ALREADY_DONE);
        expect(sent.at(-1)?.blanks).toEqual(typed);
        assertOneCard(act);
    });

    it('a kept choice that is gone is empty, and the card can be saved', async () => {
        const act = open({ blanks: typed });
        await press(act, 'lost');
        act.close();
        replies.push({ answer: 'refused', why: 'The person who got it is not in this business.' }, READY);
        const again = open();
        again.follow(people('nena'));
        await look();
        expect(again.view).toMatchObject({ blanks: { ...typed, who_got_it: '' }, says: null });
        expect(again.view.shown?.seen_hash).toBe('hash-1');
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

describe('a phone that lacks something', () => {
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
