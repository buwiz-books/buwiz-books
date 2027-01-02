import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import { UndoButton } from '@/components/act/SavedCard';
import { LOOK_AFTER_MS } from '@/lib/act';
import { DAY_AGAIN_MS, PAGE_WAIT_MS, WAIT_MS } from '@/lib/askPage';
import { watchWhoIsShown } from '@/lib/mayKeep';
import { signOut } from '@/lib/signOut';
import { storageOf } from '@/lib/testStorage';
import type { Blanks } from '@/types/act';
import TodayShop, { type LoadedShop } from './Shop';
import TodayShow, { type TodayShowProps } from './Show';

const page = vi.hoisted(() => ({
    userId: '1',
    reload: vi.fn<() => void>(),
    post: vi.fn<(url: string, data: undefined, options: { onFinish: () => void }) => void>(),
    listeners: new Map<string, (event: { detail: object }) => void>(),
}));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: {
        reload: page.reload,
        post: page.post,
        on: (name: string, listener: (event: { detail: object }) => void) => {
            page.listeners.set(name, listener);
            return () => page.listeners.delete(name);
        },
    },
    usePage: () => ({
        url: '/w/carinderia/today',
        props: { auth: { user: { id: page.userId } }, workspace: { slug: 'carinderia', functional_currency: 'PHP' } },
    }),
}));
vi.mock('@/layouts/SimpleLayout', () => ({ SimpleLayout: ({ children }: { children: unknown }) => children }));

interface Sent {
    repeat_key: string;
    save: boolean;
    blanks: Blanks;
}

const DAY = 86_400;
const SAVED_AT = '2027-01-18T12:00:00Z';
const READY = { answer: 'ready', lines: [], seen_hash: 'hash-1' };
const RECEIPT = { id: 'receipt-1', records: [{ type: 'shop', id: 'shop-1' }], created_at: SAVED_AT };

let sent: Sent[];
/** The person of each request, to the door and to the address of the page. */
let sentFor: Array<[url: string, person: string | null]>;
let replies: Array<object | 'lost' | 'signed out' | Promise<object>>;
let becomesVisible: () => void;
let getsFocus: () => void;
let phone: Map<string, string>;
let tab: Map<string, string>;
let dayOfTheBusiness: () => Response | Promise<Response>;
let shopsOfTheBusiness: () => Response | Promise<Response>;

beforeEach(() => {
    vi.useFakeTimers();
    sent = [];
    sentFor = [];
    page.userId = '1';
    replies = [];
    phone = new Map();
    tab = new Map();
    dayOfTheBusiness = () => {
        throw new TypeError('Failed to fetch');
    };
    shopsOfTheBusiness = dayOfTheBusiness;
    page.reload.mockReset();
    vi.stubGlobal(
        'localStorage',
        storageOf(() => phone),
    );
    vi.stubGlobal(
        'sessionStorage',
        storageOf(() => tab),
    );
    vi.stubGlobal('document', {
        querySelector: () => null,
        cookie: '',
        visibilityState: 'visible',
        addEventListener: (_name: string, listener: () => void) => (becomesVisible = listener),
        removeEventListener: () => {},
    });
    vi.stubGlobal('window', {
        location: { hash: '' },
        addEventListener: (_name: string, listener: () => void) => (getsFocus = listener),
        removeEventListener: () => {},
    });
    vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
        sentFor.push([url, new Headers(init.headers).get('X-Books-Person')]);
        if (url !== '/w/carinderia/act') {
            expect(init).toMatchObject({ headers: { Accept: 'application/json' }, redirect: 'error' });
            return url === '/w/carinderia/today' ? dayOfTheBusiness() : shopsOfTheBusiness();
        }
        sent.push(JSON.parse(init.body as string) as Sent);
        const reply = await replies.shift();
        if (!reply) throw new Error('One request too many');
        if (reply === 'lost') throw new TypeError('Failed to fetch');
        if (reply === 'signed out') return new Response('{}', { status: 401 });
        return reply instanceof Response ? reply : new Response(JSON.stringify(reply));
    });
});

