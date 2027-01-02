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
    tagsOf,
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
function serves(start: LoadedStart, more: Partial<TodayShopProps> & { day_ends_in?: number } = {}) {
    server.page = { ...SHOP, first: first(start), ...more } as unknown as typeof server.page;
}
async function openShop(props: Partial<TodayShopProps> & { day_ends_in?: number } = {}): Promise<Mounted> {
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
    mounted.change('shop-1.places.0.amount', '2,700');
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
        expect(valueOf(mounted, `shop-1.places.${at}.amount`)).toBe('');
        expect(mounted.find((props) => props.id === `shop-1.places.${at}.amount`).inputMode).toBe('decimal');
    }
    expect(valueOf(mounted, 'shop-1.first_day')).toBe('2027-01-18');
    await look();
    expect(server.sent).toEqual([]);
});

it('the start goes to the door as it was typed, and the card shows what the door says', async () => {
    const mounted = await openShop();
    mounted.change('shop-1.places.0.amount', '2,700');
    mounted.click('Who owes you?');
    mounted.change('shop-1.owed_to_us.0.person', 'Tess');
    mounted.click('What do you owe?');
    mounted.change('shop-1.we_owe.0.person', 'Aling Nena');
    mounted.change('shop-1.we_owe.0.what', 'Rice');
    mounted.change('shop-1.we_owe.0.amount', '1,150');
    mounted.click('Deposits that you hold');
    mounted.change('shop-1.deposits.0.person', 'Lorna');
    mounted.change('shop-1.deposits.0.amount', '0');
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
        ['shop-1.first_day', '2027-01-15'],
        ['shop-1.places.0.amount', '2700'],
        ['shop-1.places.2.amount', ''],
        ['shop-1.owed_to_us.0.person', 'Tess'],
        ['shop-1.we_owe.0.what', 'Rice'],
        ['shop-1.we_owe.0.amount', '1150'],
    ])
        expect(valueOf(mounted, id), id).toBe(value);
    mounted.change('shop-1.places.1.amount', '5,830');
    await look({ ...READY_START, start_now: { receipt: 'start-1' } });
    expect(mounted.text()).not.toContain('Load again');
    expect(last().blanks.owed_to_us).toEqual([{ person: 'tess', amount: '350' }]);
});

it('a place that is not offered any more stays until the person clears it', async () => {
    const blanks = { ...SAVED_START.blanks, places: [{ place: 'bank', amount: '45571' }] };
    const mounted = await openShop({ first: first({ ...SAVED_START, blanks }) });
    expect(mounted.text()).toContain('Not offered any more');
    expect(valueOf(mounted, 'shop-1.places.3.amount')).toBe('45571');
    mounted.change('shop-1.places.3.amount', '');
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
        expect(has(mounted, 'shop-1.places.0.amount')).toBe(card !== 'saved');
        if (card !== 'saved') expect(valueOf(mounted, 'shop-1.places.0.amount')).toBe('2,700');
        expect(server.phone.size).toBe(card === 'locked' ? 1 : 0);
        expect(
            new Set(server.sent.filter(({ action }) => action === 'start.numbers').map((sent) => sent.repeat_key)).size,
        ).toBe(1);
    });
});

it('numbers that somebody else saved are not saved over', async () => {
    const mounted = await openShop();
    mounted.change('shop-1.places.0.amount', '2,700');
    const now = { ...READY_START, start_now: { receipt: 'start-1' } };
    await look(now);
    serves(SAVED_START);
    await saveStart(mounted);
    expect(server.sent.filter(({ save }) => save)).toEqual([]);
    expect(mounted.text()).toContain('These numbers were changed. Load them again.');
    await tap(mounted, 'Load again');
    expect(valueOf(mounted, 'shop-1.we_owe.0.amount')).toBe('1150');
    expect(valueOf(mounted, 'shop-1.first_day')).toBe('2027-01-15');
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
    expect(valueOf(mounted, 'shop-1.places.0.amount')).toBe('2,700');
    const keys = server.sent.filter(({ action }) => action === 'start.numbers').map((sent) => sent.repeat_key);
    expect(new Set(keys).size).toBe(2);
    expect(mounted.text()).not.toContain('Load again');
});

