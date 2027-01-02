import { readFileSync } from 'node:fs';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import {
    CARINDERIA,
    CARD_OF_WORDS,
    OPEN,
    DONE,
    look,
    open,
    openNumber,
    PAGE,
    READY,
    RECEIPT,
    save,
    say,
    SENTENCE,
    server,
    settle,
    SOFTWARE,
    startServer,
    stopServer,
    tap,
    tagsOf,
    type Mounted,
    type Reply,
} from './testEvening';
import type { Recognition } from '@/components/assistant/speech';
import TodayShow from '@/pages/Today/Show';
import { emptyEvening } from './Boxes';
import { usePlacesOfCost, usePlacesOfDay, type Offered } from './SaidWords';
import type { Blanks, Line, OpenNumber } from '@/types/act';

const page = vi.hoisted(() => ({ userId: '1', locale: 'en' }));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: { visit: () => {} },
    usePage: () => ({
        url: '/w/carinderia/today',
        props: {
            locale: page.locale,
            auth: { user: { id: page.userId } },
            workspace: { slug: 'carinderia', functional_currency: 'PHP', timezone: 'Asia/Manila' },
        },
    }),
}));
vi.mock('@/layouts/SimpleLayout', () => ({ SimpleLayout: ({ children }: { children: unknown }) => children }));

beforeEach(() => {
    Object.assign(page, { userId: '1', locale: 'en' });
    startServer();
});
afterEach(stopServer);

const openToSay = (props = {}) => open({ canSay: true, ...props });
const has = (mounted: Mounted, id: string) => tagsOf(mounted).some((props) => props.id === id);
const valueOf = (mounted: Mounted, id: string) => mounted.find((props) => props.id === id).value;
const saves = () => server.sent.filter(({ save: isSave }) => isSave);
const saveButton = (mounted: Mounted) => mounted.find(({ type }) => type === 'submit');
const OPEN_90 = {
    ...CARD_OF_WORDS,
    blanks: {
        drawer_now: '3,270',
        paid_out: CARD_OF_WORDS.blanks.paid_out.slice(0, 2),
        wallet_in: CARD_OF_WORDS.blanks.wallet_in,
    },
    open: [openNumber({ number: '90' })],
};
const COST = {
    ...CARD_OF_WORDS,
    action: 'cost.save',
    blanks: { what: 'Ice', amount: '90', paid_from: 'drawer', who_got_it: null },
};

it('the_sentence_waits_and_then_the_card_comes', async () => {
    const mounted = await openToSay();
    expect(has(mounted, 'drawer_now')).toBe(false);
    let come: (card: object) => void = () => {};
    await say(mounted, SENTENCE, new Promise<object>((resolve) => (come = resolve)));
    expect(mounted.text()).toContain('One moment…');
    expect(valueOf(mounted, 'say')).toBe(SENTENCE);

    come(CARD_OF_WORDS);
    await settle(mounted);
    expect(mounted.text()).toContain(SENTENCE);
    expect(valueOf(mounted, 'drawer_now')).toBe('3,270');
    expect(valueOf(mounted, 'paid_out.2.what')).toBe('ice');
    expect(valueOf(mounted, 'not_paid.0.person')).toBe('Dodong');
    expect(valueOf(mounted, 'wallet-gcash')).toBe('780');
    expect(server.said).toMatchObject([{ text: SENTENCE, day: '2027-01-18', shop: 'shop-1' }]);

    await look(READY);
    await settle(mounted);
    expect(mounted.text()).toContain('₱3,850');
    expect(saves()).toEqual([]);

    server.page = PAGE;
    await save(mounted, DONE);
    expect(saves()).toHaveLength(1);
    expect(saves()[0].blanks).toMatchObject({ shop: 'shop-1', day: '2027-01-18', i_took: '300' });
    expect(JSON.stringify(server.sent)).not.toContain('Closed. Drawer');
});

it('it_never_saves_by_itself', async () => {
    const mounted = await openToSay();
    await say(mounted, SENTENCE, CARD_OF_WORDS);
    await look(READY);
    server.page = PAGE;
    await vi.advanceTimersByTimeAsync(3_600_000);
    await settle(mounted);
    expect(saves()).toEqual([]);
    expect(server.said).toHaveLength(1);
});

it('an_open_number_closes_save', async () => {
    const mounted = await openToSay();
    await say(mounted, 'Drawer 3,270. Market 1,500, helper 500, 90. GCash 780.', OPEN_90);
    await look();
    expect(mounted.text()).toContain('I heard “90”. Where does it go?');
    expect(saveButton(mounted)['aria-disabled']).toBe(true);
    await save(mounted);
    // A number in a box does not open it, and a reload neither.
    mounted.change('i_took', '300');
    await look();
    const again = await openToSay();
    await look();
    await save(again);
    expect(server.sent).toEqual([]);

    await tap(again, 'Paid out');
    expect(again.text()).not.toContain('Where does it go?');
    again.change('paid_out.2.what', 'ice');
    await look({ ...READY, sold: '3440' });
    await settle(again);
    expect(again.text()).toContain('₱3,440');
    expect(valueOf(again, 'paid_out.2.amount')).toBe('90');
    expect(valueOf(again, 'i_took')).toBe('300');
    expect(saveButton(again)['aria-disabled']).toBe(false);
});

