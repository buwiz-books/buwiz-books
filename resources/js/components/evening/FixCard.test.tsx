import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Blanks, DayNumbers } from '@/types/act';
import type { Evening } from './Boxes';
import { asOnTheDay, savedBoxes } from './fixOf';
import {
    CARINDERIA,
    DAY,
    JANUARY_18,
    NO_NUMBERS,
    OPEN,
    PAGE,
    READY,
    RECEIPT,
    SAVED,
    SOFTWARE,
    look,
    open,
    save,
    server,
    settle,
    startServer,
    stopServer,
    tap,
    type Mounted,
    type Reply,
} from './testEvening';

const page = vi.hoisted(() => ({ url: '', replace: vi.fn<(visit: object) => void>() }));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: { replace: page.replace },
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

beforeEach(() => {
    page.url = '/w/carinderia/today';
    startServer();
});
afterEach(stopServer);

const LOOK_AT_UNDO = { answer: 'ready', lines: [], seen_hash: 'undo-1' };
const line = (account: string, side: 'debit' | 'credit', amount: string) => ({
    account_id: account,
    account,
    side,
    amount,
    day: '2027-01-18',
});
/** "The market was 1,400", as the door shows it. */
const WILL_BE: DayNumbers = {
    ...JANUARY_18,
    sold: '3750',
    paid_out: '1990',
    costs: JANUARY_18.costs.map((cost) => (cost.what === 'Market' ? { ...cost, amount: '1400' } : cost)),
};
const FIX_READY = {
    answer: 'ready',
    currency: 'PHP',
    day: '2027-01-18',
    was: JANUARY_18,
    will_be: WILL_BE,
    takes_back: [line('Sales Revenue', 'debit', '3850')],
    lines: [line('Sales Revenue', 'credit', '3750')],
    seen_hash: 'fix-hash-1',
};
const FIX_RECEIPT = { ...RECEIPT, id: 'fix-1', action: 'day.fix' };
const FIX_DONE = { answer: 'done', receipt: FIX_RECEIPT };
const FIXED_DAY = { ...DAY, numbers: WILL_BE, receipt_id: 'fix-1' };
const FIXED: Evening = { ...SAVED, one_invoice: '3750', receipt_id: 'fix-1' };
const refused = (why: string, more = {}) => ({ answer: 'refused', why, ...more });
const GONE = 'This line is not in the saved day any more. Look at the day again.';
const KEPT = 'books.act.1:1:carinderia:day.fix:shop-1';

const valueOf = (mounted: Mounted, id: string) => mounted.find((props) => props.id === id).value;
const has = (mounted: Mounted, id: string) => {
    try {
        return Boolean(mounted.find((props) => props.id === id));
    } catch {
        return false;
    }
};
const fixes = () => server.sent.filter(({ action }) => action === 'day.fix');
/** What the last request changes, without the lines that hold nothing. */
const changed = () => {
    const { shop: _shop, day: _day, ...blanks } = fixes().at(-1)!.blanks;
    return Object.fromEntries(
        Object.entries(blanks).map(([name, value]) => [
            name,
            Array.isArray(value) ? value.filter((one) => Object.values(one).some(Boolean)) : value,
        ]),
    );
};
const drawerOf = ({ drawer_now: counted }: DayNumbers) => (counted === null ? null : 'drawer');
/** The boxes of the saved January 18. */
async function openFix(numbers = JANUARY_18, shop = CARINDERIA): Promise<Mounted> {
    const mounted = await open(
        { evening: SAVED, shops: [shop] },
        { ...DAY, numbers, drawer_id: drawerOf(numbers) },
        LOOK_AT_UNDO,
    );
    await tap(mounted, 'Fix the day');
    return mounted;
}
async function openChanged(): Promise<Mounted> {
    const mounted = await openFix();
    mounted.change('paid_out.0.amount', '1,400');
    await look(FIX_READY);
    return mounted;
}
/** The page asks for its newest values, and gets this evening. */
const comes = async (mounted: Mounted, evening: Evening, ...replies: Reply[]) => {
    server.page = { ...PAGE, evening };
    server.replies.push(...replies);
    await vi.advanceTimersByTimeAsync(86_401_000);
    await settle(mounted);
};

