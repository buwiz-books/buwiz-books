import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { emptyEvening, NEW_LINE, type OfferedShop } from '@/components/evening/Boxes';
import type { Line } from '@/types/act';
import {
    CARINDERIA,
    look,
    open,
    OPEN,
    PAGE,
    READY,
    save,
    server,
    settle,
    SOFTWARE,
    startServer,
    stopServer,
} from './testEvening';

const page = vi.hoisted(() => ({ url: '', locale: 'en' }));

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
            locale: page.locale,
            auth: { user: { id: '1' } },
            workspace: { slug: 'carinderia', functional_currency: 'PHP', timezone: 'Asia/Manila' },
        },
    }),
}));
vi.mock('@/layouts/SimpleLayout', () => ({ SimpleLayout: ({ children }: { children: unknown }) => children }));

beforeEach(() => {
    page.url = '/w/carinderia/today';
    page.locale = 'en';
    startServer();
});
afterEach(stopServer);

const ids = ['drawer_start', 'drawer_now', 'wallet-gcash', 'i_took', 'stays_for_tomorrow', 'said_total'];
type Mounted = Awaited<ReturnType<typeof open>>;

function has(mounted: Mounted, id: string): boolean {
    try {
        mounted.find((props) => props.id === id);
        return true;
    } catch {
        return false;
    }
}

it.each([
    [
        'a drawer and a box',
        CARINDERIA,
        ['drawer_now', 'wallet-gcash', 'i_took', 'stays_for_tomorrow', 'paid_out.0.what'],
    ],
    [
        'a drawer and no box',
        { ...CARINDERIA, has_box: false },
        ['drawer_now', 'wallet-gcash', 'i_took', 'paid_out.0.what'],
    ],
    ['no drawer', SOFTWARE, ['wallet-gcash']],
])('a shop with %s has only its own boxes', async (_name, shop, boxes) => {
    const mounted = await open({ shops: [shop] });
    expect([...ids, 'paid_out.0.what'].filter((id) => has(mounted, id))).toEqual(boxes);
    const ofMoney = boxes.filter((id) => id !== 'paid_out.0.what');
    for (const id of ofMoney) expect(mounted.find((props) => props.id === id).inputMode).toBe('decimal');
    expect(server.sent).toEqual([]);
});

it('the evening of Jen goes to the door as it was typed', async () => {
    const mounted = await open();
    for (const [id, value] of [
        ['drawer_now', '3,270'],
        ['wallet-gcash', '780'],
        ['i_took', '300'],
        ['paid_out.0.what', 'Market'],
        ['paid_out.0.amount', '1,500'],
    ])
        mounted.change(id, value);
    const add = mounted.find((props) => props['aria-label'] === 'Add: Paid out').onClick as () => void;
    add();
    mounted.change('paid_out.1.what', 'Helper');
    mounted.change('paid_out.1.amount', '500');
    mounted.click('Not paid yet');
    mounted.change('not_paid.0.person', 'Dodong');
    mounted.change('not_paid.0.amount', '260');
    mounted.click('Old debt paid');
    mounted.change('old_debts_paid.0.person', 'Tess');
    mounted.change('old_debts_paid.0.amount', '150');
    mounted.change('stays_for_tomorrow', '2,700');
    await look(READY);
    expect(server.sent).toHaveLength(1);
    expect(server.sent[0]).toMatchObject({ action: 'day.close', save: false });
    expect(server.sent[0].blanks).toEqual({
        shop: 'shop-1',
        day: '2027-01-18',
        drawer_start: '',
        drawer_now: '3,270',
        paid_out: [
            { what: 'Market', amount: '1,500', person: '', from: '' },
            { what: 'Helper', amount: '500', person: '', from: '' },
        ],
        wallet_in: [{ place: 'gcash', amount: '780' }],
        not_paid: [{ person: 'Dodong', amount: '260' }],
        old_debts_paid: [{ person: 'Tess', amount: '150', place: '' }],
        i_took: '300',
        money_in_no_sale: [],
        said_total: '',
        stays_for_tomorrow: '2,700',
    });
});

