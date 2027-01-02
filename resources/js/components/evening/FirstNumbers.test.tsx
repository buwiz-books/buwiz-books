import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import TodayShop, { type LoadedShop, type TodayShopProps } from '@/pages/Today/Shop';
import type { LoadedStart } from './FirstNumbers';
import {
    CARINDERIA,
    PAGE,
    SOFTWARE,
    look,
    server,
    settle,
    startServer,
    stopServer,
    tap,
    type Mounted,
    type Reply,
} from './testEvening';

const page = vi.hoisted(() => ({ url: '/w/carinderia/shop' }));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: {},
    usePage: () => ({
        url: page.url,
        props: {
            locale: 'en',
            auth: { user: { id: '1' } },
            workspace: { slug: 'carinderia', functional_currency: 'PHP', timezone: 'Asia/Manila' },
        },
    }),
}));
vi.mock('@/layouts/SimpleLayout', () => ({ SimpleLayout: ({ children }: { children: unknown }) => children }));

beforeEach(startServer);
afterEach(stopServer);

const LOADED: LoadedShop = {
    updated_at: '2027-01-18T12:00:00Z',
    shop: 'shop-1',
    name: 'The Carinderia',
    colour: 'teal',
    closes_at: '20:30',
    open_days: '123456',
    drawer: true,
    box_at_home: true,
    gcash: true,
    stays_in_drawer: '',
    who_closes: '',
};
const START: LoadedStart = { shop: 'shop-1', shop_today: '2027-01-18', receipt: null, blanks: null };
const SAVED_START: LoadedStart = {
    ...START,
    receipt: 'start-1',
    blanks: {
        shop: 'shop-1',
        first_day: '2027-01-15',
        places: [{ place: 'drawer', amount: '2700' }, { place: 'gcash' } as unknown as Record<string, string>],
        owed_to_us: [{ person: 'tess', amount: '350' }],
        we_owe: [{ person: 'dodong', what: 'Rice', amount: '1150' }],
    },
};
const first = (...starts: LoadedStart[]) => ({ starts, shops: [CARINDERIA], people: PAGE.people });
const SHOP: TodayShopProps = { canSave: false, canStart: true, shops: [LOADED], people: [], first: first(START) };
const READY_START = {
    answer: 'ready',
    currency: 'PHP',
    start_now: null,
    lines: [
        { account_id: 'a', account: 'Cash on Hand', side: 'debit', amount: '2700' },
        { account_id: 'b', account: "Owner's Capital", side: 'credit', amount: '2700' },
    ],
    takes_back: [],
    not_known_yet: ['GCash', 'Tess'],
    seen_hash: 'start-hash-1',
};
const RECEIPT = {
    id: 'start-1',
    action: 'start.numbers',
    blanks: { shop: 'shop-1', first_day: '2027-01-18' },
    records: [{ type: 'start', id: 'shop-1' }],
    created_at: '2027-01-18T12:41:00Z',
};
const DONE_START = { answer: 'done', receipt: RECEIPT };
const LOOK_AT_UNDO = { answer: 'ready', lines: [], seen_hash: 'undo-1' };

/** The page asks when it opens, and gets these first numbers. */
function serves(start: LoadedStart, more: Partial<TodayShopProps> = {}) {
    server.page = { ...SHOP, first: first(start), ...more } as unknown as typeof server.page;
}
async function openShop(props: Partial<TodayShopProps> = {}): Promise<Mounted> {
    serves(props.first?.starts[0] ?? START, props);
    const mounted = mount(<TodayShop {...SHOP} {...props} />);
    await settle(mounted);
    return mounted;
}
async function saveStart(mounted: Mounted, ...replies: Reply[]) {
    server.replies.push(...replies);
    const form = mounted.find((props) => props['aria-label'] === 'First numbers' && 'onSubmit' in props);
    (form.onSubmit as (event: object) => void)({ preventDefault: () => {} });
    await settle(mounted);
}
async function openTyped(): Promise<Mounted> {
    const mounted = await openShop();
    mounted.change('places.0.amount', '2,700');
    await look(READY_START);
    return mounted;
}
const valueOf = (mounted: Mounted, id: string) => mounted.find((props) => props.id === id).value;
const has = (mounted: Mounted, id: string) => {
    try {
        return Boolean(mounted.find((props) => props.id === id));
    } catch {
        return false;
    }
};
const last = () => server.sent.at(-1)!;