it('the boxes hold the saved numbers, and nothing is asked before a change', async () => {
    const mounted = await openFix();
    for (const [id, value] of [
        ['drawer_now', '3270'],
        ['i_took', '300'],
        ['stays_for_tomorrow', '2700'],
        ['wallet-gcash', '780'],
        ['paid_out.0.what', 'Market'],
        ['paid_out.0.amount', '1500'],
        ['paid_out.2.what', 'Ice'],
        ['not_paid.0.person', 'Dodong'],
        ['old_debts_paid.0.amount', '150'],
    ])
        expect(valueOf(mounted, id), id).toBe(value);
    expect(has(mounted, 'drawer_start')).toBe(false);
    await look();
    expect(fixes()).toEqual([]);
    expect(server.focused.at(-1)).toBe('Monday, January 18, 2027');
});

it('the market was 1,400: the card shows both changes, and then the day is saved with them', async () => {
    const mounted = await openChanged();
    for (const shown of ['Sold₱3,850₱3,750', 'Paid out₱2,090₱1,990', 'Taken backSales Revenue₱3,850.00'])
        expect(mounted.text()).toContain(shown);
    expect(mounted.text()).not.toContain('I took₱');
    expect(fixes()).toMatchObject([{ save: false }]);
    expect(changed()).toEqual({ paid_out: [{ line: 'line-market', amount: '1,400' }] });

    server.page = { ...PAGE, evening: FIXED };
    await save(mounted, FIX_DONE, FIXED_DAY, LOOK_AT_UNDO);
    expect(fixes().at(-1)).toMatchObject({ save: true, seen_hash: 'fix-hash-1' });
    expect(mounted.text()).toContain('Sold₱3,750');
    expect(mounted.text()).toContain('One invoice for all small sales of today: ₱3,750.');
    expect([...server.tab.keys(), ...server.phone.keys()]).toEqual([]);
});

it('the Undo of the fix brings the day back as it was, and the next fix begins with nothing changed', async () => {
    const mounted = await openChanged();
    server.page = { ...PAGE, evening: FIXED };
    await save(mounted, FIX_DONE, FIXED_DAY, LOOK_AT_UNDO);
    server.page = { ...PAGE, evening: SAVED };
    await tap(
        mounted,
        'Undo',
        { answer: 'done', receipt: { ...RECEIPT, id: 'undo-1', action: 'undo' } },
        DAY,
        LOOK_AT_UNDO,
    );
    await settle(mounted);
    expect(server.sent.find(({ action, save: isSave }) => action === 'undo' && isSave)?.blanks).toEqual({
        receipt: 'fix-1',
    });
    expect(mounted.text()).toContain('Sold₱3,850');
    expect(mounted.text()).not.toContain('Taken back');
    await tap(mounted, 'Fix the day');
    expect(valueOf(mounted, 'paid_out.0.amount')).toBe('1500');
});