it('a wallet is a line only while its box holds something', async () => {
    const mounted = await open();
    mounted.change('wallet-gcash', '7');
    mounted.change('wallet-gcash', '78');
    await look(READY);
    mounted.change('wallet-gcash', '');
    await look(READY);
    expect(server.sent.map(({ blanks }) => blanks.wallet_in)).toEqual([[{ place: 'gcash', amount: '78' }], []]);
});

it('the morning is asked only when the door does not know it', async () => {
    const mounted = await open();
    mounted.change('drawer_now', '3,270');
    expect(has(mounted, 'drawer_start')).toBe(false);
    const why = 'Write what was in the drawer in the morning.';
    await look({ answer: 'needs_blank', blanks: [{ name: 'drawer_start', why }] });
    expect(has(mounted, 'drawer_start')).toBe(false);
    await save(mounted, { answer: 'needs_blank', blanks: [{ name: 'drawer_start', why }] });
    expect(mounted.text()).toContain(why);
    mounted.change('drawer_start', '2,700');
    expect(has(mounted, 'drawer_start')).toBe(true);
    await look(READY);
});

it('without a drawer each line names its place', async () => {
    const mounted = await open({ shops: [SOFTWARE] });
    mounted.click('Paid out');
    expect(has(mounted, 'paid_out.0.from')).toBe(true);
    expect(has(mounted, 'paid_out.0.person')).toBe(false);
    mounted.click('Something else');
    expect(mounted.text()).not.toContain('Paid into another place');
    await look(READY);
});

const KEPT_AS = 'books.act.1:1:carinderia:day.close:shop-1';

it.each<[string, Line, string]>([
    ['paid_out', { what: 'Ice', amount: '90', person: '', from: 'box' }, 'from'],
    ['wallet_in', { place: 'box', amount: '90' }, 'place'],
    ['not_paid', { person: 'Dodong', amount: '90' }, 'person'],
    ['old_debts_paid', { person: 'Tess', amount: '90', place: 'box' }, 'place'],
    ['money_in_no_sale', { why: 'deposit', amount: '90', person: 'Tess', place: 'box' }, 'place'],
    ['money_in_no_sale', { why: 'deposit', amount: '90', person: 'Tess', place: 'box' }, 'person'],
])('a line keeps what is not offered any more, and its field: %s', async (list, line, blank) => {
    const { blanks } = emptyEvening(OPEN, CARINDERIA);
    server.tab.set(
        KEPT_AS,
        JSON.stringify({
            key: 'card-1',
            blanks: { ...blanks, [list]: [line] },
            answers: {},
            filledFrom: '',
            isLocked: false,
            shown: null,
            at: 1,
        }),
    );
    const mounted = await open({}, READY);
    const places = CARINDERIA.places.filter(({ id }) => id !== 'box');
    server.page = { ...PAGE, people: [], shops: [{ ...CARINDERIA, places }] };
    await vi.advanceTimersByTimeAsync(60_000);
    mounted.change('drawer_now', '3,270');
    await look(READY);
    expect(server.sent.at(-1)?.blanks[list]).toEqual([line]);
    expect(mounted.find((props) => props.id === `${list}.0.${blank}`).value).toBe(line[blank]);
    expect(mounted.text().includes('—')).toBe(line[blank] === 'box' || list === 'money_in_no_sale');
});

