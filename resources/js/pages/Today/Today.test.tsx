import type { ReactElement } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import { LOOK_AFTER_MS } from '@/lib/act';
import type { Blanks } from '@/types/act';
import TodayShop, { type LoadedShop } from './Shop';
import TodayShow, { type TodayShowProps } from './Show';

interface Reload {
    only: string[];
    onSuccess?: (page: { props: object }) => void;
    onFinish?: () => void;
}

const page = vi.hoisted(() => ({ reload: vi.fn<(options: Reload) => void>() }));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({
    Link: () => null,
    router: { reload: page.reload },
    usePage: () => ({
        url: '/w/carinderia/today',
        props: { auth: { user: { id: 1 } }, workspace: { slug: 'carinderia', functional_currency: 'PHP' } },
    }),
}));
vi.mock('@/layouts/SimpleLayout', () => ({ SimpleLayout: ({ children }: { children: unknown }) => children }));

interface Sent {
    save: boolean;
    blanks: Blanks;
}

const SAVED_AT = '2027-01-18T12:00:00Z';
const READY = { answer: 'ready', lines: [], seen_hash: 'hash-1' };
const RECEIPT = { id: 'receipt-1', records: [{ type: 'shop', id: 'shop-1' }], created_at: SAVED_AT };

let sent: Sent[];
let replies: Array<object | 'lost'>;
let becomesVisible: () => void;
let phone: Map<string, string>;

beforeEach(() => {
    vi.useFakeTimers();
    sent = [];
    replies = [];
    phone = new Map();
    page.reload.mockReset();
    vi.stubGlobal('localStorage', {
        getItem: (name: string) => phone.get(name) ?? null,
        setItem: (name: string, value: string) => phone.set(name, value),
        removeItem: (name: string) => phone.delete(name),
    });
    vi.stubGlobal('document', {
        querySelector: () => null,
        cookie: '',
        visibilityState: 'visible',
        addEventListener: (_name: string, listener: () => void) => (becomesVisible = listener),
        removeEventListener: () => {},
    });
    vi.stubGlobal('fetch', async (_url: string, init: RequestInit) => {
        sent.push(JSON.parse(init.body as string) as Sent);
        const reply = replies.shift();
        if (!reply) throw new Error('One request too many');
        if (reply === 'lost') throw new TypeError('Failed to fetch');
        return new Response(JSON.stringify(reply));
    });
});

afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

type Mounted = ReturnType<typeof mount>;

/** The server draws the page with these props when it is asked again. */
function loadsNext(mounted: Mounted, next: ReactElement<Record<string, unknown>>) {
    page.reload.mockImplementationOnce(({ onSuccess, onFinish }) => {
        mounted.rerender(next);
        onSuccess?.({ props: next.props });
        onFinish?.();
    });
}

async function look(...next: Array<object | 'lost'>) {
    replies.push(...next);
    await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
}

async function save(mounted: Mounted, ...next: Array<object | 'lost'>) {
    replies.push(...next);
    const submit = mounted.find((props) => 'onSubmit' in props).onSubmit as (event: object) => void;
    submit({ preventDefault: () => {} });
    await vi.advanceTimersByTimeAsync(0);
}

const TODAY: TodayShowProps = {
    canSave: true,
    canSetUpShops: true,
    today: '2027-01-18',
    shops: [
        { id: 'shop-1', name: 'The Carinderia', drawer_id: 'drawer', places: [{ id: 'drawer', name: 'Cash on Hand' }] },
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
const shopPage = (...shops: LoadedShop[]) => <TodayShop canSave shops={shops} people={[{ id: '1', name: 'Jen' }]} />;

it('the day is the one of the business when the page is seen again, and on the next card', async () => {
    const mounted = mount(<TodayShow {...TODAY} />);
    loadsNext(mounted, <TodayShow {...TODAY} today="2027-01-19" />);
    becomesVisible();
    expect(page.reload.mock.lastCall?.[0].only).toEqual(['today']);
    expect(mounted.find((props) => props.id === 'day').value).toBe('2027-01-19');

    mounted.change('amount', '90');
    await look(READY);
    expect(sent.at(-1)?.blanks.day).toBe('2027-01-19');
    await save(mounted, { answer: 'done', receipt: { ...RECEIPT, blanks: { amount: '90', day: '2027-01-19' } } });
    expect(mounted.text()).toContain('₱90.00');

    loadsNext(mounted, <TodayShow {...TODAY} today="2027-01-20" />);
    mounted.click('Add a cost');
    expect(mounted.find((props) => props.id === 'day').value).toBe('2027-01-20');
    expect(mounted.find((props) => props.id === 'amount').value).toBe('');
});

it.each([
    ['a person', 'who_got_it', { people: [] }],
    ['a place', 'paid_from', { shops: [{ ...TODAY.shops[0], drawer_id: null, places: [] }] }],
    ['a shop', 'shop', { shops: [{ ...TODAY.shops[0], id: 'shop-2' }] }],
])('a kept choice that is gone is empty: %s', async (_name, blank, now) => {
    const first = mount(<TodayShow {...TODAY} />);
    first.change('who_got_it', 'dodong');
    await save(first, 'lost');
    replies.push({ answer: 'refused', why: 'It is not in this business.' });

    const again = mount(<TodayShow {...TODAY} {...now} />);
    await vi.advanceTimersByTimeAsync(0);
    await look(READY);
    expect(sent.at(-1)?.blanks[blank]).toBe('');
    expect(again.text()).not.toMatch(/not in this business|No answer/);
    expect(again.text()).toContain('Save');
    if (blank === 'shop') expect(again.text()).toContain('Which shop?');
});

it('a kept person who does not close the shop any more is empty', async () => {
    const first = mount(shopPage({ ...CARWASH, who_closes: '1' }));
    await save(first, 'lost');
    replies.push({ answer: 'refused', why: 'The person who closes is not in this business.' });
    mount(<TodayShop canSave shops={[CARWASH]} people={[]} />);
    await vi.advanceTimersByTimeAsync(0);
    await look({ ...READY, shop_now: { updated_at: SAVED_AT } });
    expect(sent.at(-1)?.blanks.who_closes).toBe('');
});

it('a new shop whose answer was lost is renamed, and not made twice', async () => {
    const mounted = mount(shopPage());
    mounted.change('name', 'Carwsh');
    await look({ ...READY, shop_now: null });
    await save(mounted, 'lost');
    mounted.change('name', 'Carwash');
    const { updated_at: _, ...saved } = CARWASH;
    const why = 'This was saved before, with other values. Nothing was changed.';
    await save(mounted, { answer: 'refused', why, receipt: { ...RECEIPT, blanks: saved } });
    expect(mounted.text()).toContain('Carwsh');

    loadsNext(mounted, shopPage(CARWASH));
    mounted.click('Shops');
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
    loadsNext(mounted, shopPage({ ...CARWASH, shop: 'shop-0', name: 'Another' }, now));
    mounted.click('Shops');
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

    loadsNext(mounted, shopPage(now));
    mounted.click('Load again');
    expect(mounted.find((props) => props.id === 'closes_at').value).toBe('21:00');
    expect(mounted.find((props) => props.id === 'name').value).toBe('Carwsh');
    expect(mounted.text()).not.toContain('This shop was changed');
    expect(mounted.find((props) => props.type === 'submit')).toBeTruthy();
});