it.each<[string, Reply]>([
    ['nobody reads them', { is_read: false }],
    ['the person does not wait', new Promise<object>(() => {})],
])('words_off_or_ai_away_still_opens_the_card: %s', async (_name, card) => {
    const mounted = await openToSay();
    await say(mounted, SENTENCE, card);
    if (card instanceof Promise) await tap(mounted, 'Fill the boxes yourself.');
    expect(mounted.text()).toContain(SENTENCE);
    expect(valueOf(mounted, 'drawer_now')).toBe('');
    expect(mounted.text()).toContain('Fill the boxes yourself.');
    mounted.change('drawer_now', '3,270');
    await look(READY);
    await settle(mounted);
    expect(mounted.text()).toContain('₱3,850');
});

it('without a model that passed there are only the boxes', async () => {
    const mounted = await open();
    expect(has(mounted, 'say')).toBe(false);
    expect(valueOf(mounted, 'drawer_now')).toBe('');
    expect(mounted.text()).not.toContain('Say it');
});

it('the boxes and the box for the words take each other’s place with a press', async () => {
    const mounted = await openToSay();
    await tap(mounted, 'Fill the boxes yourself.');
    expect(has(mounted, 'say')).toBe(false);
    expect(mounted.text()).not.toContain('What you said');
    await tap(mounted, 'Say it');
    expect(has(mounted, 'drawer_now')).toBe(false);
    await tap(mounted, 'Fill the boxes yourself.');
    mounted.change('drawer_now', '3,270');
    // Nothing that fills the card is offered over a typed number.
    expect(mounted.text()).not.toContain('Say it');
    await look(READY);
});

it('after_midnight_it_is_still_monday', async () => {
    vi.setSystemTime('2027-01-18T12:30:00Z');
    const mounted = await openToSay();
    await say(mounted, SENTENCE, 'lost');
    for (const line of ['Not saved yet.', 'No answer yet. Press again.', 'Your words stay on this phone.'])
        expect(mounted.text()).toContain(line);

    // The app was closed, and it is January 19 at 00:20 in the shop.
    vi.setSystemTime('2027-01-18T16:20:00Z');
    server.tab.clear();
    const tuesday = { ...OPEN, day: '2027-01-19', shop_today: '2027-01-19' };
    server.page = { ...PAGE, canSay: true, today: '2027-01-19', evening: tuesday };
    const later = await openToSay({ today: '2027-01-19', evening: tuesday });
    expect(later.text()).toContain('Monday, January 18, 2027');
    expect(valueOf(later, 'say')).toBe(SENTENCE);
    expect(server.said).toHaveLength(1);

    server.cards.push(CARD_OF_WORDS);
    await save(later);
    expect(server.said[1]).toEqual(server.said[0]);
    expect(server.said[1].day).toBe('2027-01-18');
    expect(server.phone.size).toBe(0);
    await look(READY);
    await save(later, DONE);
    expect(saves()[0].blanks.day).toBe('2027-01-18');
    expect(server.tab.size).toBe(0);
});

it('another_person_on_the_same_phone', async () => {
    const mounted = await openToSay();
    mounted.change('say', SENTENCE);
    expect(server.phone.size).toBe(1);
    server.tab.clear();
    page.userId = '2';
    const other = await openToSay();
    expect(other.text()).not.toContain('Not saved yet.');
    expect(valueOf(other, 'say')).toBe('');
    // The first person comes back to their words.
    page.userId = '1';
    expect(valueOf(await openToSay(), 'say')).toBe(SENTENCE);
});

it('a tab with a card of its own keeps it, and the words of another tab wait', async () => {
    const words = await openToSay();
    words.change('say', SENTENCE);
    server.tab.clear();
    server.tab.set(
        'books.act.1:1:carinderia:day.close:shop-1',
        JSON.stringify({ key: 'card-1', blanks: { ...emptyEvening(OPEN, CARINDERIA).blanks, drawer_now: '1' } }),
    );
    server.replies.push(READY);
    const boxes = await openToSay();
    expect(valueOf(boxes, 'drawer_now')).toBe('1');
    expect(server.phone.size).toBe(1);
});

it('words that are deleted are not kept', async () => {
    const mounted = await openToSay();
    mounted.change('say', SENTENCE);
    mounted.change('say', '');
    expect([server.phone.size, server.tab.size]).toEqual([0, 0]);
    expect(mounted.text()).not.toContain('Not saved yet.');
});

it('the same words go with the same turn, and other words with another one', async () => {
    const mounted = await openToSay();
    await say(mounted, 'Drawer 3,270', 'lost');
    expect(mounted.text()).toContain('No answer yet.');
    server.cards.push('signed out');
    await save(mounted);
    expect(mounted.text()).toContain('You are signed out.');
    server.cards.push(Response.json({ message: 'Choose an open shop.' }, { status: 422 }));
    await save(mounted);
    expect(mounted.text()).toContain('Choose an open shop.');
    await say(mounted, 'Drawer 3,270 and GCash 780', { is_read: false });
    const turns = server.said.map(({ turn_id }) => turn_id);
    expect(new Set(turns.slice(0, 3)).size).toBe(1);
    expect(turns[3]).not.toBe(turns[0]);
    expect(turns[3]).toMatch(/^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/);
});