describe('the mark of a person who is not offered any more', () => {
    const GONE = '0195f0aa-0000-7000-8000-000000000001';
    const PERSON = 'not_paid.0.person';
    const openGone = async () => {
        const { blanks } = emptyEvening(OPEN, CARINDERIA);
        const kept = { key: 'card-1', answers: {}, filledFrom: '', isLocked: false, shown: null, at: 1 };
        const not_paid = [{ person: GONE, amount: '90' }];
        server.tab.set(KEPT_AS, JSON.stringify({ ...kept, blanks: { ...blanks, not_paid } }));
        return open({}, READY);
    };
    const sent = () => (server.sent.at(-1)!.blanks.not_paid as Line[])[0].person;

    it('stands over an empty field, and the line keeps the choice', async () => {
        const mounted = await openGone();
        const field = mounted.find((props) => props.id === PERSON);
        expect(field.value).toBe('');
        const mark = mounted.find((props) => props.id === field['aria-describedby']);
        expect(mark).toMatchObject({ children: '—', 'aria-label': 'Not offered any more' });
        expect(sent()).toBe(GONE);
    });

    it('goes when a name is typed, and the line sends only what was typed', async () => {
        const mounted = await openGone();
        const field = mounted.find((props) => props.id === PERSON);
        mounted.change(PERSON, `${field.value as string}Ana`);
        expect(mounted.text()).not.toContain('—');
        expect(mounted.find((props) => props.id === PERSON).value).toBe('Ana');
        await look(READY);
        expect(sent()).toBe('Ana');
    });

    it('goes when the person empties the field', async () => {
        const mounted = await openGone();
        const press = mounted.find((props) => props.id === PERSON).onKeyDown as (event: object) => void;
        press({ key: 'Tab' });
        expect(mounted.text()).toContain('—');
        press({ key: 'Backspace' });
        expect(mounted.text()).not.toContain('—');
        await look(READY);
        expect(sent()).toBe('');
    });
});

it('a box that the door asked for, or that held something, stays on the card', async () => {
    const mounted = await open();
    const why = 'Write what was in the drawer in the morning.';
    await save(mounted, { answer: 'needs_blank', blanks: [{ name: 'drawer_start', why }] });
    // The answer came after the press, and a reload still knows it.
    expect(has(await open({}, READY), 'drawer_start')).toBe(true);
    for (const value of ['2', '']) {
        mounted.change('drawer_start', value);
        expect(mounted.find((props) => props.id === 'drawer_start').value).toBe(value);
    }

    mounted.click('Something else');
    mounted.click('Total by the register');
    (mounted.find((props) => props['aria-label'] === 'More: Paid out').onClick as () => void)();
    mounted.change('said_total', '4');
    mounted.change('paid_out.0.person', 'Dodong');
    await look(READY);
    const again = await open({}, READY);
    for (const id of ['said_total', 'paid_out.0.person']) {
        again.change(id, '');
        expect(has(again, id)).toBe(true);
    }
    expect(has(again, 'paid_out.0.from')).toBe(false);
    await look(READY);
    const third = await open({}, READY);
    for (const id of ['drawer_start', 'said_total', 'paid_out.0.person']) expect(has(third, id)).toBe(true);
});

it('another card does not keep the boxes of the one before', async () => {
    const mounted = await open();
    await save(mounted, { answer: 'needs_blank', blanks: [{ name: 'drawer_start', why: 'Fill this in.' }] });
    server.page = { ...PAGE, evening: { ...OPEN, day: '2027-01-19', shop_today: '2027-01-19' } };
    await vi.advanceTimersByTimeAsync(60_000);
    await settle(mounted);
    expect(mounted.text()).toContain('January 19, 2027');
    expect(has(mounted, 'drawer_start')).toBe(false);
    await look(READY);
});

const NO_DRAWER = { ...CARINDERIA, has_drawer: false, drawer_id: null };
const BOTH = [CARINDERIA, NO_DRAWER];

