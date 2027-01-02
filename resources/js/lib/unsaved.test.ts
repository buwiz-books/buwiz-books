import { readdirSync, readFileSync } from 'node:fs';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { emptyEvening, isEmptyEvening } from '@/components/evening/Boxes';
import { CARINDERIA, OPEN } from '@/components/evening/testEvening';
import { Act, isAnythingUnsaved, isAsItBegan, type ActOptions } from './act';
import { storageOf } from './testStorage';
import type { Answer, Blanks, ReadOfWords } from '@/types/act';

vi.mock('@inertiajs/react', () => ({ router: {}, usePage: () => ({}), Link: 'a' }));

let phone: Map<string, string>;
let tab: Map<string, string>;
let answers: Answer[];
beforeEach(() => {
    vi.useFakeTimers();
    phone = new Map();
    tab = new Map();
    answers = [];
    vi.stubGlobal(
        'localStorage',
        storageOf(() => phone),
    );
    vi.stubGlobal(
        'sessionStorage',
        storageOf(() => tab),
    );
    vi.stubGlobal('document', { querySelector: () => null, cookie: '' });
    vi.stubGlobal('fetch', async () => {
        const answer = answers.shift();
        if (!answer) throw new TypeError('Failed to fetch');
        return new Response(JSON.stringify(answer));
    });
});
afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

const EVENING = emptyEvening(OPEN, CARINDERIA).blanks;
const REST = { shop: 'shop-1', day: '2027-01-18', how_often: 'once' };
const COST = { amount: '', what: '', shop: 'shop-1', paid_from: 'drawer', who_got_it: '', day: '2027-01-18' };
/** Every kind of card that a page keeps: how it begins, and what a person puts on it. */
const KINDS: Record<string, [Blanks, Blanks, ActOptions['isEmpty']]> = {
    'day.close': [EVENING, { drawer_now: '5' }, isEmptyEvening],
    'day.fix': [EVENING, { i_took: '5' }, isEmptyEvening],
    'day.rest': [REST, { how_often: 'every_week' }, isEmptyEvening],
    'cost.save': [COST, { amount: '5' }, isAsItBegan],
    'start.numbers': [{ drawer: '' }, { drawer: '5' }, ({ drawer }) => drawer === ''],
    'shop.save': [{ name: '' }, { name: 'Carwash' }, undefined],
};
const WORDS = 'Bought ice 90 and soap 250 from the drawer';
const READ: ReadOfWords = { is_read: true, open: [], new_people: [], not_money: [], taken_back: [], weak: [] };

function open(action: string): Act {
    const [blanks, , isEmpty] = KINDS[action];
    const keepAs = `books.act.1:1:carinderia:${action}:shop-1`;
    const act = new Act({ url: '/act', action, blanks, keepAs, isEmpty, userId: '1' });
    act.open(() => {});
    return act;
}

function expectUnsaved(isUnsaved: boolean, what: string) {
    expect(isAnythingUnsaved('1'), what).toBe(isUnsaved);
    // Not even that somebody else has one.
    expect([isAnythingUnsaved('12'), isAnythingUnsaved('2')], what).toEqual([false, false]);
}

it('the table has every kind of card that a page keeps', () => {
    const root = 'resources/js';
    const files = readdirSync(root, { recursive: true, encoding: 'utf8' }).filter((name) => /\.tsx?$/.test(name));
    const code = files
        .filter((name) => !name.includes('.test.'))
        .map((name) => readFileSync(`${root}/${name}`, 'utf8'));
    const kinds = code.flatMap((text) => [...text.matchAll(/useCard\(\s*'([^']+)'/g)].map(([, kind]) => kind));
    expect([...new Set(kinds)].sort()).toEqual(Object.keys(KINDS).sort());
});

it.each(Object.keys(KINDS))('what is not saved is asked about: %s', async (action) => {
    const [empty, typed, isEmpty] = KINDS[action];
    const act = open(action);
    expectUnsaved(false, 'an untouched card');
    act.change(typed);
    expectUnsaved(true, 'typed');
    act.change(empty);
    // The card of a shop is never empty.
    expectUnsaved(!isEmpty, 'typed and deleted');

    act.say(WORDS);
    expectUnsaved(true, 'words without a card');
    tab.clear();
    expectUnsaved(true, 'the words of another tab');
    act.load({ blanks: empty, filledFrom: '', words: { turn_id: 'turn-1', text: WORDS, read: READ } });
    expectUnsaved(true, 'a card with its words');
    act.forget();
    expectUnsaved(false, 'nothing is kept');

    answers.push({ answer: 'ready', currency: 'PHP', lines: [], seen_hash: 'hash-1' });
    act.change(typed);
    await vi.advanceTimersByTimeAsync(400);
    await act.press();
    tab.clear();
    expectUnsaved(true, 'a save without an answer');
});

it('the second cost waits, and is asked about after the first one is saved', async () => {
    const act = open('cost.save');
    const waiting = [{ ...COST, what: 'soap', amount: '250' }];
    const words = { turn_id: 'turn-1', text: WORDS, read: { ...READ, waiting } };
    act.load({ blanks: { ...COST, what: 'ice', amount: '90' }, filledFrom: '', words });
    expectUnsaved(true, 'both');
    const receipt = { id: 'receipt-1', action: 'cost.save', blanks: {}, records: [], created_at: '' };
    answers.push(
        { answer: 'ready', currency: 'PHP', lines: [], seen_hash: 'hash-1' },
        { answer: 'done', receipt },
        { answer: 'ready', currency: 'PHP', lines: [], seen_hash: 'hash-2' },
    );
    await vi.advanceTimersByTimeAsync(400);
    await act.press();
    expect(act.isSaved).toBe(true);
    expectUnsaved(true, 'the second one');
    act.next({ blanks: COST, filledFrom: '' });
    expect(act.view.blanks.amount).toBe('250');
    expectUnsaved(true, 'the second one on the card');
});