it('"Say it again" asks first when a number would go, and is a new turn', async () => {
    const mounted = await openToSay();
    await say(mounted, SENTENCE, CARD_OF_WORDS);
    await tap(mounted, 'Say it again');
    expect(mounted.text()).toContain('Your numbers for January 18, 2027 are not saved. Leave them?');
    await tap(mounted, 'Keep');
    expect(valueOf(mounted, 'drawer_now')).toBe('3,270');
    await tap(mounted, 'Say it again');
    await tap(mounted, 'Leave them');
    expect(valueOf(mounted, 'say')).toBe(SENTENCE);
    server.cards.push({ is_read: false });
    await save(mounted);
    expect(server.said[1].turn_id).not.toBe(server.said[0].turn_id);
    await tap(mounted, 'Say it again');
    expect(valueOf(mounted, 'say')).toBe(SENTENCE);
});

it('the card says what was left out, taken back, and who is new', async () => {
    const mounted = await openToSay();
    const card = {
        ...CARD_OF_WORDS,
        blanks: { drawer_now: '3,270', not_paid: [{ person: 'Baby', amount: '100' }] },
        new_people: ['Baby'],
        not_money: ['8'],
        weak: ['isa'],
        taken_back: ['90'],
    };
    await say(mounted, 'Words', card);
    for (const line of ['New person: Baby', 'Left out: 8, isa', 'You took back: 90'])
        expect(mounted.text()).toContain(line);
    mounted.change('not_paid.0.person', 'Dodong');
    expect(mounted.text()).not.toContain('New person');
    await look(READY);
});

/** Each row: the tap, the card before it, and what the blanks have after it. */
const MARKET: Line = { what: 'Market', amount: '1,500', person: '', from: '' };
const WHERE: Array<[string, object, object]> = [
    ['In the drawer now', {}, { drawer_now: '90' }],
    ['Box at Home', {}, { wallet_in: [{ place: 'box', amount: '90' }] }],
    ['GCash', {}, { wallet_in: [{ place: 'gcash', amount: '90' }] }],
    ['Paid out', {}, { paid_out: [{ what: '', amount: '90', person: '', from: '' }] }],
    ['Paid out', { paid_out: [MARKET] }, { paid_out: [MARKET, { what: '', amount: '90', person: '', from: '' }] }],
    ['Not paid yet', {}, { not_paid: [{ person: '', amount: '90' }] }],
    ['Old debt paid', {}, { old_debts_paid: [{ person: '', amount: '90', place: '' }] }],
    ['I took', {}, { i_took: '90' }],
    ['Stays for tomorrow', {}, { stays_for_tomorrow: '90' }],
    ['Money in, no sale', {}, { money_in_no_sale: [{ why: '', amount: '90', person: '', place: '' }] }],
    ['Total by the register', {}, { said_total: '90' }],
    ['It is no money', { i_took: '300' }, { i_took: '300', drawer_now: '' }],
];
it.each(WHERE)('where a number goes: %s', async (label, before, after) => {
    const mounted = await openToSay();
    await say(mounted, 'Words', { ...OPEN_90, blanks: before });
    await tap(mounted, label);
    const kept = [...server.tab.values()].map((card) => JSON.parse(card) as { blanks: object })[0];
    expect(kept.blanks).toMatchObject(after);
    await look(READY);
});

it('a box that holds a number, or that the shop does not have, takes no number of the words', async () => {
    const mounted = await openToSay();
    await say(mounted, 'Words', { ...OPEN_90, blanks: { ...CARD_OF_WORDS.blanks, stays_for_tomorrow: '1' } });
    const offers = (one: Mounted) =>
        tagsOf(one)
            .filter((props) => 'onClick' in props)
            .map(({ children }) => children);
    for (const taken of ['In the drawer now', 'GCash', 'I took', 'Stays for tomorrow'])
        expect(offers(mounted)).not.toContain(taken);
    expect(offers(mounted)).toContain('Box at Home');
    server.tab.clear();

    const software = await openToSay({ shops: [SOFTWARE] });
    await say(software, 'Words', { ...OPEN_90, blanks: {} });
    for (const missing of ['In the drawer now', 'Box at Home', 'I took', 'Stays for tomorrow'])
        expect(offers(software)).not.toContain(missing);
});