it('the next card has the numbers that were saved', async () => {
    const mounted = await openTyped();
    await saveStart(mounted, DONE_START, LOOK_AT_UNDO);
    serves(SAVED_START);
    await tap(mounted, 'Change these numbers');
    expect(valueOf(mounted, 'shop-1.owed_to_us.0.amount')).toBe('350');
});

it.each<[string, Partial<TodayShopProps>, boolean]>([
    ['who may book and not set up shops', { canSave: false, canStart: true }, true],
    ['who may do both', { canSave: true, canStart: true }, true],
    ['who may only look', { canSave: false, canStart: false }, false],
])('a person %s', async (_name, may, isThere) => {
    const mounted = await openShop(may);
    expect(has(mounted, 'shop-1.places.0.amount')).toBe(isThere);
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
    expect(has(mounted, 'shop-1.places.2.amount')).toBe(true);
    const pick = async (at: number) => {
        let seen = 0;
        const radio = mounted.find((props) => props.type === 'radio' && props.name === 'shop' && seen++ === at);
        (radio.onChange as () => void)();
        await settle(mounted);
    };
    await pick(1);
    expect(has(mounted, 'shop-2.places.0.amount')).toBe(true);
    expect(has(mounted, 'shop-2.places.1.amount')).toBe(false);
    await pick(2);
    expect(mounted.text()).not.toContain('What is in each place?');
});

it('each of two cards has its own IDs, and a label reaches the box of its card', async () => {
    const mounted = await openShop({
        shops: [LOADED, { ...LOADED, shop: 'shop-2', name: 'The Carwash' }],
        first: {
            ...first(START, { ...START, shop: 'shop-2' }),
            shops: [CARINDERIA, { ...CARINDERIA, id: 'shop-2', name: 'The Carwash' }],
        },
    });
    const second = (fits: (props: Record<string, unknown>) => boolean) => tagsOf(mounted).filter(fits)[1];
    for (const list of ['Who owes you?', 'What do you owe?', 'Deposits that you hold']) {
        mounted.click(list);
        mounted.click(list);
    }
    const labels = tagsOf(mounted).filter(({ htmlFor }) => htmlFor);
    const ofShops = labels.map(({ htmlFor }) => (htmlFor as string).split('.')[0]);
    expect(ofShops).toEqual([...Array(4).fill('shop-1'), ...Array(4).fill('shop-2')]);
    expect(second(({ list }) => list === 'shop-2.people')).toBeDefined();

    const label = second(({ htmlFor, children }) => Boolean(htmlFor) && children === 'GCash');
    mounted.change(label.htmlFor as string, '5,830');
    await look(READY_START);
    expect(last().blanks).toMatchObject({ shop: 'shop-2', places: [{}, {}, { place: 'gcash', amount: '5,830' }] });
    const line = { line: 3, blank: 'amount', why: 'Write an amount, such as 1,500 or 90.50.' };
    server.replies.push({ answer: 'needs_blank', blanks: [{ name: 'places', why: 'Line 3', lines: [line] }] });
    (second((props) => 'onSubmit' in props).onSubmit as (event: object) => void)({ preventDefault: () => {} });
    await settle(mounted);
    expect(mounted.find(({ id }) => id === label.htmlFor)['aria-describedby']).toBe('shop-2.places.2.amount-why');
});