it('a shop without first numbers has a box for each place of money, and the day of the shop', async () => {
    const mounted = await openShop();
    expect(mounted.text()).toContain('What is in each place?Cash on HandBox at HomeGCash');
    for (const at of [0, 1, 2]) {
        expect(valueOf(mounted, `places.${at}.amount`)).toBe('');
        expect(mounted.find((props) => props.id === `places.${at}.amount`).inputMode).toBe('decimal');
    }
    expect(valueOf(mounted, 'first_day')).toBe('2027-01-18');
    await look();
    expect(server.sent).toEqual([]);
});

it('the start goes to the door as it was typed, and the card shows what the door says', async () => {
    const mounted = await openShop();
    mounted.change('places.0.amount', '2,700');
    mounted.click('Who owes you?');
    mounted.change('owed_to_us.0.person', 'Tess');
    mounted.click('What do you owe?');
    mounted.change('we_owe.0.person', 'Aling Nena');
    mounted.change('we_owe.0.what', 'Rice');
    mounted.change('we_owe.0.amount', '1,150');
    mounted.click('Deposits that you hold');
    mounted.change('deposits.0.person', 'Lorna');
    mounted.change('deposits.0.amount', '0');
    await look(READY_START);
    expect(last()).toMatchObject({
        action: 'start.numbers',
        save: false,
        blanks: {
            shop: 'shop-1',
            first_day: '2027-01-18',
            places: [
                { place: 'drawer', amount: '2,700' },
                { place: 'box', amount: '' },
                { place: 'gcash', amount: '' },
            ],
            owed_to_us: [{ person: 'Tess', amount: '' }],
            we_owe: [{ person: 'Aling Nena', what: 'Rice', amount: '1,150' }],
            deposits: [{ person: 'Lorna', amount: '0' }],
        },
    });
    expect(mounted.text()).toContain('Cash on Hand₱2,700.00');
    expect(mounted.text()).toContain('Not known yet: GCash, Tess');

    await saveStart(mounted, DONE_START, LOOK_AT_UNDO);
    expect(last()).toMatchObject({ action: 'undo', save: false });
    expect(server.sent.at(-2)).toMatchObject({ save: true, seen_hash: 'start-hash-1' });
    expect(mounted.text()).toContain('First numbersThe Carinderia · Monday, January 18, 2027');
});

it('the saved first numbers are in their boxes, and an amount that is not known is empty', async () => {
    const mounted = await openShop({ first: first(SAVED_START) });
    for (const [id, value] of [
        ['first_day', '2027-01-15'],
        ['places.0.amount', '2700'],
        ['places.2.amount', ''],
        ['owed_to_us.0.person', 'Tess'],
        ['we_owe.0.what', 'Rice'],
        ['we_owe.0.amount', '1150'],
    ])
        expect(valueOf(mounted, id), id).toBe(value);
    mounted.change('places.1.amount', '5,830');
    await look({ ...READY_START, start_now: { receipt: 'start-1' } });
    expect(mounted.text()).not.toContain('Load again');
    expect(last().blanks.owed_to_us).toEqual([{ person: 'tess', amount: '350' }]);
});

it('a place that is not offered any more stays until the person clears it', async () => {
    const blanks = { ...SAVED_START.blanks, places: [{ place: 'bank', amount: '45571' }] };
    const mounted = await openShop({ first: first({ ...SAVED_START, blanks }) });
    expect(mounted.text()).toContain('Not offered any more');
    expect(valueOf(mounted, 'places.3.amount')).toBe('45571');
    mounted.change('places.3.amount', '');
    await look({ ...READY_START, start_now: { receipt: 'start-1' } });
    expect((last().blanks.places as unknown[])[3]).toEqual({ place: '', amount: '' });
});