it('a number with two readings waits for the one that the person picks or types', async () => {
    const mounted = await openToSay();
    const open = [
        {
            ...openNumber({ number: '3 x 400', amounts: ['1,200', '400'] }),
            times: { count: 3, each: '400', total: '1,200' },
        },
        openNumber({ name: 'n4', number: '90', amounts: [] }),
    ];
    await say(mounted, 'Words', { ...CARD_OF_WORDS, blanks: {}, open });
    expect(mounted.text()).toContain('3 times 400 is 1,200?');
    await tap(mounted, 'Paid out');
    expect(mounted.text()).toContain('3 x 400');
    await tap(mounted, '1,200');
    await tap(mounted, 'Paid out');
    expect(valueOf(mounted, 'paid_out.0.amount')).toBe('1,200');
    expect(mounted.text()).toContain('Say first where “90” goes.');
    const field = tagsOf(mounted).find(({ id }) => String(id).endsWith('.n4'))!.id as string;
    mounted.change(field, '90');
    await tap(mounted, 'I took');
    expect(valueOf(mounted, 'i_took')).toBe('90');
    await look(READY);
});

it('words about one cost fill the card of a cost, and the evening stays open', async () => {
    const mounted = await openToSay();
    await say(mounted, 'Bought ice 90 from the drawer', COST);
    expect(valueOf(mounted, 'amount')).toBe('90');
    expect(valueOf(mounted, 'what')).toBe('Ice');
    expect(valueOf(mounted, 'day')).toBe('2027-01-18');
    expect(valueOf(mounted, 'say')).toBe('');
    expect(mounted.text()).toContain('Bought ice 90 from the drawer');
    await look(READY);
    expect(server.sent[0]).toMatchObject({ action: 'cost.save', save: false });
});

it('a cost that somebody types is not written over', async () => {
    const mounted = await openToSay();
    await tap(mounted, 'Add a cost');
    mounted.change('amount', '40');
    await look(READY);
    await say(mounted, 'Bought ice 90 from the drawer', COST);
    expect(valueOf(mounted, 'amount')).toBe('40');
    expect(valueOf(mounted, 'say')).toBe('Bought ice 90 from the drawer');
    expect(mounted.text()).toContain('Save the cost below first. Then press again.');
});

/** What the page shows and keeps. */
const everything = (mounted: Mounted) =>
    JSON.stringify([
        mounted.text(),
        tagsOf(mounted).map(({ id, value }) => [id, value]),
        [...server.tab],
        [...server.phone],
    ]);

it.each<[string, object]>([
    ['a day', CARD_OF_WORDS],
    ['a cost', COST],
])('an answer that the person gave up changes nothing: %s', async (_name, card) => {
    const mounted = await openToSay();
    let come: (card: object) => void = () => {};
    await say(mounted, 'Bought ice 90 from the drawer', new Promise<object>((resolve) => (come = resolve)));
    await tap(mounted, 'Fill the boxes yourself.');
    const before = everything(mounted);
    come(card);
    await settle(mounted);
    expect(everything(mounted)).toBe(before);
    expect(has(mounted, 'amount')).toBe(false);
});

it('a cost that comes after the person went to the other shop is not there, and comes once with the next press', async () => {
    const shops = [CARINDERIA, { ...CARINDERIA, id: 'shop-2', name: 'Carwash' }];
    const at = (shop: string) => <TodayShow key={shop} {...PAGE} canSay shops={shops} evening={{ ...OPEN, shop }} />;
    const mounted = await openToSay({ shops });
    let come: (card: object) => void = () => {};
    await say(mounted, 'Bought ice 90 from the drawer', new Promise<object>((resolve) => (come = resolve)));
    mounted.rerender(at('shop-2'));
    await settle(mounted);
    const before = everything(mounted);
    come(COST);
    await settle(mounted);
    expect(everything(mounted)).toBe(before);
    expect(has(mounted, 'amount')).toBe(false);

    mounted.rerender(at('shop-1'));
    await settle(mounted);
    expect(valueOf(mounted, 'say')).toBe('Bought ice 90 from the drawer');
    server.cards.push(COST);
    await save(mounted);
    expect(valueOf(mounted, 'amount')).toBe('90');
    expect(server.phone.size).toBe(0);
    await look(READY);
});

it('the same number twice: each keeps what was typed for it', async () => {
    const mounted = await openToSay();
    const twice = ['n1', 'n2'].map((name) => openNumber({ name, number: '3.270', amounts: [] }));
    await say(mounted, 'Words', { ...CARD_OF_WORDS, blanks: {}, open: twice });
    const fieldOf = (name: string) =>
        tagsOf(mounted).find(({ id, onChange }) => onChange && String(id).endsWith(`.${name}`))!;
    mounted.change(fieldOf('n1').id as string, '3,270');
    await tap(mounted, 'In the drawer now');
    expect(valueOf(mounted, 'drawer_now')).toBe('3,270');
    expect(fieldOf('n2').value).toBe('');
    mounted.change(fieldOf('n2').id as string, '3.27');
    await tap(mounted, 'I took');
    expect(valueOf(mounted, 'i_took')).toBe('3.27');
    await look(READY);
});

const buttons = (mounted: Mounted) =>
    tagsOf(mounted)
        .filter((props) => 'onClick' in props)
        .map(({ children }) => children)
        .filter((label) => typeof label === 'string');