describe('only what the person changes goes to the door', () => {
    const DEPOSIT = { line: 'line-in', why: 'deposit', person: { id: 'nene', name: 'Nene' }, amount: '200' };
    const box = { id: 'box', name: 'Box at Home' };
    const FULL: DayNumbers = {
        ...JANUARY_18,
        said_total: '3900',
        wallet_in: [...JANUARY_18.wallet_in, { place: { id: 'bank', name: 'Old Bank' }, amount: '40' }],
        costs: [...JANUARY_18.costs, { ...JANUARY_18.costs[0], line: 'line-gas', what: 'Gas', place: box }],
        money_in_no_sale: [{ ...DEPOSIT, place: box }],
    };
    it.each<[string, Array<[string, string]>, Blanks]>([
        ['the drawer', [['drawer_now', '3,390']], { drawer_now: '3,390' }],
        ['what was taken', [['i_took', '200']], { i_took: '200' }],
        ['what stays', [['stays_for_tomorrow', '2,820']], { stays_for_tomorrow: '2,820' }],
        ['the register', [['said_total', '4,000']], { said_total: '4,000' }],
        ['a wallet', [['wallet-gcash', '700']], { wallet_in: [{ place: 'gcash', amount: '700' }] }],
        ['another place', [['wallet_in.1.amount', '50']], { wallet_in: [{ place: 'bank', amount: '50' }] }],
        ['the words of a cost', [['paid_out.2.what', 'Water']], { paid_out: [{ line: 'line-ice', what: 'Water' }] }],
        ['a cost that goes', [['paid_out.2.amount', '0']], { paid_out: [{ line: 'line-ice', amount: '0' }] }],
        // An empty blank would leave the box as its place.
        ['a cost of the drawer', [['paid_out.3.from', '']], { paid_out: [{ line: 'line-gas', from: 'drawer' }] }],
        ['a person', [['not_paid.0.person', 'Kiko']], { not_paid: [{ line: 'line-dodong', person: 'Kiko' }] }],
        ['an old debt', [['old_debts_paid.0.amount', '90']], { old_debts_paid: [{ line: 'line-tess', amount: '90' }] }],
        [
            'a why',
            [['money_in_no_sale.0.why', 'borrowed']],
            { money_in_no_sale: [{ line: 'line-in', why: 'borrowed' }] },
        ],
        [
            'the same number again',
            [
                ['i_took', '200'],
                ['i_took', '300'],
                ['drawer_now', '1'],
            ],
            { drawer_now: '1' },
        ],
        [
            'a number that is cleared stands',
            [
                ['i_took', ''],
                ['drawer_now', '1'],
            ],
            { i_took: '', drawer_now: '1' },
        ],
        [
            'a line that is cleared stands',
            [
                ['paid_out.0.amount', ''],
                ['drawer_now', '1'],
            ],
            { paid_out: [], drawer_now: '1' },
        ],
        [
            'a wallet that is cleared stands',
            [
                ['wallet-gcash', ''],
                ['drawer_now', '1'],
            ],
            { wallet_in: [], drawer_now: '1' },
        ],
    ])('%s', async (_name, steps, blanks) => {
        const mounted = await openFix(FULL);
        for (const [id, value] of steps) {
            mounted.change(id, value);
            if (value && id !== 'not_paid.0.person') expect(valueOf(mounted, id)).toBe(value);
        }
        await look(FIX_READY);
        expect(changed()).toEqual(blanks);
    });

    it('a cleared box shows what stands, and stays in its place', async () => {
        const mounted = await openFix(FULL);
        for (const [id, stands] of [
            ['i_took', '300'],
            ['wallet-gcash', '780'],
            ['paid_out.1.amount', '500'],
            ['not_paid.0.person', 'Dodong'],
        ]) {
            mounted.change(id, '');
            expect(valueOf(mounted, id)).toBe('');
            expect(mounted.find((props) => props.id === id).placeholder).toBe(stands);
        }
        expect(valueOf(mounted, 'paid_out.2.what')).toBe('Ice');
        await look();
        expect(fixes()).toEqual([]);
    });

    it('a new line comes after the saved ones, and its sentence stands at it', async () => {
        const mounted = await openFix();
        mounted.find((props) => props['aria-label'] === 'Add: Paid out');
        (mounted.find((props) => props['aria-label'] === 'Add: Paid out').onClick as () => void)();
        mounted.change('paid_out.3.what', 'Gas');
        const why = 'Write an amount, such as 1,500 or 90.50.';
        mounted.change('paid_out.3.amount', '1,50');
        const needs = { name: 'paid_out', why: `Line 4, amount: ${why}`, lines: [{ line: 4, blank: 'amount', why }] };
        await save(mounted, { answer: 'needs_blank', blanks: [needs] });
        expect(fixes()[0].blanks.paid_out).toEqual([{}, {}, {}, { what: 'Gas', amount: '1,50', person: '', from: '' }]);
        expect(mounted.find((props) => props.id === 'paid_out.3.amount')['aria-invalid']).toBe(true);
        expect(server.focused.at(-1)).toBe('paid_out.3.amount');
    });

    it('a sale after the count goes with the answer whether the total has it', async () => {
        const mounted = await openFix();
        await tap(mounted, 'A sale after the count');
        mounted.change('sale_after', '120');
        const needs = [{ name: 'is_inside', why: 'Is this sale in the total already?' }];
        await save(mounted, { answer: 'needs_blank', blanks: needs });
        expect(mounted.text()).toContain('Is this sale in the total already?');
        expect(changed()).toEqual({ sale_after: '120' });
        mounted.change('is_inside-no', '');
        await look(FIX_READY);
        expect(changed()).toEqual({ sale_after: '120', is_inside: false });
    });

    it('a day without a count has no box of the drawer', async () => {
        const numbers = { ...NO_NUMBERS, sold: '5000', wallet_in: JANUARY_18.wallet_in };
        const mounted = await openFix(numbers, SOFTWARE);
        for (const id of ['drawer_now', 'stays_for_tomorrow', 'i_took']) expect(has(mounted, id), id).toBe(false);
        expect(mounted.text()).not.toContain('A sale after the count');
        expect(mounted.text()).not.toContain('0 takes a line out.');
    });

    describe('a choice shows what is sent, with the places of the saved day', () => {
        const GAVE_UP = {
            ...CARINDERIA,
            drawer_id: null,
            has_drawer: false,
            places: CARINDERIA.places.filter(({ id }) => id !== 'drawer'),
        };
        const NO_DRAWER = { ...NO_NUMBERS, sold: '5000', wallet_in: JANUARY_18.wallet_in, costs: FULL.costs.slice(3) };
        /** What the choice says, and what it offers. */
        const choice = (mounted: Mounted, id: string) => {
            const { value, children } = mounted.find((props) => props.id === id);
            const { none, options } = (
                children as { props: { none: string; options: Array<{ id: string; name: string }> } }
            ).props;
            return {
                says: value === '' ? none : options.find((one) => one.id === value)?.name,
                offers: options.map(({ name }) => name),
            };
        };
        const OTHERS = ['Box at Home', 'GCash'];
        const from = (place: string) => ({ paid_out: [{ line: 'line-gas', from: place }] });
        const into = (place: string) => ({ money_in_no_sale: [{ line: 'line-in', place }] });
        it.each<[string, DayNumbers, typeof CARINDERIA, string, string, string, Blanks | null]>([
            ['the drawer', FULL, CARINDERIA, 'paid_out.3.from', '', 'The drawer', from('drawer')],
            ['a drawer that the shop gave up', FULL, GAVE_UP, 'paid_out.3.from', '', 'The drawer', from('drawer')],
            ['into it', FULL, GAVE_UP, 'money_in_no_sale.0.place', '', 'The drawer', into('drawer')],
            ['another place', FULL, GAVE_UP, 'paid_out.3.from', 'gcash', 'GCash', from('gcash')],
            ['a drawer that the shop got later', NO_DRAWER, CARINDERIA, 'paid_out.0.from', '', 'Box at Home', null],
            ['and it by its name', NO_DRAWER, CARINDERIA, 'paid_out.0.from', 'drawer', 'Cash on Hand', from('drawer')],
            ['no why', FULL, CARINDERIA, 'money_in_no_sale.0.why', '', 'Deposit', null],
        ])('%s', async (_name, numbers, shop, id, value, says, blanks) => {
            const mounted = await openFix(numbers, shop);
            if (!id.endsWith('why')) expect(choice(mounted, id).offers).toEqual(expect.arrayContaining(OTHERS));
            expect(choice(mounted, id).offers.includes('Cash on Hand')).toBe(numbers === NO_DRAWER);
            mounted.change(id, value);
            expect(choice(mounted, id).says).toBe(says);
            await look(...(blanks ? [FIX_READY] : []));
            if (blanks) expect(changed()).toEqual(blanks);
            else expect(fixes()).toEqual([]);
        });
    });

    it('a place and a person of the day keep their names when they are not offered any more', () => {
        const { shop, people } = asOnTheDay(CARINDERIA, PAGE.people, FULL, 'drawer');
        expect(shop.places.find(({ id }) => id === 'bank')?.name).toBe('Old Bank');
        expect(people.find(({ id }) => id === 'nene')?.name).toBe('Nene');
        expect(shop.places.filter(({ id }) => id === 'gcash')).toHaveLength(1);
    });

    it('a count that stays as a whole is an empty box', () => {
        const numbers = { ...JANUARY_18, stays_for_tomorrow: '3270', to_box: '0', i_took: '0' };
        expect(savedBoxes(numbers, 'drawer')).toMatchObject({ stays_for_tomorrow: '', i_took: '' });
    });
});