describe('the table of what the card of the first numbers does', () => {
    const line = { line: 1, blank: 'amount', why: 'Write an amount, such as 1,500 or 90.50.' };
    it.each<[string, Reply[], string, 'boxes' | 'locked' | 'saved']>([
        ['done', [DONE_START], 'Undo', 'saved'],
        ['already done', [{ ...DONE_START, answer: 'already_done' }], 'Undo', 'saved'],
        ['already taken back', [{ ...DONE_START, answer: 'already_taken_back' }], 'Taken back', 'saved'],
        [
            'a place that a shop wrote',
            [{ answer: 'refused', why: 'GCash has a first number already.' }],
            'GCash has a first number already.',
            'boxes',
        ],
        [
            'days are saved',
            [{ answer: 'refused', why: 'Days are saved with these numbers.' }],
            'Days are saved with these numbers.',
            'boxes',
        ],
        [
            'closed books',
            [{ answer: 'refused', why: 'The books are closed until 2026-12-31.' }],
            'The books are closed',
            'boxes',
        ],
        [
            'a closed month',
            [{ answer: 'question', question: 'closed_month', words: 'Today?' }],
            'Write it today',
            'boxes',
        ],
        [
            'an amount in a line',
            [{ answer: 'needs_blank', blanks: [{ name: 'places', why: 'Line 1', lines: [line] }] }],
            line.why,
            'boxes',
        ],
        ['no answer', ['lost'], 'No answer yet. Save again.', 'locked'],
    ])('%s', async (name, replies, shows, card) => {
        const mounted = await openTyped();
        const hasUndo = name === 'done' || name === 'already done';
        await saveStart(mounted, ...replies, ...(hasUndo ? [LOOK_AT_UNDO] : []));
        expect(mounted.text()).toContain(shows);
        expect(has(mounted, 'places.0.amount')).toBe(card !== 'saved');
        if (card !== 'saved') expect(valueOf(mounted, 'places.0.amount')).toBe('2,700');
        expect(server.phone.size).toBe(card === 'locked' ? 1 : 0);
        expect(
            new Set(server.sent.filter(({ action }) => action === 'start.numbers').map((sent) => sent.repeat_key)).size,
        ).toBe(1);
    });
});

it('numbers that somebody else saved are not saved over', async () => {
    const mounted = await openShop();
    mounted.change('places.0.amount', '2,700');
    const now = { ...READY_START, start_now: { receipt: 'start-1' } };
    await look(now);
    serves(SAVED_START);
    await saveStart(mounted);
    expect(server.sent.filter(({ save }) => save)).toEqual([]);
    expect(mounted.text()).toContain('These numbers were changed. Load them again.');
    await tap(mounted, 'Load again');
    expect(valueOf(mounted, 'we_owe.0.amount')).toBe('1150');
    expect(valueOf(mounted, 'first_day')).toBe('2027-01-15');
});

it('after the Undo the typed numbers are in the boxes, under a new key', async () => {
    const mounted = await openTyped();
    serves(SAVED_START);
    await saveStart(mounted, DONE_START, LOOK_AT_UNDO);
    await tap(mounted, 'Undo', { answer: 'done', receipt: { ...RECEIPT, id: 'undo-1', action: 'undo' } });
    expect(mounted.text()).toContain('Taken back');
    serves(START);
    await tap(mounted, 'Change these numbers', READY_START);
    await look();
    expect(valueOf(mounted, 'places.0.amount')).toBe('2,700');
    const keys = server.sent.filter(({ action }) => action === 'start.numbers').map((sent) => sent.repeat_key);
    expect(new Set(keys).size).toBe(2);
    expect(mounted.text()).not.toContain('Load again');
});

it('the next card has the numbers that were saved', async () => {
    const mounted = await openTyped();
    await saveStart(mounted, DONE_START, LOOK_AT_UNDO);
    serves(SAVED_START);
    await tap(mounted, 'Change these numbers');
    expect(valueOf(mounted, 'owed_to_us.0.amount')).toBe('350');
});

it.each<[string, Partial<TodayShopProps>, boolean]>([
    ['who may book and not set up shops', { canSave: false, canStart: true }, true],
    ['who may do both', { canSave: true, canStart: true }, true],
    ['who may only look', { canSave: false, canStart: false }, false],
])('a person %s', async (_name, may, isThere) => {
    const mounted = await openShop(may);
    expect(has(mounted, 'places.0.amount')).toBe(isThere);
});

it('the card is about the shop on the card of the shop, and a new shop has none until it is saved', async () => {
    const other = { ...SOFTWARE, id: 'shop-2' };
    const both = {
        canSave: true,
        shops: [LOADED, { ...LOADED, shop: 'shop-2', name: 'The Software' }],
        first: { ...first(START, { ...START, shop: 'shop-2' }), shops: [CARINDERIA, other] },
    };
    const mounted = await openShop(both);
    server.page = { ...SHOP, ...both } as unknown as typeof server.page;
    expect(has(mounted, 'places.2.amount')).toBe(true);
    const pick = async (at: number) => {
        let seen = 0;
        const radio = mounted.find((props) => props.type === 'radio' && props.name === 'shop' && seen++ === at);
        (radio.onChange as () => void)();
        await settle(mounted);
    };
    await pick(1);
    expect(has(mounted, 'places.0.amount')).toBe(true);
    expect(has(mounted, 'places.1.amount')).toBe(false);
    await pick(2);
    expect(has(mounted, 'places.0.amount')).toBe(false);
});