/** Each row: what is known, the buttons that the person sees first, one of them, and the line that it makes. */
const NAMED: Array<[string, object, string[], string, object]> = [
    [
        'two places',
        { goes_to: 'paid_out', what: 'Ice', places: ['gcash', 'box'] },
        ['Paid out · Ice · GCash', 'Paid out · Ice · Box at Home'],
        'Paid out · Ice · GCash',
        { paid_out: [{ what: 'Ice', amount: '90', person: '', from: 'gcash' }] },
    ],
    [
        'one place that the answer left out, and a person',
        { goes_to: 'old_debts_paid', people: ['tess'], places: ['gcash'] },
        ['Old debt paid · Tess · GCash'],
        'Old debt paid · Tess · GCash',
        { old_debts_paid: [{ person: 'tess', amount: '90', place: 'gcash' }] },
    ],
    [
        'two people',
        { goes_to: 'not_paid', people: ['tess', 'dodong'] },
        ['Not paid yet · Tess', 'Not paid yet · Dodong'],
        'Not paid yet · Dodong',
        { not_paid: [{ person: 'dodong', amount: '90' }] },
    ],
    [
        'a wallet that a person is named with',
        { goes_to: 'wallet_in', people: ['tess'], places: ['gcash'] },
        ['GCash'],
        'GCash',
        { wallet_in: [{ place: 'gcash', amount: '90' }] },
    ],
];
it.each(NAMED)('the card offers first what the words name: %s', async (_name, known, labels, label, after) => {
    const mounted = await openToSay();
    await say(mounted, 'Words', { ...OPEN_90, blanks: {}, open: [openNumber({ number: '90', known })] });
    const all = buttons(mounted);
    expect(all.slice(0, all.indexOf('Something else'))).toEqual(labels);
    await tap(mounted, label);
    const kept = [...server.tab.values()].map((card) => JSON.parse(card) as { blanks: object })[0];
    expect(kept.blanks).toMatchObject(after);
    await look(READY);
});

it('a place that the words name is on every button that money can come from', async () => {
    const mounted = await openToSay();
    const known = { goes_to: 'i_took', places: ['gcash'] };
    await say(mounted, 'Words', { ...OPEN_90, blanks: {}, open: [openNumber({ number: '90', known })] });
    const drawer = CARINDERIA.places.find(({ id }) => id === 'drawer')!.name;
    const all = buttons(mounted);
    for (const label of [
        'Paid out · GCash',
        `Paid out · ${drawer}`,
        'Old debt paid · GCash',
        `Old debt paid · ${drawer}`,
        `I took · ${drawer}`,
        'Money in, no sale · GCash',
    ])
        expect(all).toContain(label);
    for (const silent of ['Paid out', 'Old debt paid', 'I took']) expect(all).not.toContain(silent);
});

const TWO_COSTS = {
    ...COST,
    blanks: {},
    open: [
        openNumber({ name: 'n1', number: '90', known: { what: 'ice' } }),
        openNumber({ name: 'n2', number: '250', known: { what: 'soap' } }),
    ],
};

it('two costs in one sentence are two cards, one after the other', async () => {
    const mounted = await openToSay();
    await say(mounted, 'Bought ice 90 and soap 250', TWO_COSTS);
    await tap(mounted, 'The cost · ice');
    expect(buttons(mounted)).toContain('The next cost · soap');
    await tap(mounted, 'The next cost · soap');
    expect(mounted.text()).toContain('The next cost: 250 · soap');
    expect(valueOf(mounted, 'amount')).toBe('90');
    await look(READY);
    server.page = PAGE;
    const cost = (amount: string) => ({
        answer: 'done',
        receipt: { id: `r-${amount}`, action: 'cost.save', blanks: { amount, day: '2027-01-18' }, records: [] },
    });
    const saveCost = async (one: Mounted, amount: string) => {
        server.replies.push(cost(amount) as never);
        const form = one.find((props) => 'onSubmit' in props && props['aria-label'] === 'Add a cost');
        (form.onSubmit as (event: object) => void)({ preventDefault: () => {} });
        await settle(one);
    };
    await saveCost(mounted, '90');
    expect(saves().map(({ blanks }) => blanks.amount)).toEqual(['90']);
    expect(buttons(mounted)).toContain('The next cost');

    // The page closes between the two.
    server.replies.push(READY);
    const again = await openToSay();
    expect(valueOf(again, 'amount')).toBe('250');
    expect(valueOf(again, 'what')).toBe('soap');
    expect(again.text()).toContain('Bought ice 90 and soap 250');
    await look();
    await saveCost(again, '250');
    expect(saves().map(({ blanks }) => blanks.amount)).toEqual(['90', '250']);
    expect(buttons(again)).toContain('Add a cost');
    expect(server.tab.size).toBe(0);
});

it('the next cost comes too when the person says that the first one is there already', async () => {
    const mounted = await openToSay();
    await say(mounted, 'Bought ice 90 and soap 250', TWO_COSTS);
    await tap(mounted, 'The cost · ice');
    await tap(mounted, 'The next cost · soap');
    await look(READY);
    const form = mounted.find((props) => 'onSubmit' in props && props['aria-label'] === 'Add a cost');
    server.replies.push({ answer: 'question', question: 'another_one', words: 'Another one?' } as never);
    (form.onSubmit as (event: object) => void)({ preventDefault: () => {} });
    await settle(mounted);
    await tap(mounted, 'No', READY);
    expect(valueOf(mounted, 'amount')).toBe('250');
});