const NOTHING = 'Nothing is different. The day stays as it is saved.';
describe('the table of what the card of a fix does', () => {
    it.each<[string, Reply[], string, 'boxes' | 'locked' | 'day']>([
        ['done', [FIX_DONE, FIXED_DAY], 'Sold₱3,750', 'day'],
        ['already done', [{ ...FIX_DONE, answer: 'already_done' }, FIXED_DAY], 'Sold₱3,750', 'day'],
        ['already taken back', [{ ...FIX_DONE, answer: 'already_taken_back' }, DAY], 'Sold₱3,850', 'day'],
        ['nothing is different', [refused(NOTHING, { receipt: RECEIPT }), DAY], NOTHING, 'day'],
        ['refused', [refused(GONE)], GONE, 'boxes'],
        [
            'needs a blank',
            [{ answer: 'needs_blank', blanks: [{ name: 'paid_out', why: 'Each line once.' }] }],
            'Each line once.',
            'boxes',
        ],
        ['another one?', [{ answer: 'question', question: 'another_one', words: 'Another?' }], 'Another?', 'boxes'],
        [
            'a closed month',
            [{ answer: 'question', question: 'closed_month', words: 'Today?' }],
            'Write it today',
            'boxes',
        ],
        [
            'look again',
            [{ ...FIX_READY, answer: 'question', question: 'look_again', words: 'Look.' }],
            'Look.',
            'boxes',
        ],
        ['a gap', [{ answer: 'question', question: 'gap', words: 'What happened?' }], 'What happened?', 'boxes'],
        ['no answer', ['lost'], 'No answer yet. Save again.', 'locked'],
        ['signed out', ['signed out'], 'You are signed out. Your numbers are kept.', 'boxes'],
    ])('%s', async (_name, replies, shows, card) => {
        const mounted = await openChanged();
        await save(mounted, ...replies, ...(card === 'day' ? [LOOK_AT_UNDO] : []));
        await settle(mounted);
        expect(mounted.text()).toContain(shows);
        expect(has(mounted, 'paid_out.0.amount')).toBe(card !== 'day');
        if (card !== 'day') expect(valueOf(mounted, 'paid_out.0.amount')).toBe('1,400');
        expect([...server.tab.keys()]).toEqual(card === 'day' ? [] : [KEPT]);
        expect(server.phone.size).toBe(card === 'locked' ? 1 : 0);
        expect(new Set(fixes().map(({ repeat_key }) => repeat_key)).size).toBe(1);
        if (card === 'locked') expect(mounted.text()).not.toContain('Back to the day');
    });

    it('No to "another one?" keeps the other numbers', async () => {
        const mounted = await openChanged();
        await save(mounted, { answer: 'question', question: 'another_one', words: 'Another?' });
        await tap(mounted, 'No');
        expect(valueOf(mounted, 'paid_out.0.amount')).toBe('1,400');
    });

    it('a locked fix comes back with the day under it, also after another phone changed it', async () => {
        await save(await openChanged(), 'lost');
        const again = await open({ evening: FIXED }, refused('No.'));
        expect(again.text()).toContain('Save again');
        expect(valueOf(again, 'paid_out.1.what')).toBe('Helper');
        expect(valueOf(again, 'paid_out.0.amount')).toBe('1,400');
        await save(again, 'lost');
        await tap(again, 'Leave this one');
        await tap(again, 'Leave it', FIXED_DAY, LOOK_AT_UNDO);
        expect(again.text()).toContain('Sold₱3,750');
    });
});

