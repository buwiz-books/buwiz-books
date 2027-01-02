import { expect, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import type { Evening, OfferedShop } from '@/components/evening/Boxes';
import { LOOK_AFTER_MS } from '@/lib/act';
import { storageOf } from '@/lib/testStorage';
import TodayShow, { type TodayShowProps } from '@/pages/Today/Show';
import type { Blanks, DayNumbers, EveningShown, Receipt } from '@/types/act';

export type Reply = object | 'lost' | 'signed out' | Promise<object>;
interface Said {
    text: string;
    day: string;
    shop: string;
    turn_id: string;
}
interface Sent {
    action: string;
    repeat_key: string;
    save: boolean;
    seen_hash: string | null;
    blanks: Blanks;
    answers: object;
}

const place = (id: string, name: string, takes_money: boolean, is_wallet = false) => ({
    id,
    name,
    takes_money,
    is_wallet,
});
export const CARINDERIA: OfferedShop = {
    id: 'shop-1',
    name: 'The Carinderia',
    drawer_id: 'drawer',
    has_drawer: true,
    has_box: true,
    places: [
        place('drawer', 'Cash on Hand', false),
        place('box', 'Box at Home', true),
        place('gcash', 'GCash', true, true),
    ],
};
export const SOFTWARE: OfferedShop = {
    id: 'shop-1',
    name: 'The Software',
    drawer_id: null,
    has_drawer: false,
    has_box: false,
    places: [place('gcash', 'GCash', true, true)],
};
export const OPEN: Evening = {
    shop: 'shop-1',
    day: '2027-01-18',
    state: 'open',
    one_invoice: null,
    receipt_id: null,
    shop_today: '2027-01-18',
};
export const SAVED: Evening = { ...OPEN, state: 'saved', one_invoice: '3850', receipt_id: 'receipt-1' };
export const PAGE: TodayShowProps = {
    canSave: true,
    canClose: true,
    canSetUpShops: true,
    canSay: false,
    today: '2027-01-18',
    shops: [CARINDERIA],
    people: [
        { id: 'dodong', name: 'Dodong' },
        { id: 'tess', name: 'Tess' },
    ],
    evening: OPEN,
};

export const RECEIPT: Receipt = {
    id: 'receipt-1',
    action: 'day.close',
    blanks: { shop: 'shop-1', day: '2027-01-18' },
    records: [],
    created_at: '2027-01-18T12:41:00Z',
};
const SUM: EveningShown = { sold: '3850', it_fits: null, gap: null, open_days_before: [], saved_earlier: [] };
const sale = (account: string, amount: string, person: object | null = null) => ({
    account_id: account,
    account,
    side: 'debit',
    amount,
    part: 'sales',
    person,
});
export const READY = {
    answer: 'ready',
    currency: 'PHP',
    ...SUM,
    lines: [
        sale('Cash on Hand', '2810'),
        sale('GCash', '780'),
        sale('Accounts Receivable', '260', { name: 'Dodong' }),
        { ...sale('Cost of Goods Sold', '1500'), part: 'costs' },
    ],
    seen_hash: 'hash-1',
};
export const DONE = { answer: 'done', receipt: RECEIPT };
export const NO_NUMBERS: DayNumbers = {
    sold: '0',
    paid_out: '0',
    i_took: '0',
    drawer_now: null,
    stays_for_tomorrow: null,
    to_box: null,
    said_total: null,
    gap: null,
    costs: [],
    wallet_in: [],
    not_paid: [],
    old_debts_paid: [],
    money_in_no_sale: [],
};
const GCASH = { id: 'gcash', name: 'GCash' };
const paid = (line: string, what: string, amount: string) => ({
    line,
    what,
    amount,
    person: null,
    place: { id: 'drawer', name: 'Cash on Hand' },
});
/** What the evening of The Carinderia is once it is saved. */
export const JANUARY_18: DayNumbers = {
    ...NO_NUMBERS,
    sold: '3850',
    paid_out: '2090',
    i_took: '300',
    drawer_now: '3270',
    stays_for_tomorrow: '2700',
    to_box: '570',
    costs: [paid('line-market', 'Market', '1500'), paid('line-helper', 'Helper', '500'), paid('line-ice', 'Ice', '90')],
    wallet_in: [{ place: GCASH, amount: '780' }],
    not_paid: [{ line: 'line-dodong', person: { id: 'dodong', name: 'Dodong' }, amount: '260' }],
    old_debts_paid: [{ line: 'line-tess', person: { id: 'tess', name: 'Tess' }, amount: '150', place: null }],
};
export const DAY = {
    answer: 'shown',
    day: '2027-01-18',
    currency: 'PHP',
    state: 'saved',
    numbers: JANUARY_18,
    saved_at: '2027-01-18T12:41:00Z',
    receipt_id: 'receipt-1',
    drawer_id: 'drawer',
};

export const server = {
    sent: [] as Sent[],
    replies: [] as Reply[],
    /** The words that the page sent, and what they get. */
    said: [] as Said[],
    cards: [] as Reply[],
    /** What the address of the page answers. Nothing is no answer. */
    page: null as Partial<TodayShowProps> | null,
    /** How long an answer of the address is on its way. */
    pageAfter: 0,
    /** What the server has of each day. */
    days: {} as Record<string, Evening>,
    /** The days that the door does not take. */
    refused: [] as string[],
    /** What got the focus: the ID or the words of each element. */
    focused: [] as string[],
    asked: [] as string[],
    /** The element that has the focus. */
    active: (): object | null => null,
    tab: new Map<string, string>(),
    phone: new Map<string, string>(),
};

/** A new phone and a server that has answered nothing. */
export function startServer() {
    vi.useFakeTimers();
    Object.assign(server, {
        sent: [],
        replies: [],
        said: [],
        cards: [],
        page: null,
        pageAfter: 0,
        days: {},
        refused: [],
        focused: [],
        asked: [],
        active: () => null,
        tab: new Map(),
        phone: new Map(),
    });
    vi.stubGlobal(
        'localStorage',
        storageOf(() => server.phone),
    );
    vi.stubGlobal(
        'sessionStorage',
        storageOf(() => server.tab),
    );
    // The one of the browser has a clock of its own.
    vi.stubGlobal('AbortSignal', {
        timeout: (ms: number) => {
            const late = new AbortController();
            setTimeout(() => late.abort(), ms);
            return late.signal;
        },
    });
    const listens = { addEventListener: () => {}, removeEventListener: () => {} };
    vi.stubGlobal('document', {
        querySelector: () => null,
        cookie: '',
        visibilityState: 'visible',
        get activeElement() {
            return server.active();
        },
        ...listens,
    });
    vi.stubGlobal('window', { ...listens, location: { hash: '' } });
    vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
        expect(new Headers(init.headers).get('X-Books-Person')).toBe('1');
        if (url.endsWith('/words')) {
            server.said.push(JSON.parse(init.body as string) as Said);
            const card = await server.cards.shift();
            if (!card) throw new Error(`Words too many: ${init.body as string}`);
            if (card === 'lost') throw new TypeError('Failed to fetch');
            if (card === 'signed out') return new Response('{}', { status: 401 });
            return card instanceof Response ? card : new Response(JSON.stringify(card));
        }
        if (!url.endsWith('/act')) {
            server.asked.push(url);
            if (server.pageAfter) await new Promise((come) => setTimeout(come, server.pageAfter));
            init.signal?.throwIfAborted();
            if (!server.page) throw new TypeError('Failed to fetch');
            const evening = eveningOf(new URLSearchParams(url.split('?')[1]).get('day'));
            return new Response(JSON.stringify({ day_ends_in: 86_400, ...server.page, evening }));
        }
        server.sent.push(JSON.parse(init.body as string) as Sent);
        // A promise is an answer that is still on its way.
        const reply = await server.replies.shift();
        if (!reply) throw new Error(`One request too many: ${init.body as string}`);
        if (reply === 'lost') throw new TypeError('Failed to fetch');
        if (reply === 'signed out') return new Response('{}', { status: 401 });
        remember(server.sent.at(-1)!, reply);
        return reply instanceof Response ? reply : new Response(JSON.stringify(reply));
    });
}