/** A browser with speech. `hears` is what it understood so far, and `ends` a silence. */
function withSpeech() {
    const sessions: Recognition[] = [];
    class Speech {
        lang?: string;
        start = () => void sessions.push(this as unknown as Recognition);
        stop = () => (this as unknown as Recognition).onend();
        abort = () => (this as unknown as Recognition).onend();
    }
    vi.stubGlobal('window', {
        addEventListener: () => {},
        removeEventListener: () => {},
        location: { hash: '' },
        isSecureContext: true,
        webkitSpeechRecognition: Speech,
    });
    return {
        sessions,
        hears: (...words: string[]) =>
            sessions.at(-1)!.onresult({ results: words.map((transcript) => [{ transcript }]) }),
        ends: () => sessions.at(-1)!.onend(),
    };
}

it('spoken_text_is_never_sent_alone', async () => {
    const speech = withSpeech();
    const mounted = await openToSay();
    mounted.change('say', 'Closed.');
    await tap(mounted, 'Speak');
    expect(speech.sessions[0].lang).toBe('en-PH');
    speech.hears('Drawer 3,270', 'GCash 780');
    expect(valueOf(mounted, 'say')).toBe('Closed. Drawer 3,270 GCash 780');
    speech.ends();
    await vi.advanceTimersByTimeAsync(3_600_000);
    await settle(mounted);
    expect(server.said).toEqual([]);
    expect(speech.sessions).toHaveLength(1);
    expect(mounted.text()).toContain('Speak');

    // The press ends the microphone, and what it hears after that changes nothing.
    await tap(mounted, 'Speak');
    speech.hears('ice 90');
    server.cards.push({ is_read: false });
    await save(mounted);
    speech.hears('ice 90 and more');
    expect(server.said.map(({ text }) => text)).toEqual(['Closed. Drawer 3,270 GCash 780 ice 90']);
    expect(mounted.text()).not.toContain('and more');
});

it('what the person types ends the microphone, and stays', async () => {
    const speech = withSpeech();
    const mounted = await openToSay();
    await tap(mounted, 'Speak');
    speech.hears('Drawer 3,270');
    expect(mounted.text()).toContain('Listening…');
    mounted.change('say', 'Drawer 3,280');
    expect(mounted.text()).not.toContain('Listening…');
    speech.hears('Drawer 3,270 GCash 780');
    expect(valueOf(mounted, 'say')).toBe('Drawer 3,280');
});

it('the microphone listens in the language of the page, and says what is wrong', async () => {
    page.locale = 'fil';
    const speech = withSpeech();
    const mounted = await openToSay();
    await tap(mounted, 'Magsalita');
    expect(speech.sessions[0].lang).toBe('fil-PH');
    speech.sessions[0].onerror({ error: 'not-allowed' });
    expect(mounted.text()).toContain('Naka-block ang mikropono.');
    expect(mounted.text()).toContain('Magsalita');
});

it('home_screen_app_on_iphone_has_no_button', async () => {
    withSpeech();
    vi.stubGlobal('navigator', { standalone: true });
    const line = 'Tap the microphone on your keyboard, or type.';
    const mounted = await openToSay();
    expect(mounted.text()).toContain(line);
    expect(mounted.text()).not.toContain('Speak');
    vi.stubGlobal('navigator', { standalone: false });
    const inBrowser = await openToSay();
    expect(inBrowser.text()).not.toContain(line);
    expect(inBrowser.text()).toContain('Speak');
});

it('the words speak Tagalog too', async () => {
    page.locale = 'fil';
    const mounted = await openToSay();
    await say(mounted, 'Isara na. Kaha 3,270.', { ...OPEN_90, new_people: ['Baby'], not_money: ['8'] });
    for (const english of ['Where does it go', 'Say it again', 'Left out', 'It is no money', 'Say first'])
        expect(mounted.text()).not.toContain(english);
});

/** What a line of each kind can have, as tests/words_ask_ai.rs reads it from the door. */
type Takes = Record<string, { what: boolean; person: 'nobody' | 'known' | 'anybody'; place: boolean }>;
const TAKES = JSON.parse(readFileSync('tests/fixtures/lines_of_words.json', 'utf8')) as Takes;

/** The blanks of a line that the door would refuse. */
function refused(line: Partial<Blanks>, { what, person, place }: Takes[string]): string[] {
    const isKnown = (id: unknown) => PAGE.people!.some((one) => one.id === id);
    const fits: Record<string, (value: unknown) => boolean> = {
        amount: () => true,
        what: () => what,
        person: (value) => person === 'anybody' || (person === 'known' && isKnown(value)),
        place: (value) => place && ['visa', ...CARINDERIA.places.map(({ id }) => id)].includes(value as string),
    };
    const kindOf: Record<string, string> = { from: 'place', paid_from: 'place', who_got_it: 'person' };
    return Object.entries(line)
        .filter(([, value]) => value !== '')
        .filter(([name, value]) => !fits[kindOf[name] ?? name]?.(value))
        .map(([name, value]) => `${name} = ${value as string}`);
}