describe('the table of a day that changes under a fix', () => {
    const CHANGED = 'January 18, 2027 was changed. Load it again.';
    const NOT_SAVED = 'January 18, 2027 is not saved any more. Nothing was changed.';
    it.each<[string, boolean, Evening, Reply[], string, string, boolean]>([
        ['typed, and the same save', true, SAVED, [], 'Back to the day', '1,400', true],
        ['typed, and another save', true, FIXED, [refused(GONE)], CHANGED, '1,400', true],
        ['typed, and the day is open', true, OPEN, [refused('Not saved.')], NOT_SAVED, '1,400', false],
        ['typed, and a rest day', true, { ...OPEN, state: 'rest' }, [refused('Not saved.')], NOT_SAVED, '1,400', false],
        ['typed, and unknown', true, { ...SAVED, state: 'unknown' }, [], 'Back to the day', '1,400', true],
        ['nothing typed, and the same save', false, SAVED, [], 'Back to the day', '1500', true],
        ['nothing typed, and another save', false, FIXED, [FIXED_DAY, LOOK_AT_UNDO], 'Sold₱3,750', '', false],
        ['nothing typed, and the day is open', false, OPEN, [], 'We were closed', '', true],
        ['nothing typed, and a rest day', false, { ...OPEN, state: 'rest' }, [], 'We were open', '', false],
    ])('%s', async (_name, isTyped, evening, replies, shows, market, hasSave) => {
        const mounted = isTyped ? await openChanged() : await openFix();
        await comes(mounted, evening, ...replies);
        expect(mounted.text()).toContain(shows);
        if (market) expect(valueOf(mounted, 'paid_out.0.amount')).toBe(market);
        else expect(has(mounted, 'paid_out.2.amount')).toBe(false);
        expect(/Save(?!d)/.test(mounted.text())).toBe(hasSave);
    });

    it('the boxes stay under the person who types the last number back', async () => {
        const mounted = await openChanged();
        await comes(mounted, FIXED, refused(GONE));
        mounted.enter('paid_out.0.amount');
        mounted.change('paid_out.0.amount', '1500');
        await settle(mounted);
        expect(mounted.hasFocus('paid_out.0.amount')).toBe(true);
    });

    it.each<[string, Evening, Reply[], string]>([
        ['another save', FIXED, [FIXED_DAY, LOOK_AT_UNDO], 'Sold₱3,750'],
        ['the day is open', OPEN, [], 'We were closed'],
    ])(
        '"Load again" asks, and leaves the numbers only for what is there now: %s',
        async (_name, evening, next, shows) => {
            const mounted = await openChanged();
            await comes(mounted, evening, refused(GONE));
            server.page = null;
            await tap(mounted, 'Load again');
            expect(mounted.text()).toContain('Your numbers for January 18, 2027 are not saved. Leave them?');
            await tap(mounted, 'Leave them');
            expect(mounted.text()).toContain('No answer yet. Try again.');
            expect(valueOf(mounted, 'paid_out.0.amount')).toBe('1,400');

            server.page = { ...PAGE, evening };
            await tap(mounted, 'Load again');
            await tap(mounted, 'Leave them', ...next);
            await settle(mounted);
            expect(mounted.text()).toContain(shows);
            expect([...server.tab.keys()]).toEqual([]);
        },
    );

    it('"Back to the day" asks only about a change', async () => {
        const mounted = await openFix();
        await tap(mounted, 'Back to the day', DAY, LOOK_AT_UNDO);
        expect(mounted.text()).toContain('Saved at 8:41 pm.');
        await tap(mounted, 'Fix the day');
        mounted.change('drawer_now', '3,300');
        await look(FIX_READY);
        await tap(mounted, 'Back to the day');
        await tap(mounted, 'Keep');
        expect(valueOf(mounted, 'drawer_now')).toBe('3,300');
    });

    it('a new day of the shop leaves the fix on its day, and "Go on" asks about it', async () => {
        const mounted = await openChanged();
        await comes(mounted, { ...SAVED, shop_today: '2027-01-19' });
        expect(valueOf(mounted, 'paid_out.0.amount')).toBe('1,400');
        server.page = {
            ...PAGE,
            today: '2027-01-19',
            evening: { ...OPEN, day: '2027-01-19', shop_today: '2027-01-19' },
        };
        await tap(mounted, 'Go on to January 19, 2027');
        await tap(mounted, 'Leave them');
        await settle(mounted);
        expect(mounted.text()).toContain('Tuesday, January 19, 2027');
        expect([...server.tab.keys()]).toEqual([]);
    });
});