/** The evening of the day that the address names, or of the day that the shop has. */
function eveningOf(day: string | null): Evening | null | undefined {
    const evening = server.page?.evening;
    if (!evening) return evening;
    if (server.refused.includes(day ?? evening.day)) return null;
    server.days[evening.day] = evening;
    if (!day || day === evening.day) return evening;
    return { ...(server.days[day] ?? { ...OPEN, day }), shop_today: evening.shop_today };
}

function remember({ blanks }: Sent, reply: object) {
    const { answer, receipt } = reply as { answer?: string; receipt?: Receipt };
    const day = blanks.day as string;
    if (answer === 'done' && receipt?.action === 'day.close')
        server.days[day] = { ...SAVED, day, receipt_id: receipt.id };
    if (answer === 'done' && receipt?.action === 'day.rest') server.days[day] = { ...OPEN, day, state: 'rest' };
}

export function stopServer() {
    expect(server.replies).toEqual([]);
    expect(server.cards).toEqual([]);
    vi.useRealTimers();
    vi.unstubAllGlobals();
}

export type Mounted = ReturnType<typeof mount>;

/** Every tag of the page, in its order. */
export function tagsOf(mounted: Mounted): Array<Record<string, unknown>> {
    const all: Array<Record<string, unknown>> = [];
    try {
        mounted.find((props) => {
            all.push(props);
            return false;
        });
    } catch {
        // It looks at every tag and takes none.
    }
    return all;
}