describe('an owner with two shops taps the other shop and comes back', () => {
    const OTHER = { ...START, shop: 'shop-2' };
    const both = (start: LoadedStart) => ({
        canSave: true,
        shops: [LOADED, { ...LOADED, shop: 'shop-2', name: 'The Carwash' }],
        first: { ...first(start, OTHER), shops: [CARINDERIA, { ...CARINDERIA, id: 'shop-2', name: 'The Carwash' }] },
    });
    const pick = async (mounted: Mounted, at: number) => {
        const radios = tagsOf(mounted).filter(({ type, name }) => type === 'radio' && name === 'shop');
        (radios[at].onChange as () => void)();
        await settle(mounted);
    };
    /** The numbers of the first shop are typed and saved, and from then on the server has them. */
    async function saved(): Promise<Mounted> {
        const mounted = await openShop(both(START));
        mounted.change('shop-1.places.0.amount', '2,700');
        await look(READY_START);
        serves(SAVED_START, both(SAVED_START));
        await saveStart(mounted, DONE_START, LOOK_AT_UNDO);
        return mounted;
    }
    const undone = { answer: 'done', receipt: { ...RECEIPT, id: 'undo-1', action: 'undo' } };

    it('after a save the card shows the saved numbers, also when the page gets no answer any more', async () => {
        const mounted = await saved();
        server.page = null;
        await pick(mounted, 1);
        expect(valueOf(mounted, 'shop-2.places.0.amount')).toBe('');
        await pick(mounted, 0);
        expect(valueOf(mounted, 'shop-1.places.0.amount')).toBe('2700');
        expect(valueOf(mounted, 'shop-1.we_owe.0.amount')).toBe('1150');
    });

    it('after an Undo the card shows that nothing stands, also when the page gets no answer any more', async () => {
        const mounted = await saved();
        serves(START, both(START));
        await tap(mounted, 'Undo', undone);
        expect(mounted.text()).toContain('Taken back');
        server.page = null;
        await pick(mounted, 1);
        await pick(mounted, 0);
        expect(valueOf(mounted, 'shop-1.places.0.amount')).toBe('');
    });

    it('while "Load again" is on its way, and the typed numbers stay, also after a reload', async () => {
        const mounted = await openShop(both(START));
        mounted.change('shop-1.places.0.amount', '2,700');
        await look({ ...READY_START, start_now: { receipt: 'start-1' } });
        serves(SAVED_START, both(SAVED_START));
        server.pageAfter = 1_000;
        await tap(mounted, 'Load again');
        await pick(mounted, 1);
        server.replies.push({ ...READY_START, start_now: { receipt: 'start-1' } });
        await pick(mounted, 0);
        await vi.advanceTimersByTimeAsync(1_000);
        await settle(mounted);
        expect(valueOf(mounted, 'shop-1.places.0.amount')).toBe('2,700');
        expect([...server.tab.values()].join()).toContain('2,700');
    });

    it('while the Undo is on its way, and the card shows what stands after it', async () => {
        const mounted = await saved();
        let answer = (_reply: object) => {};
        await tap(mounted, 'Undo', new Promise<object>((come) => (answer = come)));
        await pick(mounted, 1);
        serves(START, both(START));
        answer(undone);
        await settle(mounted);
        await pick(mounted, 0);
        expect(valueOf(mounted, 'shop-1.places.0.amount')).toBe('');
        expect(valueOf(mounted, 'shop-1.first_day')).toBe('2027-01-18');
    });
});

describe('the day of the shop ends at four while the page stays open', () => {
    const TOMORROW = { ...START, shop_today: '2027-01-19' };
    /** An hour before midnight, and then the seconds go by. Nobody looks at the page or touches it. */
    async function overnight(
        during: (mounted: Mounted) => Promise<void>,
        next: LoadedStart = TOMORROW,
        start: LoadedStart = START,
    ) {
        const now = { first: first(start), day_ends_in: 5 * 3600 };
        const mounted = await openShop(now);
        await during(mounted);
        const before = valueOf(mounted, 'shop-1.first_day');
        serves(next);
        await vi.advanceTimersByTimeAsync(5 * 3_600_000);
        await settle(mounted);
        expect(valueOf(mounted, 'shop-1.first_day')).toBe(before);
        expect(server.asked).toHaveLength(1);
        await vi.advanceTimersByTimeAsync(1_000);
        await settle(mounted);
        expect(server.asked).toHaveLength(2);
        return mounted;
    }

    it('an untouched card follows to the new day', async () => {
        const mounted = await overnight(async () => {});
        expect(valueOf(mounted, 'shop-1.first_day')).toBe('2027-01-19');
    });

    it('a typed card keeps its day and its numbers', async () => {
        const mounted = await overnight(async (mounted) => {
            mounted.change('shop-1.places.0.amount', '2,700');
            await look(READY_START);
        });
        expect(valueOf(mounted, 'shop-1.first_day')).toBe('2027-01-18');
        expect(valueOf(mounted, 'shop-1.places.0.amount')).toBe('2,700');
    });

    it('first numbers that stand keep their first day', async () => {
        const mounted = await overnight(async () => {}, { ...SAVED_START, shop_today: '2027-01-19' }, SAVED_START);
        expect(valueOf(mounted, 'shop-1.first_day')).toBe('2027-01-15');
    });
});