/** The table "What a line needs": the list, the field, the shops and the other values of the line. */
it.each<[string, string, OfferedShop[], Line]>([
    ['paid_out', 'what', BOTH, {}],
    ['paid_out', 'from', [NO_DRAWER], {}],
    ['wallet_in', 'place', BOTH, {}],
    ['not_paid', 'person', BOTH, {}],
    ['old_debts_paid', 'person', BOTH, {}],
    ['old_debts_paid', 'place', [NO_DRAWER], {}],
    ['money_in_no_sale', 'why', BOTH, {}],
    ['money_in_no_sale', 'person', BOTH, { why: 'deposit' }],
    ['money_in_no_sale', 'person', BOTH, { why: 'borrowed' }],
    ['money_in_no_sale', 'place', [NO_DRAWER], { why: 'owner_put' }],
])('a field that the door asks for is on the card without "More": %s.%s', async (list, blank, shops, values) => {
    for (const shop of BOTH) {
        server.tab.clear();
        const { blanks } = emptyEvening(OPEN, shop);
        const line = { ...NEW_LINE[list as keyof typeof NEW_LINE], amount: '90', ...values };
        const kept = { key: 'card-1', blanks: { ...blanks, [list]: [line] }, answers: {}, filledFrom: '', at: 1 };
        server.tab.set(KEPT_AS, JSON.stringify({ ...kept, isLocked: false, shown: null }));
        const mounted = await open({ shops: [shop] }, READY);
        expect(has(mounted, `${list}.0.amount`)).toBe(true);
        expect(has(mounted, `${list}.0.${blank}`)).toBe(shops.includes(shop));
    }
});

it('"Who?" comes when the person says that it is a deposit', async () => {
    const mounted = await open();
    mounted.click('Something else');
    mounted.click('Money in, no sale');
    expect(has(mounted, 'money_in_no_sale.0.person')).toBe(false);
    mounted.change('money_in_no_sale.0.why', 'deposit');
    expect(has(mounted, 'money_in_no_sale.0.person')).toBe(true);
    mounted.change('money_in_no_sale.0.why', 'owner_put');
    expect(has(mounted, 'money_in_no_sale.0.person')).toBe(false);
    await look(READY);
});

describe('two people with one name', () => {
    const tess = (id: string, contact: string | null) => ({
        id,
        name: 'Tess',
        namesake: { kind: 'customer' as const, contact, added_on: '2027-01-02' },
    });
    const people = [{ id: 'dodong', name: 'Dodong' }, tess('tess-1', '0917 555 0101'), tess('tess-2', null)];

    it.each(['paid_out', 'not_paid', 'old_debts_paid', 'money_in_no_sale'])(
        'the line offers them with what tells them apart: %s',
        async (list) => {
            const { blanks } = emptyEvening(OPEN, CARINDERIA);
            const line = { ...NEW_LINE[list as keyof typeof NEW_LINE], amount: '90', person: 'Dodong' };
            const kept = { key: 'card-1', blanks: { ...blanks, [list]: [line] }, answers: {}, filledFrom: '', at: 1 };
            server.tab.set(KEPT_AS, JSON.stringify({ ...kept, isLocked: false, shown: null }));
            const mounted = await open({ people }, READY);
            const person = `${list}.0.person`;
            expect(has(mounted, `${person}.which`)).toBe(false);
            mounted.change(person, ' TESS');
            expect(mounted.text()).toContain('Tess · Customer · 0917 555 0101');
            expect(mounted.text()).toContain('Tess · Customer · added January 2, 2027');

            mounted.change(`${person}.which`, 'tess-2');
            await look(READY);
            expect(server.sent.at(-1)?.blanks[list]).toMatchObject([{ person: 'tess-2' }]);
            expect(mounted.find((props) => props.id === person).value).toBe('Tess');
            expect(mounted.find((props) => props.id === `${person}.which`).value).toBe('tess-2');

            mounted.change(person, 'Tessie');
            expect(has(mounted, `${person}.which`)).toBe(false);
            await look(READY);
        },
    );

    it('a cost offers them in the same words', async () => {
        const mounted = await open({ people });
        mounted.click('Add a cost');
        expect(mounted.text()).toContain('Tess · Customer · 0917 555 0101');
    });
});