describe('after a reload', () => {
    it('a fix that changes something is there with its boxes and its sum', async () => {
        await openChanged();
        const again = await open({ evening: SAVED }, FIX_READY);
        expect(valueOf(again, 'paid_out.0.amount')).toBe('1,400');
        expect(valueOf(again, 'paid_out.1.what')).toBe('Helper');
        expect(again.text()).toContain('₱3,750');
        // The last change goes, and the boxes stay.
        again.change('paid_out.0.amount', '1500');
        expect(valueOf(again, 'paid_out.0.amount')).toBe('1500');
        const last = await open({ evening: SAVED }, DAY, LOOK_AT_UNDO);
        expect(last.text()).toContain('Saved at 8:41 pm.');
    });

    it('a fix that changes nothing is not there', async () => {
        await openFix();
        const again = await open({ evening: SAVED }, DAY, LOOK_AT_UNDO);
        expect(again.text()).toContain('Saved at 8:41 pm.');
    });

    it('a fix of a day that the address does not give any more is there', async () => {
        page.url = '/w/carinderia/today?shop=shop-1&day=2027-01-18';
        await openChanged();
        const again = await open({ evening: null }, FIX_READY);
        expect(valueOf(again, 'paid_out.0.amount')).toBe('1,400');
        expect(again.text()).not.toContain('is not saved any more');
    });
});