afterEach(() => {
    expect(page.reload).not.toHaveBeenCalled();
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

type Mounted = ReturnType<typeof mount>;

/** The shops as the server has them, when the page asks again. */
function loadsNext(...shops: LoadedShop[]) {
    shopsOfTheBusiness = () =>
        new Response(JSON.stringify({ day_ends_in: DAY, shops, people: PEOPLE, first: NO_START.first }));
}

async function load(mounted: Mounted, label: string) {
    mounted.click(label);
    await vi.advanceTimersByTimeAsync(0);
}

async function look(...next: Array<object | 'lost'>) {
    replies.push(...next);
    await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
}

async function save(mounted: Mounted, ...next: typeof replies) {
    replies.push(...next);
    const submit = mounted.find((props) => 'onSubmit' in props).onSubmit as (event: object) => void;
    submit({ preventDefault: () => {} });
    await vi.advanceTimersByTimeAsync(0);
}

const TODAY: TodayShowProps = {
    canSave: true,
    canClose: true,
    canSetUpShops: true,
    canSay: false,
    evening: null,
    today: '2027-01-18',
    shops: [
        {
            id: 'shop-1',
            name: 'The Carinderia',
            drawer_id: 'drawer',
            has_drawer: true,
            has_box: false,
            places: [{ id: 'drawer', name: 'Cash on Hand', takes_money: false, is_wallet: false }],
        },
    ],
    people: [
        { id: 'dodong', name: 'Dodong' },
        { id: 'nena', name: 'Aling Nena' },
    ],
};

const CARWASH: LoadedShop = {
    updated_at: SAVED_AT,
    shop: 'shop-1',
    name: 'Carwsh',
    colour: 'teal',
    closes_at: '20:30',
    open_days: '123456',
    drawer: false,
    box_at_home: false,
    gcash: false,
    stays_in_drawer: '',
    who_closes: '',
};
const PEOPLE = [{ id: '1', name: 'Jen' }];
const NO_START = { canStart: false, first: { starts: [], shops: [], people: [] } };
const shopPage = (...shops: LoadedShop[]) => <TodayShop canSave {...NO_START} shops={shops} people={PEOPLE} />;

const valueOf = (mounted: Mounted, id: string) => mounted.find((props) => props.id === id).value;
const isReadOnly = (mounted: Mounted) => mounted.find((props) => 'disabled' in props).disabled;
/** What the address of Today answers on another day, or with other shops. */
const dayIs =
    (today: string, shops = TODAY.shops, day_ends_in = DAY) =>
    () =>
        new Response(JSON.stringify({ today, day_ends_in, shops, people: TODAY.people, evening: null }));

it('the day is the one of the business when the page is seen again, and on the next card', async () => {
    const mounted = mount(<TodayShow {...TODAY} />);
    await vi.advanceTimersByTimeAsync(0);
    dayOfTheBusiness = dayIs('2027-01-19');
    becomesVisible();
    await vi.advanceTimersByTimeAsync(0);
    expect(valueOf(mounted, 'day')).toBe('2027-01-19');

    mounted.change('amount', '90');
    await look(READY);
    expect(sent.at(-1)?.blanks.day).toBe('2027-01-19');
    await save(mounted, { answer: 'done', receipt: { ...RECEIPT, blanks: { amount: '90', day: '2027-01-19' } } });
    expect(mounted.text()).toContain('₱90.00');

    dayOfTheBusiness = dayIs('2027-01-20');
    mounted.click('Add a cost');
    await vi.advanceTimersByTimeAsync(0);
    expect(valueOf(mounted, 'day')).toBe('2027-01-20');
    expect(valueOf(mounted, 'amount')).toBe('');
    expect(page.reload).not.toHaveBeenCalled();
});

it('a page that stays open asks again when the day of the business ends, and a touched card stays', async () => {
    dayOfTheBusiness = dayIs('2027-01-18', TODAY.shops, 4 * 3600);
    const untouched = mount(<TodayShow {...TODAY} />);
    const touched = mount(<TodayShow {...TODAY} />);
    touched.change('what', 'Ice');
    await look({ answer: 'needs_blank', blanks: [] });

    const ask = vi.fn(dayIs('2027-01-19'));
    dayOfTheBusiness = ask;
    await vi.advanceTimersByTimeAsync(4 * 3600 * 1000 - LOOK_AFTER_MS);
    expect(ask).not.toHaveBeenCalled();
    // At 08:00 each page has asked once.
    await vi.advanceTimersByTimeAsync(8 * 3600 * 1000);
    expect(ask).toHaveBeenCalledTimes(2);
    expect(valueOf(untouched, 'day')).toBe('2027-01-19');
    expect(valueOf(touched, 'day')).toBe('2027-01-18');
    expect(valueOf(touched, 'what')).toBe('Ice');
});

it.each(['This day is after today.', 'This is before the first day of Cash on Hand, 2027-01-18.'])(
    'a cost that is refused says why and stays open for a change: %s',
    async (why) => {
        const mounted = mount(<TodayShow {...TODAY} />);
        mounted.change('amount', '90');
        await look(READY);
        await save(mounted, { answer: 'refused', why });
        expect(mounted.text()).toContain(why);
        expect(isReadOnly(mounted)).toBe(false);
        expect(phone.size).toBe(0);

        mounted.change('day', '2027-01-19');
        expect(mounted.text()).not.toContain(why);
        await look({ ...READY, seen_hash: 'hash-2' });
        await save(mounted, ICE);
        expect(sent.at(-1)).toMatchObject({
            save: true,
            seen_hash: 'hash-2',
            blanks: { amount: '90', day: '2027-01-19' },
        });
        expect(mounted.text()).toContain('₱90.00');
    },
);

const FIX_DAY = { shop: 'shop-1', day: '2027-01-18' };
const fixLink = (mounted: Mounted) => mounted.find((props) => String(props.href).endsWith('#fix')).href;

it('a cost from the drawer of a saved day leads to the fix of that day', async () => {
    const mounted = mount(<TodayShow {...TODAY} />);
    mounted.change('amount', '90');
    await look(READY);
    const why = 'This day is saved. Fix the day to add this cost.';
    await save(mounted, { answer: 'refused', why, fix_day: FIX_DAY });
    expect(mounted.text()).toContain(`${why}Fix the day`);
    expect(fixLink(mounted)).toBe('/w/carinderia/today?shop=shop-1&day=2027-01-18#fix');
    expect(valueOf(mounted, 'amount')).toBe('90');

    // Another day is another question.
    mounted.change('day', '2027-01-19');
    expect(() => fixLink(mounted)).toThrow();
});

it('the Undo of a cost of a saved day leads to the fix of that day', async () => {
    replies.push(READY);
    const mounted = mount(<UndoButton receiptId="receipt-1" onUndone={() => {}} />);
    await vi.advanceTimersByTimeAsync(0);
    const why = 'This cost is counted in a saved day. Fix the day to change it.';
    replies.push({ answer: 'refused', why, fix_day: FIX_DAY });
    await load(mounted, 'Undo');
    expect(mounted.text()).toContain(`${why}Fix the day`);
    expect(fixLink(mounted)).toBe('/w/carinderia/today?shop=shop-1&day=2027-01-18#fix');
});

it('a page that gets no new day when the day ends asks again each minute until it has it', async () => {
    dayOfTheBusiness = dayIs('2027-01-18', TODAY.shops, 60);
    const mounted = mount(<TodayShow {...TODAY} />);
    await vi.advanceTimersByTimeAsync(0);
    const ask = vi
        .fn(dayIs('2027-01-19'))
        .mockImplementationOnce(() => {
            throw new TypeError('Failed to fetch');
        })
        .mockImplementationOnce(() => new Response('{}'));
    dayOfTheBusiness = ask;
    await vi.advanceTimersByTimeAsync(61_000);
    expect(ask).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(DAY_AGAIN_MS);
    expect(ask).toHaveBeenCalledTimes(2);
    expect(valueOf(mounted, 'day')).toBe('2027-01-18');
    await vi.advanceTimersByTimeAsync(DAY_AGAIN_MS);
    expect(valueOf(mounted, 'day')).toBe('2027-01-19');
    await vi.advanceTimersByTimeAsync(10 * DAY_AGAIN_MS);
    expect(ask).toHaveBeenCalledTimes(3);
});

it('a page whose first request fails asks again after a minute, and has the new day when it comes', async () => {
    const mounted = mount(<TodayShow {...TODAY} />);
    await vi.advanceTimersByTimeAsync(0);
    const ask = vi.fn(dayIs('2027-01-18', TODAY.shops, 600));
    dayOfTheBusiness = ask;
    await vi.advanceTimersByTimeAsync(DAY_AGAIN_MS - 1);
    expect(ask).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(ask).toHaveBeenCalledTimes(1);
    dayOfTheBusiness = dayIs('2027-01-19');
    await vi.advanceTimersByTimeAsync(601_000);
    expect(valueOf(mounted, 'day')).toBe('2027-01-19');
});

it('only the newest answer sets the timer', async () => {
    dayOfTheBusiness = dayIs('2027-01-18', TODAY.shops, 60);
    mount(<TodayShow {...TODAY} />);
    await vi.advanceTimersByTimeAsync(0);
    const ask = vi.fn(dayIs('2027-01-18', TODAY.shops, 600));
    dayOfTheBusiness = ask;
    getsFocus();
    await vi.advanceTimersByTimeAsync(599_000);
    expect(ask).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(2_000);
    expect(ask).toHaveBeenCalledTimes(2);
});

it('the page asks when its window gets the focus', async () => {
    const mounted = mount(<TodayShow {...TODAY} />);
    await vi.advanceTimersByTimeAsync(0);
    dayOfTheBusiness = dayIs('2027-01-19');
    getsFocus();
    await vi.advanceTimersByTimeAsync(0);
    expect(valueOf(mounted, 'day')).toBe('2027-01-19');
});

it('a page that becomes visible and gets the focus asks once, and again after the answer', async () => {
    mount(<TodayShow {...TODAY} />);
    await vi.advanceTimersByTimeAsync(0);
    const first = onItsWay<Response>();
    const ask = vi.fn(() => first.request);
    dayOfTheBusiness = ask;
    becomesVisible();
    getsFocus();
    await vi.advanceTimersByTimeAsync(0);
    expect(ask).toHaveBeenCalledTimes(1);
    await first.answer(dayIs('2027-01-18')());
    getsFocus();
    expect(ask).toHaveBeenCalledTimes(2);
});

it('every request names the person that the page was made for, also when somebody else is signed in by now', async () => {
    const cost = mount(<TodayShow {...TODAY} />);
    const shops = mount(shopPage());
    replies.push(READY);
    const undo = mount(<UndoButton receiptId="receipt-1" onUndone={() => {}} />);
    await vi.advanceTimersByTimeAsync(0);
    page.userId = '2';
    cost.rerender(<TodayShow {...TODAY} />);
    shops.rerender(shopPage());
    undo.rerender(<UndoButton receiptId="receipt-1" onUndone={() => {}} />);

    getsFocus();
    cost.change('amount', '90');
    await look(READY);
    await save(cost, 'signed out');
    expect(cost.text()).toContain(SIGNED_OUT);
    replies.push('signed out');
    await load(undo, 'Undo');
    expect(undo.text()).toContain(SIGNED_OUT);
    await vi.advanceTimersByTimeAsync(DAY_AGAIN_MS);

    const asks = (url: string) => sentFor.filter(([to]) => to === url).length;
    expect(asks('/w/carinderia/act')).toBe(4);
    expect(asks('/w/carinderia/today')).toBeGreaterThan(1);
    expect(asks('/w/carinderia/shop')).toBeGreaterThan(1);
    expect(new Set(sentFor.map(([, person]) => person))).toEqual(new Set(['1']));
});

it('a page from the history of the browser asks for the day before the first press', async () => {
    dayOfTheBusiness = dayIs('2027-01-19');
    const mounted = mount(<TodayShow {...TODAY} />);
    await vi.advanceTimersByTimeAsync(0);
    expect(valueOf(mounted, 'day')).toBe('2027-01-19');
});

it('a page from the history of the browser shows the shop that was set up after it', async () => {
    dayOfTheBusiness = dayIs('2027-01-18');
    const mounted = mount(<TodayShow {...TODAY} shops={[]} />);
    expect(mounted.text()).not.toContain('How much?');
    await vi.advanceTimersByTimeAsync(0);
    expect(mounted.text()).toContain('How much?');
    mounted.change('amount', '90');
    await look(READY);
    expect(sent.at(-1)?.blanks).toMatchObject({ shop: 'shop-1', paid_from: 'drawer' });
});

describe('a cost card when the shops are others now', () => {
    const places = [{ id: 'drawer-2', name: 'Drawer The Carwash', takes_money: false, is_wallet: false }];
    const two = [
        ...TODAY.shops,
        { id: 'shop-2', name: 'The Carwash', drawer_id: 'drawer-2', has_drawer: true, has_box: false, places },
    ];

    async function seenAgain(shops: typeof two) {
        await vi.advanceTimersByTimeAsync(0);
        dayOfTheBusiness = dayIs('2027-01-18', shops);
        becomesVisible();
        await vi.advanceTimersByTimeAsync(0);
    }

    it('an untouched card is the one that a fresh page would show', async () => {
        const mounted = mount(<TodayShow {...TODAY} />);
        expect(mounted.text()).not.toContain('Which shop?');
        await seenAgain(two);
        expect(mounted.text()).toContain('Which shop?');
        expect(mounted.text()).not.toContain('Paid from');
        await save(mounted, { answer: 'needs_blank', blanks: [{ name: 'shop', why: 'Choose a shop.' }] });
        expect(sent.at(-1)).toMatchObject({ save: false, blanks: { shop: '', paid_from: '' } });
        expect(mounted.text()).toContain('Choose a shop.');
    });

    it('the only shop that is left is picked with its drawer', async () => {
        const mounted = mount(<TodayShow {...TODAY} shops={two} />);
        await seenAgain(TODAY.shops);
        expect(mounted.text()).not.toContain('Which shop?');
        await save(mounted, READY);
        expect(sent.at(-1)?.blanks).toMatchObject({ shop: 'shop-1', paid_from: 'drawer' });
    });

    it('a card with something typed on it keeps its shop', async () => {
        const mounted = mount(<TodayShow {...TODAY} />);
        mounted.change('amount', '90');
        await seenAgain(two);
        await look(READY);
        expect(sent.at(-1)?.blanks).toMatchObject({ amount: '90', shop: 'shop-1', paid_from: 'drawer' });
    });
});

it('the page of the shops asks when it opens, and shows the shop that was saved after it', async () => {
    loadsNext(CARWASH);
    const mounted = mount(shopPage());
    expect(valueOf(mounted, 'name')).toBe('');
    await vi.advanceTimersByTimeAsync(0);
    expect(valueOf(mounted, 'name')).toBe('Carwsh');

    // The same shop, saved again somewhere else.
    const now = { ...CARWASH, name: 'Carwash', updated_at: '2027-01-18T12:05:00Z' };
    loadsNext({ ...CARWASH, shop: 'shop-0', name: 'Another' }, now);
    becomesVisible();
    await vi.advanceTimersByTimeAsync(0);
    expect(valueOf(mounted, 'name')).toBe('Carwash');
    mounted.change('closes_at', '21:00');
    await look({ ...READY, shop_now: { updated_at: now.updated_at } });
    expect(sent.at(-1)?.blanks).toMatchObject({ shop: 'shop-1', name: 'Carwash' });
});

it('what arrives does not replace a shop card that has something on it', async () => {
    const typed = mount(shopPage());
    await vi.advanceTimersByTimeAsync(0);
    typed.change('name', 'Bakery');
    loadsNext(CARWASH);
    becomesVisible();
    await vi.advanceTimersByTimeAsync(0);
    expect(valueOf(typed, 'name')).toBe('Bakery');
    expect(typed.text()).toContain('Which shop?');

    await look({ ...READY, shop_now: null });
    await save(typed, 'lost');
    replies.push(READY);
    const locked = mount(shopPage());
    await vi.advanceTimersByTimeAsync(0);
    expect(valueOf(locked, 'name')).toBe('Bakery');
    expect(isReadOnly(locked)).toBe(true);
});

it('"New shop" stays when the shops arrive again', async () => {
    const mounted = mount(shopPage(CARWASH));
    const chips = mounted.find((props) => Array.isArray(props.children) && props.children[1] === 'New shop');
    (chips.children as Array<{ props: { onChange: () => void } }>)[0].props.onChange();
    await look({ ...READY, shop_now: null });
    loadsNext({ ...CARWASH, updated_at: '2027-01-18T12:05:00Z' });
    becomesVisible();
    await vi.advanceTimersByTimeAsync(0);
    expect(valueOf(mounted, 'name')).toBe('');
});

it('an answer that was overtaken does not bring older values back', async () => {
    const mounted = await savedIce();
    const older = onItsWay<Response>();
    dayOfTheBusiness = () => older.request;
    becomesVisible();
    dayOfTheBusiness = dayIs('2027-01-20');
    mounted.click('Add a cost');
    await vi.advanceTimersByTimeAsync(0);
    await older.answer(dayIs('2027-01-19')());
    expect(valueOf(mounted, 'day')).toBe('2027-01-20');
});

/** A request that is on its way until it is answered. */
function onItsWay<Answer>() {
    let answer = (_answer: Answer) => {};
    const request = new Promise<Answer>((resolve) => (answer = resolve));
    return { request, answer: (value: Answer) => (answer(value), vi.advanceTimersByTimeAsync(0)) };
}

const buttonOf = (mounted: Mounted, label: string) =>
    mounted.find((props) => props.children === label && !!props.onClick);
const ICE = { answer: 'done', receipt: { ...RECEIPT, blanks: { amount: '90', what: 'Ice', day: '2027-01-18' } } };

/** The card of a saved cost, with the door's look at its Undo. */
async function savedIce(): Promise<Mounted> {
    const mounted = mount(<TodayShow {...TODAY} />);
    mounted.change('amount', '90');
    await look(READY);
    await save(mounted, ICE, READY);
    mounted.text();
    await vi.advanceTimersByTimeAsync(0);
    expect(buttonOf(mounted, 'Add a cost')['aria-disabled']).toBe(false);
    return mounted;
}

it.each<[string, object, string, boolean]>([
    ['done', { answer: 'done', receipt: RECEIPT }, 'Taken back', false],
    ['refused', { answer: 'refused', why: 'The books are closed.' }, 'The books are closed.', false],
    ['no answer', { answer: 'nothing of the door' }, 'No answer yet.', true],
])('an Undo on its way holds back the next card, and its answer shows: %s', async (_name, reply, words, isHeld) => {
    const mounted = await savedIce();
    const undo = onItsWay<object>();
    replies.push(undo.request);
    mounted.click('Undo');
    expect(buttonOf(mounted, 'Add a cost')['aria-disabled']).toBe(true);
    mounted.click('Add a cost');
    await vi.advanceTimersByTimeAsync(0);
    expect(mounted.text()).toContain('₱90.00');

    await undo.answer(reply);
    expect(mounted.text()).toContain(words);
    expect(mounted.text()).toContain('₱90.00');
    expect(mounted.text().includes('Saved')).toBe(words !== 'Taken back');
    expect(buttonOf(mounted, 'Add a cost')['aria-disabled']).toBe(isHeld);
    mounted.click('Add a cost');
    await vi.advanceTimersByTimeAsync(0);
    expect(mounted.text().includes('How much?')).toBe(!isHeld);
});

it.each<[string, number, string]>([
    ['signed out', 401, 'You are signed out.'],
    ['not allowed', 403, 'Ask the owner.'],
    ['a conflict', 409, 'Ask the owner.'],
    ['not valid', 422, 'Ask the owner.'],
])('an Undo that gets a clear no after no answer lets the next card go: %s', async (_name, status, words) => {
    const mounted = await savedIce();
    replies.push('lost');
    await load(mounted, 'Undo');
    expect(mounted.text()).toContain('No answer yet.');
    expect(buttonOf(mounted, 'Add a cost')['aria-disabled']).toBe(true);

    replies.push(new Response(JSON.stringify({ message: 'Ask the owner.' }), { status }));
    await load(mounted, 'Undo');
    expect(mounted.text()).toContain(words);
    expect(buttonOf(mounted, 'Add a cost')['aria-disabled']).toBe(false);
    await load(mounted, 'Add a cost');
    expect(mounted.text()).toContain('How much?');
});

it('the way to the next card holds back the Undo', async () => {
    const mounted = await savedIce();
    const day = onItsWay<Response>();
    dayOfTheBusiness = () => day.request;
    mounted.click('Add a cost');
    expect(isReadOnly(mounted)).toBe(true);
    await day.answer(dayIs('2027-01-18')());
    expect(mounted.text()).toContain('How much?');
});

it('a save on its way holds back the blanks and the chips', async () => {
    const mounted = mount(<TodayShow {...TODAY} />);
    mounted.change('amount', '90');
    await look(READY);
    const request = onItsWay<object>();
    await save(mounted, request.request);
    const amount = () => mounted.find((props) => props.id === 'amount');
    expect(amount().readOnly).toBe(true);
    // Read-only and not disabled, so the focus and the keyboard of the phone stay.
    expect(isReadOnly(mounted)).toBe(false);
    mounted.change('amount', '95');
    mounted.change('who_got_it', 'dodong');
    expect(valueOf(mounted, 'who_got_it')).toBe('');
    await request.answer({ answer: 'refused', why: 'The books are closed.' });
    expect(amount().readOnly).toBe(false);
    expect(valueOf(mounted, 'amount')).toBe('90');
});

it('the focus goes to the first missing blank, or to the question', async () => {
    const focused: Array<Record<string, unknown>> = [];
    const mounted = mount(<TodayShow {...TODAY} />, (element) => void focused.push(element));
    await save(mounted, { answer: 'needs_blank', blanks: [{ name: 'amount', why: 'Fill this in.' }] });
    mounted.text();
    expect(focused.map(({ id }) => id)).toEqual(['amount']);

    await save(mounted, { answer: 'question', question: 'another_one', words: 'Is this another one?' });
    mounted.text();
    expect(focused.slice(1)).toMatchObject([{ role: 'alertdialog', tabIndex: -1 }]);

    mounted.click('No');
    mounted.text();
    expect(focused.slice(2)).toMatchObject([{ type: 'submit', children: 'Save' }]);
});

it('a cost of Monday comes back on Tuesday with its day, unless the person said that it is there already', async () => {
    const monday = mount(<TodayShow {...TODAY} />);
    monday.change('amount', '90');
    await look(READY);
    await save(monday, 'signed out');
    dayOfTheBusiness = dayIs('2027-01-19');
    replies.push(READY);
    const tuesday = mount(<TodayShow {...TODAY} today="2027-01-19" />);
    await vi.advanceTimersByTimeAsync(0);
    expect(valueOf(tuesday, 'day')).toBe('2027-01-18');
    await save(tuesday, { answer: 'question', question: 'another_one', words: 'Is this another one?' });
    expect(sent.at(-1)).toMatchObject({ save: true, blanks: { amount: '90', day: '2027-01-18' } });
    tuesday.click('No');
    for (const card of [tuesday, mount(<TodayShow {...TODAY} today="2027-01-19" />)]) {
        expect(valueOf(card, 'amount')).toBe('');
        expect(valueOf(card, 'day')).toBe('2027-01-19');
    }
});

it('a locked card asks before it is left', async () => {
    const focused: unknown[] = [];
    const mounted = mount(<TodayShow {...TODAY} />, ({ children }) => void focused.push(children));
    mounted.change('amount', '90');
    await look(READY);
    await save(mounted, 'lost');
    expect(mounted.text()).not.toContain('Leave this one');
    await save(mounted, 'lost');

    const question = 'It may be saved. Look at the entries first. Leave it?';
    mounted.click('Leave this one');
    expect(mounted.text()).toContain(question);
    mounted.click('Keep');
    expect(focused.at(-1)).toBe('Leave this one');
    expect(mounted.text()).not.toContain(question);
    expect(valueOf(mounted, 'amount')).toBe('90');

    mounted.click('Leave this one');
    mounted.click('Leave it');
    expect(valueOf(mounted, 'amount')).toBe('');
    expect(isReadOnly(mounted)).toBe(false);
    expect(mounted.text()).not.toMatch(/Leave|No answer/);
    expect(valueOf(mount(<TodayShow {...TODAY} />), 'amount')).toBe('');
});

it.each<[string, 'lost' | 'signed out', string, string]>([
    ['no answer', 'lost', 'No answer yet. Press Undo again.', 'Save'],
    ['signed out', 'signed out', 'You are signed out.', 'numbers'],
])('an Undo has its own sentence: %s', async (_name, reply, words, notSaid) => {
    replies.push(READY);
    const mounted = mount(<UndoButton receiptId="receipt-1" onUndone={() => {}} />);
    await vi.advanceTimersByTimeAsync(0);
    replies.push(reply);
    mounted.click('Undo');
    await vi.advanceTimersByTimeAsync(0);
    expect(mounted.text()).toContain(words);
    expect(mounted.text()).not.toContain(notSaid);
});

it('an Undo that asks to look again is repeated with its own word', async () => {
    replies.push(READY);
    const mounted = mount(<UndoButton receiptId="receipt-1" onUndone={() => {}} />);
    await vi.advanceTimersByTimeAsync(0);
    replies.push({ ...READY, answer: 'question', question: 'look_again', words: 'Look at it.', seen_hash: 'hash-2' });
    await load(mounted, 'Undo');
    expect(mounted.text()).toContain('Look at it.');
    expect(mounted.text()).not.toContain('Save');
    replies.push({ answer: 'done', receipt: RECEIPT });
    await load(mounted, 'Undo');
    expect(sent.at(-1)).toMatchObject({ save: true, seen_hash: 'hash-2' });
    expect(mounted.text()).toContain('Taken back');
});

it('"with other values" goes with the Undo of that save', async () => {
    const mounted = mount(<TodayShow {...TODAY} />);
    mounted.change('amount', '95');
    await look(READY);
    const why = 'This was saved before, with other values. Nothing was changed.';
    await save(mounted, { answer: 'refused', why, receipt: ICE.receipt }, READY);
    mounted.text();
    await vi.advanceTimersByTimeAsync(0);
    expect(mounted.text()).toContain('with other values');
    replies.push({ answer: 'done', receipt: RECEIPT });
    await load(mounted, 'Undo');
    expect(mounted.text()).toContain('Taken back');
    expect(mounted.text()).not.toContain('with other values');
});

it.each(['done', 'already_taken_back'])('an Undo says itself that it is taken back: %s', async (answer) => {
    replies.push(READY);
    const onUndone = vi.fn();
    const mounted = mount(<UndoButton receiptId="receipt-1" onUndone={onUndone} />);
    await vi.advanceTimersByTimeAsync(0);
    replies.push({ answer, receipt: RECEIPT });
    mounted.click('Undo');
    await vi.advanceTimersByTimeAsync(0);
    expect(mounted.text()).toBe('Taken back');
    expect(onUndone).toHaveBeenCalledTimes(1);
});

it('shops that are loaded again wait as long as a save, and what goes on without an answer waits shortly', async () => {
    const waits = vi.spyOn(AbortSignal, 'timeout');
    loadsNext(CARWASH);
    const mounted = mount(shopPage(CARWASH));
    await vi.advanceTimersByTimeAsync(0);
    getsFocus();
    await vi.advanceTimersByTimeAsync(0);
    expect(waits.mock.calls).toEqual([[PAGE_WAIT_MS], [PAGE_WAIT_MS]]);

    mounted.change('name', 'Carwash');
    await look({ ...READY, shop_now: { updated_at: '2027-01-18T12:05:00Z' } });
    waits.mockClear();
    await load(mounted, 'Load again');
    expect(waits.mock.calls).toEqual([[WAIT_MS]]);

    const ice = await savedIce();
    waits.mockClear();
    await load(ice, 'Add a cost');
    expect(waits.mock.calls).toEqual([[PAGE_WAIT_MS]]);
    expect(valueOf(ice, 'amount')).toBe('');
    waits.mockRestore();
});

it('a shop that is being loaded again holds back the chips', async () => {
    const mounted = mount(shopPage(CARWASH));
    mounted.change('name', 'Carwash');
    await look({ ...READY, shop_now: { updated_at: '2027-01-18T12:05:00Z' } });
    const shops = onItsWay<Response>();
    const ask = vi.fn(() => shops.request);
    shopsOfTheBusiness = ask;
    mounted.click('Load again');
    mounted.click('Load again');
    expect(ask).toHaveBeenCalledTimes(1);
    expect(isReadOnly(mounted)).toBe(true);
    await shops.answer(new Response('null'));
    expect(isReadOnly(mounted)).toBe(false);
});

const NOT_LOADED = 'No answer yet. Try again.';
const SIGNED_OUT = 'You are signed out.';
const KEPT = 'Your numbers are kept.';

it.each<[string, () => Response, string]>([
    [
        'no connection, or a redirect',
        () => {
            throw new TypeError('Failed to fetch');
        },
        NOT_LOADED,
    ],
    ['500', () => new Response('{"shops":[],"people":[]}', { status: 500 }), NOT_LOADED],
    ['a page of the network', () => new Response('<html>'), NOT_LOADED],
    ['no list of shops', () => new Response('{"people":[]}'), NOT_LOADED],
    ['403', () => new Response('{}', { status: 403 }), NOT_LOADED],
    ['401', () => new Response('{}', { status: 401 }), SIGNED_OUT],
    [
        '403 for the token of the page',
        () => new Response('{}', { status: 403, headers: { 'X-CSRF-Error': 'token-mismatch' } }),
        SIGNED_OUT,
    ],
])('shops that do not load leave the page as it is: %s', async (_name, answer, words) => {
    const mounted = mount(shopPage(CARWASH));
    mounted.change('name', 'Carwash');
    await look({ ...READY, shop_now: { updated_at: '2027-01-18T12:05:00Z' } });
    shopsOfTheBusiness = answer;
    await load(mounted, 'Load again');
    expect(mounted.text()).toContain(words);
    expect(mounted.text().includes(KEPT)).toBe(words === SIGNED_OUT);
    expect(valueOf(mounted, 'name')).toBe('Carwash');
    expect(buttonOf(mounted, 'Load again')['aria-disabled']).toBe(false);
    loadsNext(CARWASH);
    await load(mounted, 'Load again');
    expect(mounted.text()).not.toContain(words);
    expect(valueOf(mounted, 'name')).toBe('Carwsh');

    mounted.change('name', 'Carwash');
    await look({ ...READY, shop_now: { updated_at: SAVED_AT } });
    const { updated_at: _, ...saved } = CARWASH;
    const why = 'This was saved before, with other values. Nothing was changed.';
    await save(mounted, { answer: 'refused', why, receipt: { ...RECEIPT, blanks: saved } });
    shopsOfTheBusiness = answer;
    await load(mounted, 'Shops');
    expect(mounted.text()).toContain(why);
    expect(mounted.text()).toContain(words);
    expect(mounted.text()).not.toContain(KEPT);
    loadsNext(CARWASH);
    await load(mounted, 'Shops');
    expect(valueOf(mounted, 'name')).toBe('Carwash');
});

it.each([true, false])('a signed-out card promises its numbers only when the tab keeps them: %s', async (isKept) => {
    if (!isKept) {
        const setItem = () => {
            throw new DOMException('No', 'QuotaExceededError');
        };
        vi.stubGlobal('sessionStorage', { getItem: () => null, setItem, removeItem: () => {} });
    }
    const signedOut = isKept ? `${SIGNED_OUT} ${KEPT}` : SIGNED_OUT;
    const mounted = mount(shopPage(CARWASH));
    mounted.change('name', 'Carwash');
    await look({ ...READY, shop_now: { updated_at: SAVED_AT } });
    await save(mounted, 'signed out');
    expect(mounted.text()).toContain(signedOut);
    expect(mounted.text().includes(KEPT)).toBe(isKept);

    await save(mounted, {
        ...READY,
        answer: 'question',
        question: 'look_again',
        words: 'Look at it.',
        shop_now: { updated_at: '2027-01-18T12:05:00Z' },
    });
    shopsOfTheBusiness = () => new Response('{}', { status: 401 });
    await load(mounted, 'Load again');
    expect(mounted.text()).toContain(signedOut);
    expect(mounted.text().includes(KEPT)).toBe(isKept);
});

it('a new person who closes the shop stays on the card that is loaded', async () => {
    const mounted = mount(shopPage(CARWASH));
    mounted.change('name', 'Carwash');
    await look({ ...READY, shop_now: { updated_at: SAVED_AT } });
    await save(mounted, { answer: 'done', receipt: { ...RECEIPT, blanks: { name: 'Carwash' } } });
    const people = [...PEOPLE, { id: '2', name: 'Dado' }];
    shopsOfTheBusiness = () =>
        new Response(
            JSON.stringify({
                day_ends_in: DAY,
                shops: [{ ...CARWASH, who_closes: '2' }],
                people,
                first: NO_START.first,
            }),
        );
    await load(mounted, 'Shops');
    expect(valueOf(mounted, 'who_closes')).toBe('2');
});

it.each<[string, () => Response]>([
    [
        'no connection',
        () => {
            throw new TypeError('Failed to fetch');
        },
    ],
    ['401', () => new Response('{"message":"Unauthenticated."}', { status: 401 })],
    ['500', () => new Response('{"today":"2027-01-19"}', { status: 500 })],
    ['a page of the network', () => new Response('<html>')],
    ['no values', () => new Response('null')],
    ['no shops', () => new Response('{"today":"2027-01-19","people":[]}')],
])('asking for the day never leaves the card: %s', async (_name, answer) => {
    const mounted = mount(<TodayShow {...TODAY} />);
    mounted.change('amount', '90');
    await look(READY);
    dayOfTheBusiness = answer;
    becomesVisible();
    await vi.advanceTimersByTimeAsync(0);
    expect(valueOf(mounted, 'amount')).toBe('90');
    expect(valueOf(mounted, 'day')).toBe('2027-01-18');
    expect(page.reload).not.toHaveBeenCalled();

    await save(mounted, 'signed out');
    expect(mounted.text()).toContain('You are signed out. Your numbers are kept.');
    expect(valueOf(mounted, 'amount')).toBe('90');

    await save(mounted, { answer: 'done', receipt: { ...RECEIPT, blanks: { amount: '90', day: '2027-01-18' } } });
    mounted.click('Add a cost');
    await vi.advanceTimersByTimeAsync(0);
    expect(valueOf(mounted, 'amount')).toBe('');
});

it('a tab writes to the phone only when the server showed it the person after the last Sign out', async () => {
    const stop = watchWhoIsShown();
    const jenIsShown = () => {
        vi.advanceTimersByTime(1);
        const visit = { id: 'visit', only: [], except: [] };
        page.listeners.get('start')?.({ detail: { visit } });
        page.listeners.get('success')?.({
            detail: { page: { props: { auth: { user: { id: '1' } } } }, visitId: 'visit' },
        });
    };
    const others = [
        ['books.act.1:2:carinderia:cost.save:card-b', '{}'],
        ['books.signed_out.1:2', '{"at":1}'],
    ];
    for (const [name, value] of others) phone.set(name, value);
    jenIsShown();

    async function typeIce() {
        const card = mount(<TodayShow {...TODAY} />);
        card.change('amount', '90');
        await look(READY);
        return card;
    }
    const tabOfSignOut = tab;
    const late = await typeIce();
    const olderTab = (tab = new Map());
    const older = await typeIce();

    tab = tabOfSignOut;
    signOut('1');
    expect(tab.size).toBe(0);
    const signedOut = [...others, ['books.signed_out.1:1', expect.any(String)]];
    await save(late, 'lost');
    expect([...phone]).toEqual(signedOut);
    page.post.mock.lastCall?.[2].onFinish();
    expect(tab.size).toBe(0);

    tab = olderTab;
    await save(older, 'signed out');
    expect([...phone]).toEqual(signedOut);
    expect(older.text()).toContain(`${SIGNED_OUT} ${KEPT}`);

    tab = new Map();
    jenIsShown();
    await save(await typeIce(), 'lost');
    expect([...phone.keys()].filter((name) => name.startsWith('books.act.1:1:'))).toHaveLength(1);
    stop();
});

it('numbers that were typed are there after a reload, and "Your numbers are kept" is said only when they are', async () => {
    const typed = mount(<TodayShow {...TODAY} />);
    typed.change('amount', '90');
    await save(typed, 'lost');
    expect(typed.text()).toContain('No answer yet. Your numbers are kept. Press again.');
    replies.push(READY);
    expect(valueOf(mount(<TodayShow {...TODAY} />), 'amount')).toBe('90');
    await vi.advanceTimersByTimeAsync(0);

    vi.stubGlobal('sessionStorage', undefined);
    const inMemory = mount(<TodayShow {...TODAY} />);
    inMemory.change('amount', '90');
    await save(inMemory, 'lost');
    expect(inMemory.text()).toContain('No answer yet. Try again.');
    expect(inMemory.text()).not.toContain(KEPT);
});

it('a person who is not offered any more stands on the kept card, and can be cleared', async () => {
    const first = mount(<TodayShow {...TODAY} />);
    first.change('who_got_it', 'dodong');
    first.change('amount', '90');
    await look(READY);
    await save(first, { answer: 'refused', why: 'Not now.' });
    replies.push({ answer: 'refused', why: 'Not in this business.' });
    const again = mount(<TodayShow {...TODAY} people={[]} />);
    await vi.advanceTimersByTimeAsync(0);
    expect(again.text()).toContain('Who got it?—');
    again.change('who_got_it', '');
    expect(again.text()).toContain('Who got it?');
    expect(again.text()).not.toContain('—');
    await look(READY);
    replies.push(READY);
    const third = mount(<TodayShow {...TODAY} people={[]} />);
    await vi.advanceTimersByTimeAsync(0);
    expect(valueOf(third, 'who_got_it')).toBe('');
    await save(again, { answer: 'done', receipt: { ...RECEIPT, blanks: { amount: '90', day: '2027-01-18' } } });
    expect(sent.at(-1)).toMatchObject({ save: true, blanks: { amount: '90', who_got_it: '' } });
    expect(again.text()).toContain('Saved');
});

it.each([
    [
        'the place',
        { shops: [{ ...TODAY.shops[0], drawer_id: null, has_drawer: false, has_box: false, places: [] }] },
        'Paid from—',
    ],
    ['the shop', { shops: [{ ...TODAY.shops[0], id: 'shop-2' }] }, 'Which shop?—The CarinderiaPaid from—'],
])('a blank of a kept cost that holds a value has its field: %s', async (_name, now, words) => {
    const first = mount(<TodayShow {...TODAY} />);
    first.change('amount', '90');
    await look(READY);
    await save(first, { answer: 'refused', why: 'Not now.' });
    replies.push({ answer: 'refused', why: 'Not in this business.' });
    const again = mount(<TodayShow {...TODAY} {...now} />);
    await vi.advanceTimersByTimeAsync(0);
    expect(again.text()).toContain(words);
});

it('a blank of a kept shop that holds a value has its field', async () => {
    const first = mount(shopPage({ ...CARWASH, drawer: false, stays_in_drawer: '500' }));
    await save(first, { answer: 'refused', why: 'Not now.' });
    replies.push({ answer: 'refused', why: 'Not in this business.' });
    const again = mount(shopPage());
    await vi.advanceTimersByTimeAsync(0);
    expect(again.text()).toContain('Which shop?—New shop');
    expect(valueOf(again, 'stays_in_drawer')).toBe('500');
});

it.each([
    ['a person', 'who_got_it', { people: [] }],
    [
        'a place',
        'paid_from',
        { shops: [{ ...TODAY.shops[0], drawer_id: null, has_drawer: false, has_box: false, places: [] }] },
    ],
    ['a shop', 'shop', { shops: [{ ...TODAY.shops[0], id: 'shop-2' }] }],
])('a choice that is not offered any more stays on a cost, and the door refuses it: %s', async (_name, blank, now) => {
    const first = mount(<TodayShow {...TODAY} />);
    first.change('who_got_it', 'dodong');
    await save(first, 'lost');
    replies.push({ answer: 'refused', why: 'It is not in this business.' });

    const again = mount(<TodayShow {...TODAY} {...now} />);
    await vi.advanceTimersByTimeAsync(0);
    const kept = sent[0].blanks[blank];
    expect(kept).not.toBe('');
    await save(again, { answer: 'refused', why: 'It is not in this business.' });
    again.change('amount', '90');
    await look({ answer: 'refused', why: 'It is not in this business.' });
    expect(sent.at(-1)?.blanks[blank]).toBe(kept);
    expect(again.text()).toContain('—');
    await save(again, { answer: 'refused', why: 'It is not in this business.' });
    expect(again.text()).toContain('It is not in this business.');
});

it('a person who does not close the shop any more stays on its card, and the door refuses them', async () => {
    const first = mount(shopPage({ ...CARWASH, who_closes: '1' }));
    await save(first, 'lost');
    replies.push({ answer: 'refused', why: 'The person who closes is not in this business.' });
    const again = mount(<TodayShop canSave {...NO_START} shops={[CARWASH]} people={[]} />);
    await vi.advanceTimersByTimeAsync(0);
    const has = () => again.text().includes('Who closes?—');
    expect(has()).toBe(true);
    const why = 'The person who closes is not in this business.';
    await save(again, { answer: 'refused', why });
    again.change('name', 'Carwash');
    expect(has()).toBe(true);
    await look({ answer: 'refused', why });
    expect(sent.at(-1)?.blanks.who_closes).toBe('1');
    await save(again, { answer: 'refused', why });
    expect(again.text()).toContain(why);
    again.change('who_closes', '');
    expect(has()).toBe(false);
    await look({ ...READY, shop_now: { updated_at: SAVED_AT } });
});

it('a new shop whose answer was lost locks the card, and the next one is another shop', async () => {
    const mounted = mount(shopPage({ ...CARWASH, shop: 'shop-0', name: 'The Carinderia' }));
    const chip = (name: string) =>
        mounted.find((props) => {
            const label = props.children;
            return Array.isArray(label) && label[1] === name;
        }).children as Array<{ props: { checked: boolean; onChange: () => void } }>;
    chip('New shop')[0].props.onChange();
    mounted.change('name', 'Carwash');
    await look({ ...READY, shop_now: null });
    expect(isReadOnly(mounted)).toBe(false);
    await save(mounted, 'lost');
    const saved = sent.at(-1);

    expect(isReadOnly(mounted)).toBe(true);
    expect(mounted.text()).toContain('No answer yet. Save again.');
    chip('The Carinderia')[0].props.onChange();
    chip('New shop')[0].props.onChange();
    mounted.change('name', 'Bakery');
    expect(valueOf(mounted, 'name')).toBe('Carwash');

    const { updated_at: _, ...blanks } = { ...CARWASH, name: 'Carwash' };
    await save(mounted, { answer: 'already_done', receipt: { ...RECEIPT, blanks } });
    expect(sent.at(-1)).toEqual(saved);
    loadsNext({ ...CARWASH, name: 'Carwash' });
    await load(mounted, 'Shops');
    expect(isReadOnly(mounted)).toBe(false);
    chip('New shop')[0].props.onChange();
    expect(valueOf(mounted, 'name')).toBe('');
    mounted.change('name', 'Bakery');
    await look({ ...READY, shop_now: null });
    await save(mounted, { answer: 'done', receipt: { ...RECEIPT, blanks: { ...blanks, name: 'Bakery' } } });
    expect(sent.at(-1)).toMatchObject({ save: true, blanks: { shop: '', name: 'Bakery' } });
    expect(sent.at(-1)?.repeat_key).not.toBe(saved?.repeat_key);
});

it('a shop that was saved with other values is corrected, and not made twice', async () => {
    const mounted = mount(shopPage());
    mounted.change('name', 'Carwash');
    await look({ ...READY, shop_now: null });
    const { updated_at: _, ...saved } = CARWASH;
    const why = 'This was saved before, with other values. Nothing was changed.';
    await save(mounted, { answer: 'refused', why, receipt: { ...RECEIPT, blanks: saved } });
    expect(mounted.text()).toContain('Carwsh');

    loadsNext(CARWASH);
    await load(mounted, 'Shops');
    await look({ ...READY, shop_now: { updated_at: SAVED_AT } });
    await save(mounted, { answer: 'done', receipt: { ...RECEIPT, blanks: { ...saved, name: 'Carwash' } } });
    expect(sent.at(-1)).toMatchObject({ save: true, blanks: { shop: 'shop-1', name: 'Carwash' } });
});

it('the shop that was just saved is the one on the next card', async () => {
    const mounted = mount(shopPage());
    mounted.change('name', 'Carwsh');
    await look({ ...READY, shop_now: null });
    await save(mounted, { answer: 'done', receipt: { ...RECEIPT, blanks: { name: 'Carwsh' } } });
    // Somebody else gave it another name in the meantime.
    const now = { ...CARWASH, name: 'Carwash', updated_at: '2027-01-18T12:05:00Z' };
    loadsNext({ ...CARWASH, shop: 'shop-0', name: 'Another' }, now);
    await load(mounted, 'Shops');
    expect(mounted.find((props) => props.id === 'name').value).toBe('Carwash');
    mounted.change('name', 'The Carwash');
    await look({ ...READY, shop_now: { updated_at: now.updated_at } });
    expect(sent.at(-1)?.blanks).toMatchObject({ shop: 'shop-1', name: 'The Carwash' });
    expect(sent.at(-1)?.blanks).not.toHaveProperty('updated_at');
});

it('a shop that somebody else changed is loaded again', async () => {
    const mounted = mount(shopPage(CARWASH));
    mounted.change('name', 'Carwash');
    const now = { ...CARWASH, closes_at: '21:00', updated_at: '2027-01-18T12:05:00Z' };
    await look({ ...READY, shop_now: { updated_at: now.updated_at } });
    expect(mounted.text()).toContain('This shop was changed. Load it again.');
    expect(() => mounted.find((props) => props.type === 'submit')).toThrow();

    loadsNext(now);
    await load(mounted, 'Load again');
    expect(mounted.find((props) => props.id === 'closes_at').value).toBe('21:00');
    expect(mounted.find((props) => props.id === 'name').value).toBe('Carwsh');
    expect(mounted.text()).not.toContain('This shop was changed');
    expect(mounted.find((props) => props.type === 'submit')).toBeTruthy();
});