describe('typed numbers keep the receipt that they were typed against', () => {
    /** The person saves and takes it back, and then this stands. */
    async function takenBack(stands: LoadedStart): Promise<Mounted> {
        const mounted = await openTyped();
        await saveStart(mounted, DONE_START, LOOK_AT_UNDO);
        await tap(mounted, 'Undo', { answer: 'done', receipt: { ...RECEIPT, id: 'undo-1', action: 'undo' } });
        serves(stands);
        await tap(mounted, 'Change these numbers');
        return mounted;
    }

    it('numbers that somebody else saved after the Undo are not saved over', async () => {
        const mounted = await takenBack({ ...SAVED_START, receipt: 'start-2' });
        const now = { ...READY_START, start_now: { receipt: 'start-2' } };
        await saveStart(mounted, now);
        await saveStart(mounted);
        expect(server.sent.filter(({ action, save }) => action === 'start.numbers' && save)).toHaveLength(1);
        expect(mounted.text()).toContain('These numbers were changed. Load them again.');
        expect(valueOf(mounted, 'shop-1.places.0.amount')).toBe('2,700');
        await tap(mounted, 'Load again');
        expect(valueOf(mounted, 'shop-1.we_owe.0.amount')).toBe('1150');
    });

    it('nothing stands after the Undo, so they are saved', async () => {
        const mounted = await takenBack(START);
        await look(READY_START);
        await saveStart(mounted, DONE_START, LOOK_AT_UNDO);
        expect(server.sent.filter(({ action, save }) => action === 'start.numbers' && save)).toHaveLength(2);
    });
});

describe('a card in work has a box for each place that the shop has now', () => {
    const bank = { id: 'bank', name: 'BPI', takes_money: true, is_wallet: false };
    const WITH_BANK = { ...CARINDERIA, places: [...CARINDERIA.places, bank] };
    const WITHOUT_BOX = { ...CARINDERIA, places: CARINDERIA.places.filter(({ id }) => id !== 'box') };
    const now = { ...first(START), shops: [WITH_BANK] };
    /** The page asks for its newest values, and gets this shop. */
    const comes = async (mounted: Mounted, shop: typeof CARINDERIA) => {
        serves(START, { first: { ...first(START), shops: [shop] } });
        await vi.advanceTimersByTimeAsync(86_401_000);
        await settle(mounted);
    };

    it('while numbers are typed', async () => {
        const mounted = await openTyped();
        await comes(mounted, WITH_BANK);
        expect(valueOf(mounted, 'shop-1.places.0.amount')).toBe('2,700');
        expect(valueOf(mounted, 'shop-1.places.3.amount')).toBe('');
        await look({ ...READY_START, not_known_yet: ['GCash', 'BPI'] });
        expect((last().blanks.places as unknown[])[3]).toEqual({ place: 'bank', amount: '' });
        expect(mounted.text()).toContain('Not known yet: GCash, BPI');
    });

    it('after a reload', async () => {
        await openTyped();
        const again = await openShop({ first: now });
        expect(valueOf(again, 'shop-1.places.0.amount')).toBe('2,700');
        expect(again.text()).toContain('BPI');
        await look(READY_START);
        expect(last().blanks.places).toHaveLength(4);
    });

    it('after a save without an answer, once it has one', async () => {
        const mounted = await openTyped();
        await saveStart(mounted, 'lost');
        await comes(mounted, WITH_BANK);
        expect(has(mounted, 'shop-1.places.3.amount')).toBe(false);
        await saveStart(mounted, { answer: 'refused', why: 'GCash has a first number already.' });
        expect(server.sent.at(-1)!.blanks).toEqual(server.sent.at(-2)!.blanks);
        expect(has(mounted, 'shop-1.places.3.amount')).toBe(true);
        await look(READY_START);
    });

    it('and an empty box of a place that goes is no line', async () => {
        const mounted = await openTyped();
        await comes(mounted, WITHOUT_BOX);
        await look(READY_START);
        expect(last().blanks.places).toEqual([
            { place: 'drawer', amount: '2,700' },
            { place: '', amount: '' },
            { place: 'gcash', amount: '' },
        ]);
    });

    it('and a saved place without a number has no box when it is not offered', async () => {
        const places = [{ place: 'old' } as unknown as Record<string, string>];
        const mounted = await openShop({ first: first({ ...SAVED_START, blanks: { ...SAVED_START.blanks, places } }) });
        expect(mounted.text()).not.toContain('Not offered any more');
    });
});