describe('the button "Fix the day" of a cost leads to an address', () => {
    const address = '/w/carinderia/today?shop=shop-1&day=2027-01-18';
    beforeEach(() => {
        page.url = `${address}#fix`;
        page.replace.mockReset();
        window.location.hash = '#fix';
    });

    it('which opens the fix of that day, and the page in the history has no mark after it', async () => {
        const mounted = await open({ evening: SAVED }, DAY, LOOK_AT_UNDO);
        expect(valueOf(mounted, 'paid_out.0.amount')).toBe('1500');
        expect(server.focused).toEqual([]);
        expect(page.replace.mock.calls).toEqual([[{ url: address, preserveState: true, preserveScroll: true }]]);
    });

    it('which opens the fix of a page that the browser loads, whose own address has no mark', async () => {
        page.url = address;
        const mounted = await open({ evening: SAVED }, DAY, LOOK_AT_UNDO);
        expect(valueOf(mounted, 'paid_out.0.amount')).toBe('1500');
        expect(page.replace).toHaveBeenCalledTimes(1);
    });

    it('which opens nothing when Back brings the page without the mark', async () => {
        await open({ evening: SAVED }, DAY, LOOK_AT_UNDO);
        page.url = (page.replace.mock.lastCall![0] as { url: string }).url;
        window.location.hash = '';
        const back = await open({ evening: SAVED }, DAY, LOOK_AT_UNDO);
        expect(has(back, 'paid_out.0.amount')).toBe(false);
        expect(back.text()).toContain('Saved at 8:41 pm.');
    });

    it('which shows an open day with its boxes, also when it is saved later', async () => {
        const mounted = await open({ evening: OPEN });
        expect(mounted.text()).toContain('We were closed');
        await comes(mounted, SAVED, DAY, LOOK_AT_UNDO);
        expect(mounted.text()).toContain('Saved at 8:41 pm.');
    });

    it.each<[string, (mounted: Mounted) => Promise<void>]>([
        [
            'is saved',
            async (mounted) => {
                server.page = { ...PAGE, evening: FIXED };
                await save(mounted, FIX_DONE, FIXED_DAY, LOOK_AT_UNDO);
                expect(mounted.text()).toContain('Sold₱3,750');
            },
        ],
        [
            'is left',
            async (mounted) => {
                server.page = { ...PAGE, evening: SAVED };
                await tap(mounted, 'Back to the day');
                await tap(mounted, 'Leave them', DAY, LOOK_AT_UNDO);
                expect(mounted.text()).toContain('Sold₱3,850');
            },
        ],
    ])('which shows a kept fix, and no other one when that %s', async (_name, end) => {
        window.location.hash = '';
        await openChanged();
        window.location.hash = '#fix';
        const again = await open({ evening: SAVED }, DAY, FIX_READY);
        await settle(again);
        expect(valueOf(again, 'paid_out.0.amount')).toBe('1,400');
        await end(again);
        await settle(again);
        expect(has(again, 'paid_out.0.amount')).toBe(false);
        expect(again.text()).toContain('Undo');
    });

    it('which shows a person who may not close only the day', async () => {
        const mounted = await open({ canClose: false, evening: SAVED }, DAY);
        expect(mounted.text()).toContain('Saved at 8:41 pm.');
        expect(mounted.text()).not.toContain('Fix the day');
    });
});