it('every button on a number that waits makes a line that the door takes', () => {
    const offers: { day?: (open: OpenNumber) => Offered; costs: Array<(open: OpenNumber) => Offered> } = { costs: [] };
    const people = PAGE.people!;
    const visa = { id: 'visa', name: 'Visa', takes_money: false, is_wallet: false };
    const shop = { ...CARINDERIA, places: [...CARINDERIA.places, visa] };
    const { shop: _shop, day: _day, ...boxes } = emptyEvening(OPEN, shop).blanks;
    const COST_BOXES = { what: '', amount: '', paid_from: 'drawer', who_got_it: '' };
    const Offers = () => {
        offers.day = usePlacesOfDay(boxes, shop, people);
        offers.costs = ['', '40'].map((amount) => usePlacesOfCost({ ...COST_BOXES, amount }, shop, people, COST_BOXES));
        return null;
    };
    mount(<Offers />).text();
    const kinds = Object.keys(TAKES).filter((kind) => kind !== 'cost_total');
    let count = 0;
    const wrong: string[] = [];
    const press = (ofCost: boolean, goes_to: string | null, offered: (open: OpenNumber) => Offered) => {
        // A number keeps somebody new only when a line of its card can have one.
        const canBeNew = (ofCost ? ['cost_total'] : kinds).some((kind) => TAKES[kind].person === 'anybody');
        for (const named of [[], ['tess'], ['tess', 'dodong'], ...(canBeNew ? [['Baby'], ['Baby', 'tess']] : [])])
            for (const places of [[], ['drawer'], ['gcash'], ['gcash', 'box'], ['visa'], ['visa', 'gcash']]) {
                const known = { goes_to, what: 'Ice', people: named, places };
                const { first, others } = offered(openNumber({ number: '90', known }) as OpenNumber);
                for (const { name, put, next } of [...first, ...others]) {
                    count++;
                    const lines = ofCost
                        ? [['cost_total', put('90')] as const, ['cost_total', next?.('90') ?? {}] as const]
                        : Object.entries(put('90')).flatMap(([kind, value]) =>
                              (Array.isArray(value) ? value : [{ amount: value as string }]).map(
                                  (line) => [kind, line] as const,
                              ),
                          );
                    for (const [kind, line] of lines) {
                        wrong.push(...refused(line, TAKES[kind]).map((why) => `${name}: ${why}`));
                        if (['old_debts_paid', 'money_in_no_sale'].includes(kind) && line.place === 'visa')
                            wrong.push(`${name}: money came in to a card`);
                        // A place was named, so the button does not take the drawer without its name.
                        const isSilent =
                            places.length > 0 && TAKES[kind].place && !(line.place || line.from || line.paid_from);
                        if (isSilent && line.amount) wrong.push(`${name}: no place`);
                    }
                }
            }
    };
    for (const kind of [null, ...kinds]) press(false, kind, offers.day!);
    for (const kind of [null, 'cost_total']) offers.costs.forEach((cost) => press(true, kind, cost));
    expect(wrong).toEqual([]);
    expect(count).toBeGreaterThan(1_000);
});

/** The person empties a box, letter by letter. */
function clear(mounted: Mounted, id: string) {
    mounted.enter(id);
    mounted.change(id, '');
    mounted.text();
}

it('the boxes stay until the person presses "Say it", also after a reload and when they are empty again', async () => {
    const first = await openToSay();
    await tap(first, 'Fill the boxes yourself.');
    first.change('drawer_now', '3');
    await look(READY);
    server.replies.push(READY);
    const again = await openToSay();
    clear(again, 'drawer_now');
    await settle(again);
    expect(has(again, 'say')).toBe(false);
    expect(again.hasFocus('drawer_now')).toBe(true);
    await look();
    // The empty boxes come back too, and the box for the words only with its press.
    const later = await openToSay();
    expect([has(later, 'drawer_now'), has(later, 'say')]).toEqual([true, false]);
    await tap(later, 'Say it');
    expect([has(later, 'drawer_now'), has(later, 'say')]).toEqual([false, true]);
    expect(has(await openToSay(), 'say')).toBe(true);
});

it('each shop keeps the boxes that the person took', async () => {
    const shops = [CARINDERIA, { ...CARINDERIA, id: 'shop-2', name: 'Carwash' }];
    const at = (shop: string) => <TodayShow key={shop} {...PAGE} canSay shops={shops} evening={{ ...OPEN, shop }} />;
    const mounted = await openToSay({ shops });
    await tap(mounted, 'Fill the boxes yourself.');
    mounted.rerender(at('shop-2'));
    await settle(mounted);
    expect(has(mounted, 'say')).toBe(true);
    mounted.rerender(at('shop-1'));
    await settle(mounted);
    expect([has(mounted, 'drawer_now'), has(mounted, 'say')]).toEqual([true, false]);
});