/** An ID stands once on the page, and every label, list and description names one that is there. */
export function brokenIds(mounted: Mounted): string[] {
    const tags = tagsOf(mounted);
    const ids = tags.flatMap(({ id }) => (typeof id === 'string' ? [id] : []));
    const named = tags.flatMap(({ htmlFor, list, 'aria-describedby': why }) =>
        [htmlFor, list, why].flatMap((name) => (typeof name === 'string' ? name.split(' ') : [])),
    );
    return [
        ...ids.filter((id, at) => ids.indexOf(id) !== at).map((id) => `${id} is there twice`),
        ...named.filter((name) => !ids.includes(name)).map((name) => `${name} is not there`),
    ];
}

/** Draws until every request that a drawing starts has its answer. */
export async function settle(mounted: Mounted) {
    for (let round = 0; round < 5; round++) {
        mounted.text();
        await vi.advanceTimersByTimeAsync(0);
    }
    expect(brokenIds(mounted)).toEqual([]);
}

export async function open(props: Partial<TodayShowProps> = {}, ...replies: Reply[]): Promise<Mounted> {
    server.replies.push(...replies);
    const evening = props.evening ?? PAGE.evening;
    if (evening) server.days[evening.day] = evening;
    const wordsOf = (node: unknown): string =>
        Array.isArray(node) ? node.map(wordsOf).join('') : typeof node === 'string' ? node : '';
    const mounted = mount(<TodayShow {...PAGE} {...props} />, (element) =>
        server.focused.push((element.id as string | undefined) ?? wordsOf(element.children)),
    );
    server.active = mounted.active;
    await settle(mounted);
    return mounted;
}

/** The person stops typing, and the card looks. */
export async function look(...replies: Reply[]) {
    server.replies.push(...replies);
    await vi.advanceTimersByTimeAsync(LOOK_AFTER_MS);
}

export async function save(mounted: Mounted, ...replies: Reply[]) {
    server.replies.push(...replies);
    const submit = mounted.find((props) => 'onSubmit' in props).onSubmit as (event: object) => void;
    submit({ preventDefault: () => {} });
    await settle(mounted);
}

export async function tap(mounted: Mounted, label: string, ...replies: Reply[]) {
    server.replies.push(...replies);
    mounted.click(label);
    await settle(mounted);
}

/** What the server read in the words of January 18. */
export const CARD_OF_WORDS = {
    is_read: true,
    action: 'day.close',
    blanks: {
        drawer_now: '3,270',
        paid_out: [
            { what: 'Market', amount: '1,500', person: null, from: null },
            { what: 'helper', amount: '500', person: null, from: null },
            { what: 'ice', amount: '90', person: null, from: null },
        ],
        wallet_in: [{ place: 'gcash', amount: '780' }],
        not_paid: [{ person: 'dodong', amount: '260' }],
        old_debts_paid: [{ person: 'tess', amount: '150', place: null }],
        i_took: '300',
    },
    new_people: [],
    open: [],
    not_money: [],
    taken_back: [],
    weak: [],
};
/** A number of the words that waits, with nothing known of it. */
export const openNumber = (given: { number: string; name?: string; known?: object; amounts?: string[] }) => ({
    name: 'n1',
    why: 'what',
    amounts: [given.number],
    times: null,
    ...given,
    known: { goes_to: null, what: null, people: [], places: [], ...given.known },
});
export const SENTENCE =
    'Closed. Drawer 3,270. Market 1,500, helper 500, ice 90, I took 300. GCash 780. Dodong owes 260. Tess paid 150.';

/** The person writes the words and presses. */
export async function say(mounted: Mounted, words: string, ...cards: Reply[]) {
    mounted.change('say', words);
    server.cards.push(...cards);
    await save(mounted);
}

/** A card with the count on it, as the door showed it. */
export async function openWithCount(): Promise<Mounted> {
    const mounted = await open();
    mounted.change('drawer_now', '3,270');
    await look(READY);
    return mounted;
}