it('the closing of this page is taken back after its fix, and its numbers are in the boxes again', async () => {
    const mounted = await open();
    mounted.change('drawer_now', '3,270');
    await look(READY);
    server.page = { ...PAGE, evening: SAVED };
    await save(mounted, { answer: 'done', receipt: RECEIPT }, DAY, LOOK_AT_UNDO);
    await tap(mounted, 'Fix the day');
    mounted.change('i_took', '200');
    await look(FIX_READY);
    server.page = { ...PAGE, evening: FIXED };
    await save(mounted, FIX_DONE, FIXED_DAY, LOOK_AT_UNDO);
    const undone = { answer: 'done', receipt: { ...RECEIPT, id: 'undo-1', action: 'undo' } };
    server.page = { ...PAGE, evening: SAVED };
    await tap(mounted, 'Undo', undone, DAY, LOOK_AT_UNDO);
    await settle(mounted);
    server.page = { ...PAGE, evening: OPEN };
    await tap(mounted, 'Undo', undone, { ...DAY, state: 'open', numbers: null, receipt_id: undefined });
    await settle(mounted);
    expect(mounted.text()).toContain('Taken back');
    await tap(mounted, 'Close the day', READY);
    await look();
    expect(valueOf(mounted, 'drawer_now')).toBe('3,270');
});