it('numbers from before the page had the box for the words stay in the boxes', async () => {
    const before = await open();
    before.change('drawer_now', '3');
    await look(READY);
    server.replies.push(READY);
    const mounted = await openToSay();
    clear(mounted, 'drawer_now');
    await settle(mounted);
    expect(mounted.hasFocus('drawer_now')).toBe(true);
    await look();
});

it.each([['saved'], ['rest']] as const)(
    'a box that is cleared stays under the finger on a day that is %s by now',
    async (state) => {
        const before = await openToSay();
        await tap(before, 'Fill the boxes yourself.');
        before.change('drawer_now', '3');
        await look(READY);
        const isSaved = { answer: 'refused', why: 'January 18 is saved already.', receipt: RECEIPT };
        server.replies.push(state === 'saved' ? (isSaved as Reply) : READY);
        const evening = { ...OPEN, state, receipt_id: state === 'saved' ? 'receipt-1' : null };
        const mounted = await openToSay({ evening });
        clear(mounted, 'drawer_now');
        await settle(mounted);
        expect(mounted.hasFocus('drawer_now')).toBe(true);
        // A saved day takes no boxes, and the way to it stays.
        if (state === 'saved') expect(buttons(mounted)).toContain('Load again');
    },
);

it('a cost with a number that was deleted again is free for the words', async () => {
    for (const isLater of [false, true]) {
        server.tab.clear();
        let mounted = await openToSay();
        await tap(mounted, 'Add a cost');
        mounted.change('amount', '5');
        mounted.change('amount', '');
        await look();
        if (isLater) mounted = await openToSay();
        await say(mounted, 'Bought ice 90 from the drawer', COST);
        expect(valueOf(mounted, 'amount')).toBe('90');
        expect(mounted.text()).not.toContain('Save the cost below first.');
        await look(READY);
    }
});

it('a cost with another place or only words on it is not free', async () => {
    for (const [id, value] of [
        ['what', 'Ice'],
        ['day', '2027-01-17'],
    ]) {
        server.tab.clear();
        const mounted = await openToSay();
        await tap(mounted, 'Add a cost');
        mounted.change(id, value);
        await look(READY);
        await say(mounted, 'Bought ice 90 from the drawer', COST);
        expect(valueOf(mounted, id)).toBe(value);
        expect(mounted.text()).toContain('Save the cost below first. Then press again.');
    }
});

it('words about a cost wait while the Undo of the cost before has no answer', async () => {
    const mounted = await openToSay();
    await say(mounted, 'Bought ice 90 from the drawer', COST);
    await look(READY);
    server.page = { ...PAGE, canSay: true };
    const blanks = { amount: '90', what: 'Ice', day: '2027-01-18' };
    const receipt = { ...RECEIPT, id: 'r-90', action: 'cost.save', blanks };
    const form = mounted.find((props) => 'onSubmit' in props && props['aria-label'] === 'Add a cost');
    server.replies.push({ answer: 'done', receipt } as Reply, READY);
    (form.onSubmit as (event: object) => void)({ preventDefault: () => {} });
    await settle(mounted);
    let undo: (answer: object) => void = () => {};
    await tap(mounted, 'Undo', new Promise<object>((resolve) => (undo = resolve)));
    await say(mounted, 'Bought soap 250 from the drawer', COST);
    expect(mounted.text()).toContain('Save the cost below first. Then press again.');
    const asked = server.asked.length;
    undo({ answer: 'done', receipt: { ...receipt, id: 'undo-90', action: 'undo' } });
    await settle(mounted);
    expect(mounted.text()).toContain('Taken back');
    expect(server.asked.length).toBeGreaterThan(asked);
});

it('another day begins with the box for the words, and the same day keeps the boxes', async () => {
    const TUESDAY = '2027-01-19';
    const tuesday = { ...PAGE, canSay: true, today: TUESDAY, evening: { ...OPEN, day: TUESDAY, shop_today: TUESDAY } };
    const openByHand = async () => {
        const mounted = await openToSay();
        await tap(mounted, 'Fill the boxes yourself.');
        expect(has(mounted, 'say')).toBe(false);
        return mounted;
    };
    // The boxes are empty, and the page follows the shop.
    const followed = await openByHand();
    server.page = tuesday;
    await vi.advanceTimersByTimeAsync(60_000);
    await settle(followed);
    expect(has(followed, 'say')).toBe(true);
    server.tab.clear();

    // The person goes on and leaves a number.
    server.page = null;
    const left = await openByHand();
    left.change('drawer_now', '3');
    await look(READY);
    await settle(left);
    server.page = tuesday;
    await vi.advanceTimersByTimeAsync(60_000);
    await settle(left);
    await tap(left, 'Go on to January 19, 2027');
    await tap(left, 'Leave them');
    await settle(left);
    expect(has(left, 'say')).toBe(true);
    server.tab.clear();

    // A page that opens on the next day.
    server.page = null;
    await openByHand();
    const opened = await open(tuesday);
    expect(has(opened, 'say')).toBe(true);
});
