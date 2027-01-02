import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { isAnythingUnsaved } from '@/lib/act';
import type { VisitOptions } from '@inertiajs/core';
import { mount } from '@/components/reconciliations/testMount';
import { storageOf } from '@/lib/testStorage';
import TodayShop, { type LoadedShop, type TodayShopProps } from '@/pages/Today/Shop';
import TodayShow from '@/pages/Today/Show';
import type { Blanks, DayNumbers, DayShown, Line, Receipt, Words } from '@/types/act';
import type { Evening, Named, OfferedShop } from './Boxes';
import type { FirstValues, LoadedStart } from './FirstNumbers';
import {
    brokenIds,
    CARINDERIA,
    NO_NUMBERS,
    openNumber,
    PAGE,
    READY,
    SOFTWARE,
    startServer,
    tagsOf,
    type Mounted,
} from './testEvening';

const page = vi.hoisted(() => ({
    url: '',
    visit: (() => {}) as (url: string, options: VisitOptions) => void,
}));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: {
        visit: (url: string, options: VisitOptions) => page.visit(url, options),
        // A reload and the history of the browser have only what the router was told.
        replace: ({ url }: { url: string }) => (page.url = url),
    },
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

beforeEach(() => void vi.useFakeTimers());
afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

/** The same numbers for the same seed. */
function randomOf(seed: number) {
    let state = seed;
    const next = () => {
        state = (state + 0x6d2b79f5) | 0;
        let mixed = Math.imul(state ^ (state >>> 15), 1 | state);
        mixed = (mixed + Math.imul(mixed ^ (mixed >>> 7), 61 | mixed)) ^ mixed;
        return ((mixed ^ (mixed >>> 14)) >>> 0) / 2 ** 32;
    };
    return { chance: (of: number) => next() < of, pick: <T,>(all: T[]): T => all[Math.floor(next() * all.length)] };
}

interface Cost {
    line: string;
    what: string;
    amount: string;
    /** The place that paid it. */
    from: string;
}
interface Day {
    state: Evening['state'];
    receipt: string | null;
    sold: string | null;
    /** What the wallet of a shop with a drawer got. */
    wallet: string;
    costs: Cost[];
    /** Whether it counted a drawer. The shop can give it up later, or get one. */
    hasDrawer: boolean;
    before: Day | null;
}
/** The places as a choice names them. */
const PLACE_NAMES: Record<string, string> = { drawer: 'The drawer', box: 'Box at Home', gcash: 'GCash' };
const WITHOUT_DRAWER: OfferedShop = {
    ...CARINDERIA,
    drawer_id: null,
    has_drawer: false,
    places: CARINDERIA.places.filter(({ id }) => id !== 'drawer'),
};
const NEVER: Day = { state: 'open', receipt: null, sold: null, wallet: '', costs: [], hasDrawer: false, before: null };
const dayOn = (date: number) => `2027-01-${String(date).padStart(2, '0')}`;
const dateOf = (day: string) => Number(day.slice(-2));
/** What is counted in the shop: the drawer, or the wallet of a shop without one. */
const numberOn = ({ drawer_now, wallet_in }: Blanks) =>
    (drawer_now as string) || ((wallet_in as Blanks[] | undefined)?.[0]?.amount as string) || '';

/** What the server reads in these words. Each text is one number, and the number says what becomes of it. */
function cardOfWords(text: string, { drawer_id: drawer }: OfferedShop) {
    const nothing = { new_people: [], open: [], not_money: [], taken_back: [], weak: [] };
    const numbers = (...known: object[]) =>
        known.map((one, at) =>
            openNumber({ name: `n${at + 1}`, number: text, amounts: known.length > 1 ? [] : [text], known: one }),
        );
    switch (Number(text) % 6) {
        case 0:
            return { is_read: false };
        case 1:
            return {
                ...nothing,
                is_read: true,
                action: 'day.close',
                blanks: {},
                open: numbers({}),
            };
        case 4:
            // The same number two times, and the words name places for the second.
            return {
                ...nothing,
                is_read: true,
                action: 'day.close',
                blanks: {},
                open: numbers({}, { goes_to: 'paid_out', what: 'Ice', places: ['gcash', 'box'] }),
            };
        case 5:
            return { ...nothing, is_read: true, action: 'cost.save', blanks: {}, open: numbers({}, { what: 'Ice' }) };
        case 2:
            return {
                ...nothing,
                is_read: true,
                action: 'cost.save',
                blanks: { what: 'Ice', amount: text, paid_from: drawer ?? 'gcash', who_got_it: null },
            };
        default: {
            const blanks = drawer ? { drawer_now: text } : { wallet_in: [{ place: 'gcash', amount: text }] };
            return { ...nothing, is_read: true, action: 'day.close', blanks };
        }
    }
}

const walletIn = ({ wallet_in: lines }: Blanks) => ((lines ?? []) as Line[]).find(({ amount }) => amount)?.amount ?? '';

interface Knock {
    action: string;
    repeat_key: string;
    save: boolean;
    seen_hash: string | null;
    blanks: Blanks;
}
type Said = { answer: string; receipt?: Receipt } & Record<string, unknown>;

/** The true state of the business, behind a door and a page that answer as the real ones do. */
class World {
    today = '2027-01-18';
    firstDay = '2027-01-01';
    days = new Map<string, Day>();
    receipts = new Map<string, { receipt: Receipt; sold: string | null; isBack: boolean }>();
    private keys = new Map<string, { what: string; receipt: string }>();

    constructor(
        public shop: OfferedShop,
        /** The day of the week on which the shop is closed, from the date. */
        private readonly restsOn: number | null,
    ) {}

    takes = (day: string) => this.firstDay <= day && day <= this.today;

    private hasCost = (day: string) =>
        [...this.receipts.values()].some(
            ({ receipt, isBack }) => !isBack && receipt.action === 'cost.save' && receipt.blanks.day === day,
        );

    /** A cost opens a rest day. */
    of(day: string): Day {
        const now = this.days.get(day) ?? NEVER;
        const isRest = now.state === 'rest' || (now.state === 'open' && dateOf(day) % 7 === this.restsOn);
        return now.state === 'saved' ? now : { ...now, state: isRest && !this.hasCost(day) ? 'rest' : 'open' };
    }

    /** The first day of the shop moves up to this one, when no day before it holds something. */
    begins(day: string) {
        const isInUse = (before: string) => this.of(before).state === 'saved' || this.hasCost(before);
        for (let date = dateOf(this.firstDay); date < dateOf(day); date++) if (isInUse(dayOn(date))) return;
        if (day > this.firstDay) this.firstDay = day;
    }

    evening(day = this.today): Evening {
        const { state, receipt, sold } = this.of(day);
        const isSaved = state === 'saved';
        return {
            shop: 'shop-1',
            day,
            state,
            one_invoice: isSaved ? sold : null,
            receipt_id: isSaved ? receipt : null,
            shop_today: this.today,
        };
    }

    eveningOfPage(asked: string | null): Evening | null {
        return this.takes(asked ?? this.today) ? this.evening(asked ?? undefined) : null;
    }

    /** The ID of a line is another one after each save, as its row is. */
    write(
        action: string,
        blanks: Blanks,
        state: Day['state'] | null,
        sold: string | null = null,
        { wallet, costs, hasDrawer }: Pick<Day, 'wallet' | 'costs' | 'hasDrawer'> = {
            ...NEVER,
            hasDrawer: this.shop.has_drawer,
        },
    ): Receipt {
        const id = `receipt-${this.receipts.size + 1}`;
        const ofReceipt = blanks as Receipt['blanks'];
        const receipt = { id, action, blanks: ofReceipt, records: [], created_at: '2027-01-18T12:41:00Z' };
        this.receipts.set(id, { receipt, sold, isBack: false });
        const day = blanks.day as string;
        const withIds = costs.map((cost, at) => ({ ...cost, line: `${id}-line-${at}` }));
        const before = this.of(day);
        if (state) this.days.set(day, { state, receipt: id, sold, wallet, costs: withIds, hasDrawer, before });
        return receipt;
    }

    takeBack(id: string) {
        const { receipt } = this.receipts.get(id)!;
        this.receipts.get(id)!.isBack = true;
        const day = receipt.blanks.day as string;
        if (receipt.action !== 'cost.save') this.days.set(day, this.of(day).before ?? NEVER);
    }

    /** Another phone does something to the day, when that can be done. */
    otherPhone(what: 'save' | 'fix' | 'rest' | 'take back', day: string, sold: string) {
        if (!this.takes(day)) return;
        const now = this.of(day);
        const blanks = { shop: 'shop-1', day };
        switch (what) {
            case 'save':
                if (now.state !== 'saved') this.write('day.close', blanks, 'saved', sold);
                return;
            case 'fix':
                if (now.state === 'saved') this.write('day.fix', blanks, 'saved', sold, now);
                return;
            case 'rest':
                if (now.state === 'open') this.write('day.rest', blanks, 'rest');
                return;
            case 'take back':
                if (now.receipt) this.takeBack(now.receipt);
                return;
        }
    }

    door({ action, repeat_key: key, save, seen_hash: seen, blanks }: Knock): Said {
        const day = blanks.day as string;
        const why = `The first day of this shop is ${this.firstDay}. Choose that day or a later one.`;
        if (action === 'day.show') {
            if (!this.takes(day)) return { answer: 'refused', why };
            const { state, receipt } = this.of(day);
            const isSaved = state === 'saved';
            return {
                answer: 'shown',
                day,
                currency: 'PHP',
                state,
                numbers: isSaved ? this.numbersOf(this.of(day)) : null,
                ...(isSaved && {
                    saved_at: '2027-01-18T12:41:00Z',
                    receipt_id: receipt,
                    drawer_id: this.of(day).hasDrawer ? 'drawer' : null,
                }),
            };
        }
        if (action === 'undo') return this.undo(blanks.receipt as string, save);

        const what = JSON.stringify([action, blanks]);
        const same = this.keys.get(key);
        if (same) {
            const { receipt, isBack } = this.receipts.get(same.receipt)!;
            if (same.what !== what) return { answer: 'refused', why: 'Saved before, with other values.', receipt };
            return { answer: isBack ? 'already_taken_back' : 'already_done', receipt };
        }
        const now = this.of(day);
        if (action === 'day.fix') return this.fix(now, { key, save, seen, blanks, what });
        if (action === 'cost.save') {
            if (!blanks.amount) return needs('amount');
            if (day < this.firstDay) return { answer: 'refused', why };
        } else {
            if (now.state === 'saved') {
                const { receipt } = this.receipts.get(now.receipt!)!;
                return { answer: 'refused', why: `${day} is saved already. Nothing was changed.`, receipt };
            }
            if (day > this.today) return { answer: 'refused', why: 'This day is after today.' };
            if (day < this.firstDay) return { answer: 'refused', why };
        }
        if (action === 'day.rest') {
            if (this.hasCost(day)) return { answer: 'refused', why: 'A cost is saved, so it is not a rest day.' };
            if (this.days.get(day)?.state === 'rest' && blanks.how_often === 'once')
                return { answer: 'refused', why: 'It is a rest day already.' };
        }
        if (action === 'day.close') {
            const at = (blanks.paid_out as Blanks[]).findIndex(({ what, amount }) => Boolean(what) !== Boolean(amount));
            if (this.shop.has_drawer && !blanks.drawer_now) return needs('drawer_now');
            if (at !== -1) {
                const blank = (blanks.paid_out as Blanks[])[at].what ? 'amount' : 'what';
                const why = 'Fill this in.';
                const list = { name: 'paid_out', why: `Line ${at + 1}, ${blank}: ${why}` };
                return { answer: 'needs_blank', blanks: [{ ...list, lines: [{ line: at + 1, blank, why }] }] };
            }
        }
        const sold = action === 'day.close' ? numberOn(blanks) || '0' : null;
        const ready = { ...READY, lines: [], sold: sold ?? undefined, seen_hash: `${what} ${now.state}` };
        if (!save) return { ...ready, answer: 'ready' };
        if (seen !== ready.seen_hash) return { ...ready, answer: 'question', question: 'look_again', words: 'Look.' };
        const state = { 'day.close': 'saved', 'day.rest': 'rest' }[action] as Day['state'] | undefined;
        const receipt = this.write(action, blanks, state ?? null, sold, {
            wallet: this.shop.has_drawer ? walletIn(blanks) : '',
            costs: ((blanks.paid_out ?? []) as Line[])
                .filter(({ what }) => what)
                .map(({ what, amount, from }) => ({
                    line: '',
                    what,
                    amount,
                    from: from || (this.shop.has_drawer ? 'drawer' : 'gcash'),
                })),
            hasDrawer: this.shop.has_drawer,
        });
        this.keys.set(key, { what, receipt: receipt.id });
        return { answer: 'done', receipt };
    }

    numbersOf({ sold, wallet, costs, hasDrawer }: Day): DayNumbers {
        const gcash = { id: 'gcash', name: 'GCash' };
        const count = sold ?? '0';
        return {
            ...NO_NUMBERS,
            sold: count,
            drawer_now: hasDrawer ? count : null,
            stays_for_tomorrow: hasDrawer ? count : null,
            wallet_in: (hasDrawer ? [wallet] : [count])
                .filter((amount) => amount !== '')
                .map((amount) => ({ place: gcash, amount })),
            costs: costs.map(({ from, ...cost }) => ({
                ...cost,
                person: null,
                place: { id: from, name: from === 'drawer' ? 'Cash on Hand' : PLACE_NAMES[from] },
            })),
        };
    }

    /** Only what changes, as `day.fix` takes it. */
    private fix(
        now: Day,
        {
            key,
            save,
            seen,
            blanks,
            what,
        }: { key: string; save: boolean; seen: string | null; blanks: Blanks; what: string },
    ): Said {
        if (now.state !== 'saved')
            return { answer: 'refused', why: 'This day is not saved yet, so there is nothing to fix.' };
        const lines = ((blanks.paid_out ?? []) as Line[]).filter((line) => Object.values(line).some(Boolean));
        if (lines.some(({ line, what, amount }) => !line && (!what || !amount)))
            return { answer: 'needs_blank', blanks: [{ name: 'paid_out', why: 'A new line needs all its blanks.' }] };
        if (lines.some(({ line }) => line && !now.costs.some((cost) => cost.line === line)))
            return { answer: 'refused', why: 'This line is not in the saved day any more.' };
        const fixed = now.costs.map((cost) => {
            const { what, amount, from } = lines.find(({ line }) => line === cost.line) ?? {};
            return { ...cost, what: what || cost.what, amount: amount || cost.amount, from: from || cost.from };
        });
        const added = lines
            .filter(({ line }) => !line)
            .map(({ what, amount, from }) => ({
                line: '',
                what,
                amount,
                from: from || (now.hasDrawer ? 'drawer' : 'gcash'),
            }));
        const wallet = walletIn(blanks);
        const will: Day = {
            ...now,
            sold: (now.hasDrawer ? (blanks.drawer_now as string) : wallet) || now.sold,
            wallet: (now.hasDrawer && wallet) || now.wallet,
            costs: [...fixed, ...added],
        };
        const [was, willBe] = [now, will].map((day) => this.numbersOf(day));
        if (JSON.stringify(was) === JSON.stringify(willBe)) {
            const { receipt } = this.receipts.get(now.receipt!)!;
            return { answer: 'refused', why: 'Nothing is different. The day stays as it is saved.', receipt };
        }
        const shown = { currency: 'PHP', day: blanks.day, was, will_be: willBe, takes_back: [], lines: [] };
        const ready = { ...shown, seen_hash: `${what} ${now.receipt}` };
        if (!save) return { ...ready, answer: 'ready' };
        if (seen !== ready.seen_hash) return { ...ready, answer: 'question', question: 'look_again', words: 'Look.' };
        const receipt = this.write('day.fix', blanks, 'saved', will.sold, will);
        this.keys.set(key, { what, receipt: receipt.id });
        return { answer: 'done', receipt };
    }

    private undo(id: string, save: boolean): Said {
        const { receipt, isBack } = this.receipts.get(id)!;
        const undone = { ...receipt, id: `undo-${id}`, action: 'undo', blanks: { receipt: id } };
        if (isBack) return { answer: 'already_done', receipt: undone };
        if (receipt.action !== 'cost.save' && this.of(receipt.blanks.day as string).receipt !== id)
            return { answer: 'refused', why: 'Something newer changed this day.' };
        if (!save) return { ...READY, lines: [], answer: 'ready' };
        this.takeBack(id);
        return { answer: 'done', receipt: undone };
    }
}

/** Whether a line or a box of the evening holds something. */
const isAnyIn = ({ shop: _shop, day: _day, ...boxes }: Blanks) => textsIn(boxes).some((text) => text !== '');
/** Whether a card of the evening has something that the person would miss. */
const holds = ({ how_often: often, ...blanks }: Blanks) => often === 'every_week' || isAnyIn(blanks);
/** No step needs more, so more of them are a circle. */
const MOST_IN_ONE_STEP = 24;

const cardOf = ({ action, blanks }: Knock) => (action === 'undo' ? `undo ${blanks.receipt as string}` : action);

/** While somebody is changing a day, the door does not show it and the page does not know its state. */
const IS_CHANGING = 'Someone is changing this day. Load it again.';

const needs = (name: string): Said => ({ answer: 'needs_blank', blanks: [{ name, why: 'Fill this in.' }] });

/** A request that has no answer on the page yet. */
interface Pending {
    /** Of words: the person took the boxes before the answer came. */
    isGivenUp?: boolean;
    order: number;
    url: string;
    knock?: Knock;
    /** The words that it brings for a card. */
    words?: Sentence;
    visit?: VisitOptions;
    /** What the server said, once the request was there. */
    said?: unknown;
    /** The request whose answer led to this one. Nothing for what a press, the focus, a timer or a load began. */
    because?: Pending;
    /** A press sent it. */
    isPressed: boolean;
    /** It came after the answer to a later one, so it brought nothing. */
    isLate?: boolean;
    /** The person did something after it was sent, so the card may leave its answer out. */
    isOvertaken: boolean;
    resolve: (response: Response) => void;
    reject: (error: Error) => void;
}

interface Sentence {
    text: string;
    day: string;
    shop: string;
    turn_id: string;
}

/** A card as the tab keeps it. */
interface KeptCard {
    key: string;
    blanks: Blanks;
    isLocked: boolean;
    under?: DayShown;
    words?: Words;
}
/** Whether a kept card has something that the person would miss. */
const isWorthKeeping = ({ isLocked, blanks, words }: KeptCard) => isLocked || words !== undefined || holds(blanks);

/** What one answer says about a day. */
interface Heard {
    order: number;
    state: Evening['state'] | 'not saved';
    receipt?: string | null;
    isSure: boolean;
}

/** The state by these answers, the newest first. That nothing is saved leaves a rest day as it is. */
function stateOf(all: Heard[]): Evening['state'] | undefined {
    const at = all.findIndex(({ state }) => state !== 'not saved');
    const state = all[at]?.state;
    return state === 'not saved' || (state === 'saved' && at > 0) ? 'open' : state;
}

/** The day that an address of the page names. */
const dayIn = (url: string) => new URLSearchParams(url.split('#')[0].split('?')[1]).get('day');

const WEEKDAY = /(?:Mon|Tues|Wednes|Thurs|Fri|Satur|Sun)day, January (\d+), 2027/;
const money = (sold: string) => `₱${Number(sold).toLocaleString('en')}`;
/** Every text that somebody typed in these blanks. */
const textsIn = (value: unknown): string[] =>
    typeof value === 'string'
        ? [value]
        : value && typeof value === 'object'
          ? Object.values(value).flatMap(textsIn)
          : [];

/** One person with one phone, two tabs, and everything that can happen around them. */
class Walk {
    readonly trace: string[] = [];
    private readonly random: ReturnType<typeof randomOf>;
    private readonly world: World;
    /** Whether somebody is changing a day just when it is read. It has numbers of its own, so the steps stay the same. */
    private readonly changing: ReturnType<typeof randomOf>;
    private tabs = [new Map<string, string>(), new Map<string, string>()];
    private phone = new Map<string, string>();
    private listeners = new Map<string, Set<() => void>>();
    private mounted!: Mounted;
    private pending: Pending[] = [];
    private order = 0;
    private typedCount = 0;
    private focused: string[] = [];
    private broken: string[] = [];

    /** What was typed and not saved. Every typed text is another one. */
    private unsaved = new Set<string>();
    /** What the door said that it has, also when the card did not wait for that answer. */
    private settled = new Set<string>();
    /** What the person agreed to lose, and the last request before they did. */
    private leaving: { texts: Set<string>; order: number } | null = null;
    private arrivedAfter = -1;
    /** What this page saved itself. Its Undo brings it back. */
    private saved: { receipt: string; day: string; texts: string[] } | null = null;
    private newestUndo = new Map<string, number>();
    private heard = new Map<string, Heard[]>();
    /** The days of which an answer said that they are saved, since the page opened. */
    private toldSaved = new Set<string>();
    private isFocusOwed = false;
    /** A fix of this page was saved or left, and the person did not press "Fix the day" since. */
    private isFixOver = false;
    private isOpening = false;
    private wasFix = false;
    private shownDays = new Set<string>();
    private sentDays: string[] = [];
    /** Where the person goes on to. */
    private nextDay = '';
    /** Saves of the evening without an answer since the page opened, by key. */
    private tries = new Map<string, number>();

    /** The request whose answer the page has just got, or whose loss. */
    private cause?: Pending;
    private isPressing = false;
    /** When a cost was saved or taken back, and when the page asked for its day last. */
    private costAt = -1;
    private pageAskedAt = -1;
    /** The newest answer of the page. It leaves out what it asked before that. */
    private newestPage = -1;
    /** The cards that this tab keeps while the page shows a locked one of another tab. */
    private waiting: string[] = [];
    /** Every day that the page heard as the one that the shop has. */
    private todays = new Set<string>();
    /** The newest request of each card. It does not wait for an earlier one. */
    private newestOf = new Map<string, number>();
    private sentInStep = 0;
    /** What the door showed of each card since the person changed it. */
    private seen = new Map<string, { content: string; isPressed: boolean }>();
    private changedAt = new Map<string, number>();
    /** The newest answer to each card for what is on it, and every sentence with which the door refused. */
    private newestSaid = new Map<string, Said>();
    private whys = new Set<string>();
    /** The cards with a save on its way or behind them. The same request goes again without a look. */
    private sentToSave = new Set<string>();
    /** The field that the person types in, until the next press. */
    private typing: { id: string; value: string } | null = null;
    /** The numbers that the person said, and what each turn brought to the server. */
    private said = new Set<string>();
    private turns = new Map<string, string>();
    /** The words on the card of each day. */
    private keptWords = new Map<string, string>();
    /** What was typed for each number of the words that waits. */
    private typedFor = new Map<string, string>();
    /** For which day the person took the boxes, in each tab and by the address of the card. */
    private byHand = [new Map<string, string>(), new Map<string, string>()];
    /** The same for boxes that held something: numbers of a day that was taken back, or of a card that was kept. */
    private held = [new Map<string, string>(), new Map<string, string>()];
    /** The last button that could ask was "Say it again". */
    private isAgain = false;

    constructor(
        seed: number,
        private readonly changesDays: boolean,
        /** Whether the person fixes a day. The rows with a name from before walk without it, so their steps stay the same. */
        private readonly fixes: boolean,
        /** Whether the page has the box for the words. */
        private readonly says: boolean,
    ) {
        this.random = randomOf(seed);
        this.changing = randomOf(-seed);
        const [shop, restsOn] = this.random.pick<[OfferedShop, number | null]>([
            [CARINDERIA, null],
            [CARINDERIA, null],
            [SOFTWARE, null],
            [CARINDERIA, 4],
            [CARINDERIA, 5],
            [SOFTWARE, 4],
        ]);
        this.world = new World(shop, restsOn);
    }

    async start() {
        vi.stubGlobal(
            'localStorage',
            storageOf(() => this.phone),
        );
        vi.stubGlobal(
            'sessionStorage',
            storageOf(() => this.tabs[0]),
        );
        vi.stubGlobal('AbortSignal', {
            timeout: (ms: number) => {
                const late = new AbortController();
                setTimeout(() => late.abort(), ms);
                return late.signal;
            },
        });
        const listens = {
            addEventListener: (name: string, tell: () => void) => {
                this.listeners.set(name, (this.listeners.get(name) ?? new Set()).add(tell));
            },
            removeEventListener: (name: string, tell: () => void) => void this.listeners.get(name)?.delete(tell),
        };
        const active = () => this.mounted?.active() ?? null;
        vi.stubGlobal('document', {
            querySelector: () => null,
            cookie: '',
            visibilityState: 'visible',
            get activeElement() {
                return active();
            },
            ...listens,
        });
        const location = {
            get hash() {
                return page.url.match(/#.*/)?.[0] ?? '';
            },
        };
        vi.stubGlobal('window', { ...listens, location });
        vi.stubGlobal('fetch', (url: string, init: RequestInit) => this.fetch(url, init));
        page.visit = (url, visit) => {
            this.pending.push({
                order: this.order++,
                url,
                visit,
                isPressed: true,
                isOvertaken: false,
                resolve: () => {},
                reject: () => {},
            });
        };
        const day = this.random.pick(['', '', '&day=2027-01-18']);
        if (this.random.chance(0.3))
            this.world.otherPhone(this.random.pick(['save', 'rest']), this.world.today, '5000');
        await this.open(`/w/carinderia/today?shop=shop-1${day}`);
        this.check(true);
    }

    private async open(url: string) {
        // Nothing of the page before goes on, and the server can still get what was sent.
        for (const old of this.pending) if (this.random.chance(0.5)) this.process(old);
        this.pending = [];
        this.mounted?.rerender(null as never);
        this.listeners.clear();
        page.url = url;
        const asked = dayIn(url);
        const evening = this.eveningOfPage(asked);
        this.heard = new Map();
        this.toldSaved = new Set();
        if (evening && evening.state !== 'unknown')
            this.tell(evening.day, { order: -1, state: evening.state, receipt: evening.receipt_id, isSure: true });
        this.cause = undefined;
        this.seen = new Map();
        this.changedAt = new Map();
        this.newestSaid = new Map();
        this.costAt = -1;
        this.typing = null;
        this.saved = null;
        this.isFixOver = false;
        this.wasFix = false;
        if (this.isFocusOwed) this.focused = [];
        this.isFocusOwed = false;
        this.tries = new Map();
        this.waiting = ['day.close', 'day.fix'].flatMap((action) => {
            const name = `${action}:shop-1${asked ? `@${asked}` : ''}:`;
            const mine = this.keptHere(action)?.key;
            const isLockedElsewhere = [...this.phone].some(
                ([key, card]) =>
                    key.includes(name) && !key.endsWith(mine ?? '-') && (JSON.parse(card) as KeptCard).isLocked,
            );
            return isLockedElsewhere && mine ? [mine] : [];
        });
        this.newestPage = -1;
        // A kept card looks again for its own day, before the page says which day is shown.
        const ofAddress = `:shop-1${asked ? `@${asked}` : ''}:card-`;
        const lockedHere = [...this.phone].flatMap(([key, card]) =>
            key.includes('day.') && key.includes(ofAddress) ? [(JSON.parse(card) as { blanks: Blanks }).blanks] : [],
        );
        const keptDays = ['day.close', 'day.fix', 'day.rest'].flatMap((action) => {
            const kept = this.keptHere(action);
            return kept && isWorthKeeping(kept) ? [kept.blanks] : [];
        });
        const pins = [...lockedHere, ...keptDays];
        for (const { day } of pins) this.shownDays.add(day as string);
        this.isOpening = true;
        this.mounted = mount(
            <TodayShow
                {...PAGE}
                canSay={this.says}
                shops={[this.world.shop]}
                today={this.world.today}
                evening={evening}
            />,
            (element) => void this.focused.push((element.id as string | undefined) ?? 'another element'),
        );
        this.isOpening = false;
        await this.settle();
        const first = this.shownDay();
        const expected = pins.length > 0 ? pins.map(({ day }) => day as string) : [evening?.day ?? ''];
        if (!expected.includes(first)) this.broken.push(`I11: it begins on ${first}, and not on ${expected.join()}`);
        const isRest = this.tags((props) => props['aria-label'] === 'We were closed' && 'onSubmit' in props).length > 0;
        if (isRest && !pins.some((blanks) => 'how_often' in blanks))
            this.broken.push('I11: it begins with "We were closed", and nothing is on that card');
    }

    private async settle() {
        for (let round = 0; round < 6; round++) {
            this.mounted.text();
            await vi.advanceTimersByTimeAsync(0);
        }
    }

    private tell(day: string, heard: Heard) {
        if (heard.state === 'saved') this.toldSaved.add(day);
        this.heard.set(day, [...(this.heard.get(day) ?? []), heard]);
    }

    private fetch(url: string, init: RequestInit): Promise<Response> {
        const knock = url.endsWith('/act') ? (JSON.parse(init.body as string) as Knock) : undefined;
        if (
            knock?.save &&
            this.pending.some((other) => other.knock?.save && other.knock.repeat_key === knock.repeat_key)
        )
            this.broken.push(`I4: ${knock.action} was sent again before its answer`);
        if (knock && ['day.close', 'day.fix', 'day.rest', 'day.show'].includes(knock.action)) {
            if (knock.blanks.shop !== 'shop-1') this.broken.push('I4: another shop');
            this.sentDays.push(knock.blanks.day as string);
        }
        const words = url.endsWith('/words') ? (JSON.parse(init.body as string) as Sentence) : undefined;
        if (words) this.checkWords(words);
        if (knock?.action === 'day.close' && this.hasOpenNumber())
            this.broken.push('I19: the door was asked while a number of the words waits');
        // A save without an answer of the other tab is in front of the card that waits.
        const ofCost = this.keptCost();
        if (knock?.action === 'cost.save' && knock.repeat_key === ofCost?.key && this.openIn(ofCost).length > 0)
            this.broken.push('I19: the door was asked for a cost while a number of the words waits');
        if (!knock && !words) {
            this.pageAskedAt = this.order;
            const asked = new URLSearchParams(url.split('?')[1]);
            if (asked.get('shop') !== 'shop-1') this.broken.push(`I4: no shop in ${url}`);
            if (asked.get('day')) this.sentDays.push(asked.get('day')!);
        }
        this.checkWhy(url, knock);
        if (knock) this.newestOf.set(cardOf(knock), this.order);
        // A page that opens is not there yet.
        if (knock?.action === 'day.fix' && !this.isOpening) this.checkChoices(knock.blanks);
        if (knock?.action === 'undo') this.newestUndo.set(knock.blanks.receipt as string, this.order);
        return new Promise((resolve, reject) => {
            const mine: Pending = {
                order: this.order++,
                url,
                knock,
                words,
                because: this.cause,
                isPressed: this.isPressing && !this.cause,
                isOvertaken: false,
                resolve,
                reject,
            };
            this.pending.push(mine);
            init.signal?.addEventListener('abort', () => {
                if (!this.pending.includes(mine)) return;
                // The server can still get it.
                if (this.random.chance(0.5)) this.process(mine);
                this.lose(mine);
                // What the clock starts after that is not because of it.
                setTimeout(() => (this.cause = undefined), 0);
            });
        });
    }

    /** Words go only with a press, for the day on the card, and one turn is one text. */
    private checkWords({ text, day, shop, turn_id: turn }: Sentence) {
        if (this.cause || !this.isPressing) this.broken.push('I18: words were sent without a press');
        // A tab shows the words of another one from the phone.
        const ofTurn = [...this.tabs[0].values(), ...this.phone.values()].find((card) => card.includes(turn));
        if (day !== (JSON.parse(ofTurn ?? '{}') as Partial<KeptCard>).blanks?.day || shop !== 'shop-1')
            this.broken.push(`I18: words for ${day} on another card`);
        const what = `${text} ${day}`;
        if ((this.turns.get(turn) ?? what) !== what) this.broken.push('I18: one turn has two texts');
        this.turns.set(turn, what);
    }

    private openIn = (card: KeptCard | null) =>
        (card?.words?.read?.open ?? []).map((open) => ({ ...open, id: `${card!.words!.turn_id}.${open.name}` }));

    private hasOpenNumber = () => this.openIn(this.keptHere('day.close')).length > 0;

    private keptCost(): KeptCard | null {
        const kept = this.tabs[0].get('books.act.1:1:carinderia:cost.save');
        return kept ? (JSON.parse(kept) as KeptCard) : null;
    }

    /** The fields for the numbers that wait, in the order of the page. */
    private openFields = () =>
        this.inputs().filter((props) => props['aria-label'] === 'How much?' && String(props.id).includes('.'));

    /** What the page shows and what the phone keeps. */
    private everything = () =>
        [
            this.mounted.text(),
            ...this.inputs().map(({ id, value }) => `${id as string}=${value as string}`),
            ...this.tabs.flatMap((kept) => [...kept]),
            ...this.phone,
        ].join('\n');

    /** What every request has to come from, and what the door must have shown before a save. */
    private checkWhy(url: string, knock?: Knock) {
        const nameOf = (url: string, knock?: Knock) =>
            knock ? `${knock.action} ${knock.save} ${(knock.blanks.day ?? knock.blanks.receipt) as string}` : url;
        const name = nameOf(url, knock);
        const before: string[] = [];
        const isToldOf = (day: unknown, after: number) =>
            (this.heard.get(day as string) ?? []).some(({ order }) => order > after);
        let isReadForNews = false;
        // An Undo of another phone is another version of the day, so the day is read for it. The Undo of a day that was
        // read again is a card that is loaded. An answer that came too late is none.
        const isNews = ({ knock: asked, said, isLate }: Pending) =>
            isLate ||
            (asked?.action === 'undo' && (said as Said).answer === 'already_done') ||
            (asked?.action === 'day.show' && knock?.action === 'undo');
        for (let one = this.cause; one && !isNews(one); one = one.because) {
            before.unshift(nameOf(one.url, one.knock));
            // The day is read once more for an answer that was asked for later and says something else.
            if (before[0] === name && knock?.action === 'day.show')
                isReadForNews ||= isToldOf(knock.blanks.day, one.order);
        }
        if (before.includes(name) && !isReadForNews)
            this.broken.push(`I7: ${name} came again after ${before.join(', ')}`);
        if (knock?.save && this.cause) this.broken.push(`I7: an answer sent ${name}`);
        if (++this.sentInStep > MOST_IN_ONE_STEP) this.broken.push(`I7: ${this.sentInStep} requests in one step`);

        if (!knock?.save || knock.action === 'undo' || this.sentToSave.has(knock.repeat_key)) return;
        this.sentToSave.add(knock.repeat_key);
        const shown = this.seen.get(knock.action);
        if (shown?.content !== JSON.stringify(knock.blanks))
            this.broken.push(`I8: ${knock.action} was saved, and the door did not show it`);
        else if (knock.action === 'day.close' && !isAnyIn(knock.blanks) && !shown.isPressed)
            this.broken.push('I8: an empty evening was saved by the first press');
    }

    /** Every choice of a place on the fix says what goes to the door for it. */
    private checkChoices(blanks: Blanks) {
        const under = this.keptHere('day.fix')?.under;
        const saved = under?.numbers?.costs ?? [];
        for (const { id, value, children } of this.tags(({ id }) => /^paid_out\.\d+\.from$/.test(String(id)))) {
            const at = Number((id as string).split('.')[1]);
            const { none, options } = (children as { props: { none: string; options: Named[] } }).props;
            const says = value === '' ? none : (options.find((one) => one.id === value)?.name ?? 'nothing offered');
            const sent = (blanks.paid_out as Line[] | undefined)?.[at]?.from || saved.at(at)?.place.id;
            const isLater = sent === 'drawer' && !under?.drawer_id;
            const means = isLater ? 'Cash on Hand' : sent ? PLACE_NAMES[sent] : none;
            if (says !== means) this.broken.push(`I15: ${id as string} says "${says}", and "${means}" is sent`);
        }
    }

    private isChanging = () => this.changesDays && this.changing.chance(0.15);

    private eveningOfPage(asked: string | null): Evening | null {
        const evening = this.world.eveningOfPage(asked);
        if (!evening || !this.isChanging()) return evening;
        return { ...evening, state: 'unknown', why: IS_CHANGING, one_invoice: null, receipt_id: null };
    }

    private process(request: Pending) {
        if (request.said !== undefined) return;
        if (request.knock?.action === 'day.show' && this.isChanging()) {
            request.said = { answer: 'refused', why: IS_CHANGING };
            return;
        }
        const asked = new URLSearchParams(request.url.split('?')[1]).get('day');
        const { today, shop } = this.world;
        request.said = request.words
            ? cardOfWords(request.words.text, shop)
            : request.knock
              ? this.world.door(request.knock)
              : { ...PAGE, shops: [shop], day_ends_in: 86_400, today, evening: this.eveningOfPage(asked) };
    }

    private lose(request: Pending) {
        this.pending = this.pending.filter((other) => other !== request);
        const { knock, visit } = request;
        this.cause = request;
        // The card says that no answer came only after a press. Else the sentence of the last answer stays.
        if (knock && request.isPressed && request.order === this.newestOf.get(knock.action))
            this.newestSaid.set(knock.action, { answer: 'none' });
        if (knock?.save) this.tries.set(knock.repeat_key, (this.tries.get(knock.repeat_key) ?? 0) + 1);
        if (!visit) return request.reject(new TypeError('Failed to fetch'));
        visit.onNetworkError?.(new Error('offline'));
        visit.onFinish?.({} as never);
    }

    private async answer(request: Pending) {
        this.process(request);
        this.pending = this.pending.filter((other) => other !== request);
        const { knock, visit, order, isOvertaken } = request;
        this.cause = request;
        if (visit) {
            this.arrivedAfter = order;
            visit.onSuccess?.({ component: 'Today/Show', props: request.said } as never);
            await vi.advanceTimersByTimeAsync(0);
            return this.open(request.url);
        }
        this.trace.push(
            `  ${knock ? `${knock.action} ${knock.save}` : request.url}: ${JSON.stringify(request.said).slice(0, 150)}`,
        );
        // It opens the card, so a later try is the first one again.
        if (knock?.save) this.tries.delete(knock.repeat_key);
        if (knock) {
            const isSure = !isOvertaken && order === this.newestOf.get(cardOf(knock));
            this.hear(knock, request.said as Said, order, isSure, request.isPressed);
        } else if (request.words) {
            // A card for words that the person did not wait for is none.
            if (request.isGivenUp) {
                const before = this.everything();
                request.resolve(new Response(JSON.stringify(request.said)));
                await this.settle();
                if (this.everything() !== before) this.broken.push('I21: an answer that was given up changed the page');
                return;
            }
        } else if ((request.said as { evening: Evening | null }).evening?.state !== 'unknown') {
            this.arrivedAfter = order;
            request.isLate = order < this.newestPage;
            this.newestPage = Math.max(order, this.newestPage);
            const { evening } = request.said as { evening: Evening | null };
            this.todays.add((request.said as { today: string }).today);
            if (evening)
                this.tell(evening.day, { order, state: evening.state, receipt: evening.receipt_id, isSure: true });
        }
        request.resolve(new Response(JSON.stringify(request.said)));
    }

    private hear({ action, blanks, save }: Knock, said: Said, order: number, isSure: boolean, isPressed: boolean) {
        const isDone = said.answer === 'done' || said.answer === 'already_done';
        // The card waits only for its newest request.
        const isNewest = action === 'undo' || order === this.newestOf.get(action);
        const isOfTheCard = isNewest && order >= (this.changedAt.get(action) ?? 0);
        if (isOfTheCard && (said.answer === 'ready' || said.question === 'look_again'))
            this.seen.set(action, { content: JSON.stringify(blanks), isPressed });
        if (isOfTheCard) this.newestSaid.set(action, said);
        if (said.answer === 'refused' && !said.receipt) this.whys.add(said.why as string);
        if (action === 'undo') {
            // The button waits only for the newest answer.
            if (!isDone || this.newestUndo.get(blanks.receipt as string) !== order) return;
            if (isSure && this.world.receipts.get(blanks.receipt as string)!.receipt.action === 'cost.save')
                this.costAt = this.order;
            // What the day is after it, only the next answer says.
            const undone = this.world.receipts.get(blanks.receipt as string)!.receipt.blanks.day as string;
            const later = (this.heard.get(undone) ?? []).filter((heard) => heard.order > order);
            this.heard.set(undone, later);
            if (this.saved?.receipt === blanks.receipt) this.bringBack();
            return;
        }
        // A fix ends with every receipt.
        if (action === 'day.fix' && said.receipt && isSure) this.isFixOver = true;
        const isEnded = action === 'day.fix' && said.answer === 'already_taken_back';
        // A card that waits for the answer to its save takes no change, so what is typed on another card changes nothing.
        if (isEnded && (save || isSure)) textsIn(blanks).forEach((text) => this.unsaved.delete(text));
        if (isDone) textsIn(blanks).forEach((text) => this.settled.add(text));
        // What was said is saved with its evening, also a number that the person left out.
        if (isDone && action === 'day.close') {
            const words = this.keptWords.get(blanks.day as string);
            if (words) {
                this.unsaved.delete(words);
                this.settled.add(words);
            }
        }
        if (isDone && (save || isSure)) {
            const texts = textsIn(blanks).filter((text) => this.unsaved.delete(text));
            // The next evening begins with the box for the words.
            if (action === 'day.close') {
                // An Undo brings the boxes of that day back.
                this.byHand[0].forEach((day, address) => this.held[0].set(address, day));
                this.byHand[0].clear();
            }
            if (action === 'day.close') this.saved = { receipt: said.receipt!.id, day: blanks.day as string, texts };
        }
        if (action === 'cost.save') {
            if (isDone && isSure) this.costAt = this.order;
            return;
        }
        const day = blanks.day as string;
        if (action === 'day.show') {
            if (said.answer !== 'shown') return;
            // Only the saved day asks for it, and it can have made room for another card.
            if (this.tags((props) => props['aria-label'] === 'The saved day').length === 0) return;
            const receipt = (said.receipt_id as string | undefined) ?? null;
            this.tell(day, { order, state: said.state as Evening['state'], receipt, isSure: true });
            // Another phone took back what this page saved.
            if (said.state === 'open' && this.saved?.day === day) this.bringBack();
        } else if (action === 'day.fix' && !said.receipt) {
            // A saved day is under it, and the answer does not name its save.
        } else if (said.receipt && said.answer !== 'already_taken_back') {
            const state = said.receipt.action === 'day.rest' ? 'rest' : 'saved';
            this.tell(day, { order, state, receipt: said.receipt.id, isSure });
        } else if (['ready', 'question', 'already_taken_back'].includes(said.answer)) {
            this.tell(day, { order, state: 'not saved', isSure });
        }
    }

    /** The save of this page does not stand any more, so its numbers are not saved. */
    private bringBack() {
        for (const text of this.saved!.texts) {
            this.unsaved.add(text);
            this.settled.delete(text);
        }
        this.saved = null;
    }

    /** All tags that fit, in the order of the page. */
    private tags(fits: (props: Record<string, unknown>) => boolean): Array<Record<string, unknown>> {
        return tagsOf(this.mounted).filter(fits);
    }

    private evening(): string {
        const text = this.mounted.text();
        const isOfEvening = ({ 'aria-label': label, ...props }: Record<string, unknown>) =>
            'onSubmit' in props ? label !== 'Add a cost' : /^(The saved day|Closed|Today)$/.test(String(label));
        if (this.tags(isOfEvening).length === 0) return '';
        const cost = this.tags(({ 'aria-label': label }) => label === 'Add a cost').length > 0;
        return cost ? text.slice(0, text.indexOf('How much?')) : text.slice(0, text.lastIndexOf('Add a cost'));
    }

    /** Nothing when the page has no evening. */
    private shownDay(): string {
        const found = WEEKDAY.exec(this.evening());
        return found ? dayOn(Number(found[1])) : '';
    }

    private hasForm = (title: string) =>
        this.tags((props) => props['aria-label'] === title && 'onSubmit' in props).length > 0;

    private hasBoxes = () => this.hasForm('Close the day');

    private hasFix = () => this.hasForm('Fix the day');

    private inputs = () =>
        this.tags((props) => 'onChange' in props && 'value' in props && typeof props.id === 'string');

    private labels(): string[] {
        const wordsOf = (node: unknown): string => {
            if (Array.isArray(node)) return node.map(wordsOf).join('');
            if (node && typeof node === 'object' && 'props' in node)
                return wordsOf((node as { props: { children?: unknown } }).props.children);
            return typeof node === 'string' ? node : '';
        };
        const isFree = (props: Record<string, unknown>) => 'onClick' in props && !props['aria-disabled'];
        const labels = this.tags(isFree).map(({ children }) => wordsOf(children).trim());
        // The saved cost holds its Undo back in a fieldset while the next card is on its way.
        const isHeldBack = this.tags(({ disabled, children }) => disabled === true && Boolean(children)).length > 0;
        return labels
            .filter((label) => label !== 'Undo' || !isHeldBack)
            .filter((label) => label !== 'Fix the day' || this.fixes);
    }

    private isHere(text: string): boolean {
        const isIn = (kept: Map<string, string>) => [...kept.values()].some((card) => card.includes(`"${text}"`));
        return this.inputs().some(({ value }) => value === text) || [...this.tabs, this.phone].some(isIn);
    }

    /** The cards of the evening on this address, as this tab keeps them. */
    private keptHere(action: string): KeptCard | null {
        const day = dayIn(page.url);
        const kept = this.tabs[0].get(`books.act.1:1:carinderia:${action}:shop-1${day ? `@${day}` : ''}`);
        return kept ? (JSON.parse(kept) as KeptCard) : null;
    }

    private isUnsavedHere(): boolean {
        // The boxes of a fix show saved numbers too, and its card keeps what changes.
        const onPage = this.hasFix()
            ? []
            : this.inputs().filter(({ id }) => !['amount', 'what'].includes(id as string));
        // "Go on" does not empty a card that waits in the tab.
        const kept = ['day.close', 'day.fix'].flatMap((action) => {
            const card = this.keptHere(action);
            return card && !this.waiting.includes(card.key)
                ? [...textsIn(card.blanks), ...(card.words ? [card.words.text] : [])]
                : [];
        });
        const texts = [...onPage.map(({ value }) => value as string), ...kept];
        // The words stay on the card, also when the person says that the number in them is none.
        const { words, key } = this.keptHere('day.close') ?? {};
        if (words && !this.waiting.includes(key!) && !this.settled.has(words.text)) return true;
        return (
            texts.some((text) => this.unsaved.has(text)) || this.keptHere('day.rest')?.blanks.how_often === 'every_week'
        );
    }

    /** Whether the fix in front changes something: a text, or the place of a cost. The cards behind it stay when the person leaves it. */
    private isFixUnsaved(): boolean {
        const kept = this.keptHere('day.fix');
        const costs = (kept?.blanks.paid_out ?? []) as Array<{ from?: string }>;
        return (
            kept !== null &&
            (textsIn(kept.blanks).some((text) => this.unsaved.has(text)) || costs.some(({ from }) => Boolean(from)))
        );
    }

    private valueOf(id: string): string {
        return (this.inputs().find((props) => props.id === id)?.value as string | undefined) ?? '';
    }

    private type(id: string, value: string) {
        const was = this.inputs().find((props) => props.id === id)?.value as string;
        this.mounted.enter(id);
        this.mounted.change(id, value);
        const field = this.inputs().find((props) => props.id === id);
        const now = field?.value as string;
        if (!field) this.broken.push(`I24: ${id} went while the person typed in it`);
        else if (!this.mounted.hasFocus(id)) this.broken.push(`I24: the focus left ${id} while the person typed`);
        // A card that waits for its answer takes nothing.
        if ((now ?? '') !== value || was === value) return;
        for (const request of this.pending) request.isOvertaken = true;
        if (id === 'say' && value) this.said.add(value);
        this.changes(id === 'amount' ? 'cost.save' : this.hasFix() ? 'day.fix' : 'day.close');
        // An empty box can go with an answer, when the day is closed on another phone.
        this.typing = value ? { id, value } : null;
        this.unsaved.delete(was);
        if (value) this.unsaved.add(value);
    }

    private changes(action: string) {
        this.seen.delete(action);
        this.newestSaid.delete(action);
        this.changedAt.set(action, this.order);
    }

    private press(label: string) {
        const isNote = label === 'Load again' && this.hasBoxes();
        const isChoiceNote = label === 'Load again' && this.evening().includes('How often?');
        const isOfFix = this.hasFix() && /^(Load again|Back to the day)$/.test(label);
        const asks = label.startsWith('Go on to') || isNote || isChoiceNote || isOfFix;
        const goesTo = /^Go on to January (\d+)/.exec(label)?.[1];
        if (label === 'Fix the day') {
            this.isFixOver = false;
            this.wasFix = false;
        }
        if (asks || label === 'Say it again') this.isAgain = label === 'Say it again';
        const address = dayIn(page.url) ?? '';
        if (label === 'Fill the boxes yourself.') this.byHand[0].set(address, this.shownDay());
        if (label === 'Say it' || label === 'Say it again') {
            this.byHand[0].delete(address);
            this.held[0].delete(address);
        }
        if (label === 'Fill the boxes yourself.')
            for (const request of this.pending) if (request.words) request.isGivenUp = true;
        const [ofCost] = this.openIn(this.keptCost());
        if (/^The (next )?cost/.test(label) && ofCost) {
            this.changes('cost.save');
            const waits = this.openFields().find(({ id }) => id === ofCost.id)?.value as string;
            if (label.startsWith('The next cost') && waits) this.unsaved.add(waits);
        }
        // The person says that this number is none. Words that still wait for their card are not a part of it.
        if (label === 'It is no money') {
            const cards = [...this.phone.values()].map((card) => (JSON.parse(card) as Partial<KeptCard>).words);
            const waiting = cards.flatMap((words) => (words && !words.read ? [words.text] : []));
            this.said.forEach((text) => !waiting.includes(text) && this.unsaved.delete(text));
        }
        if (goesTo) {
            this.nextDay = `2027-01-${goesTo}`;
            // The choice ends with the card of this day, or stays when the visit gets no answer.
            const ofDay = this.byHand[0].get(address);
            if (ofDay !== undefined) this.held[0].set(address, ofDay);
            this.byHand[0].delete(address);
        }
        const isUnsaved = isOfFix ? this.isFixUnsaved() : this.isUnsavedHere();
        if (label === 'Leave them' || (label === 'Leave it' && !this.mounted.text().includes('It may be saved.'))) {
            // Words go back into their box at once, and everything else waits for what takes its place.
            this.leaving = { texts: new Set(this.unsaved), order: this.isAgain ? -2 : this.order - 1 };
        } else if (label === 'Leave it') {
            this.leaving = { texts: new Set(this.unsaved), order: -2 };
        }
        for (const request of this.pending) request.isOvertaken = true;
        this.mounted.click(label);
        if (asks && /not saved\. Leave (them|it)\?/.test(this.evening()) !== isUnsaved)
            this.broken.push(`I5: "${label}" ${isUnsaved ? 'did not ask' : 'asked'}`);
    }

    private submit(form: Record<string, unknown>) {
        for (const request of this.pending) request.isOvertaken = true;
        // By the button, or by Enter in the field.
        if (this.random.chance(0.5)) this.mounted.enter();
        (form.onSubmit as (event: object) => void)({ preventDefault: () => {} });
    }

    async step() {
        const { random, world } = this;
        this.shownDays = new Set([this.shownDay()]);
        this.sentDays = [];
        this.focused = [];
        this.cause = undefined;
        this.sentInStep = 0;
        const number = () => String(1000 + ++this.typedCount);
        const isFree = ({ readOnly, id }: Record<string, unknown>) =>
            !readOnly && /^(drawer_now|amount|paid_out\.\d+\.(what|amount)|wallet-gcash|say)$/.test(id as string);
        const ways: Array<[number, string, () => unknown, boolean?]> = [
            [
                6,
                'type',
                () => {
                    const boxes = this.inputs().filter(isFree);
                    if (boxes.length === 0) return;
                    const id = random.pick(boxes).id as string;
                    const value = random.chance(0.15) ? '' : number();
                    this.trace.push(`  ${id} = "${value}"`);
                    this.type(id, value);
                },
                true,
            ],
            [
                7,
                'press a button',
                () => {
                    const label = random.pick(this.labels());
                    if (!label) return;
                    this.trace.push(`  "${label}"`);
                    this.press(label);
                },
                true,
            ],
            [
                6,
                'press what is asked',
                () => {
                    const asked =
                        /^(Leave them|Leave it|Keep|Save again|Leave this one|Load again|Go on to .*|Undo|Close the day|Back to the day|Fill the boxes yourself\.|Say it)$/;
                    const label = random.pick(this.labels().filter((one) => asked.test(one)));
                    if (!label) return;
                    this.trace.push(`  "${label}"`);
                    this.press(label);
                },
                true,
            ],
            [
                5,
                'count, and press Save when the sum is there',
                async () => {
                    const id = world.shop.has_drawer ? 'drawer_now' : 'wallet-gcash';
                    await this.typeAndSave(id, number(), 'Close the day', isFree);
                },
                true,
            ],
            [
                4,
                'a cost, and press Save when the sum is there',
                async () => {
                    if (this.labels().includes('Add a cost')) this.press('Add a cost');
                    const day = random.pick([this.shownDay(), world.today]);
                    const [field] = this.tags(({ id }) => id === 'day');
                    if (day && field && !field.readOnly) this.mounted.change('day', day);
                    await this.typeAndSave('amount', number(), 'Add a cost', isFree);
                },
                true,
            ],
            [
                3,
                'type in one card while the other waits',
                async () => {
                    const [form] = this.tags((props) => 'onSubmit' in props && props['aria-label'] !== 'Add a cost');
                    if (form) this.submit(form);
                    if (this.labels().includes('Add a cost')) this.press('Add a cost');
                    const [amount] = this.inputs().filter((props) => props.id === 'amount' && isFree(props));
                    if (amount) this.type('amount', number());
                },
                true,
            ],
            [
                2,
                'press Save two times on what is there',
                async () => {
                    for (let press = 0; press < 2; press++) {
                        const [form] = this.tags((props) => 'onSubmit' in props);
                        if (form) this.submit(form);
                        await this.answerAll();
                    }
                },
                true,
            ],
            [
                3,
                '"We were open", and then "We were closed"',
                async () => {
                    for (const label of ['We were open', 'We were closed']) {
                        if (this.labels().includes(label)) this.press(label);
                        if (random.chance(0.5)) await this.answerAll();
                    }
                },
                true,
            ],
            [
                1,
                'the first day of the shop moves',
                () => {
                    const from = dateOf(this.shownDay() || world.today) + 1;
                    const days = Array.from({ length: dateOf(world.today) - from + 1 }, (_, at) => dayOn(from + at));
                    if (days.length > 0) world.begins(random.pick(days));
                },
            ],
            [
                5,
                'press Save',
                () => {
                    const forms = this.tags((props) => 'onSubmit' in props);
                    if (forms.length === 0) return;
                    const form = random.pick(forms);
                    this.trace.push(`  ${form['aria-label'] as string}`);
                    this.submit(form);
                },
                true,
            ],
            [
                2,
                'choose every week',
                () => {
                    const [chip] = this.tags(({ id }) => id === 'how_often-every_week');
                    if (!chip) return;
                    const before = this.keptHere('day.rest')?.blanks.how_often;
                    this.mounted.change('how_often-every_week', '');
                    // While a press is on its way the choice stays as it is.
                    if (this.keptHere('day.rest')?.blanks.how_often === before) return;
                    for (const request of this.pending) request.isOvertaken = true;
                    this.changes('day.rest');
                },
                true,
            ],
            [
                12,
                'every answer arrives',
                async () => {
                    for (let round = 0; round < 8 && this.pending.length > 0; round++) {
                        await this.answer(this.pending[0]);
                        await this.settle();
                    }
                },
            ],
            [4, 'an answer arrives', () => this.pending.length > 0 && this.answer(random.pick(this.pending))],
            [
                3,
                'an answer is lost',
                () => {
                    if (this.pending.length === 0) return;
                    const request = random.pick(this.pending);
                    if (random.chance(0.5)) this.process(request);
                    this.lose(request);
                },
            ],
            [1, 'the server gets a request', () => this.pending.length > 0 && this.process(random.pick(this.pending))],
            [6, 'a moment', () => vi.advanceTimersByTimeAsync(400)],
            [1, '6 seconds', () => vi.advanceTimersByTimeAsync(6_000)],
            [1, '31 seconds', () => vi.advanceTimersByTimeAsync(31_000)],
            [1, '61 seconds', () => vi.advanceTimersByTimeAsync(61_000)],
            [2, 'reload', () => this.open(page.url)],
            [
                this.says ? 2 : 0,
                'the app is closed and opened',
                () => {
                    this.tabs[0].clear();
                    this.byHand[0].clear();
                    this.held[0].clear();
                    // Typed numbers end with their tab, and words without a card stay.
                    for (const text of this.unsaved)
                        if (
                            ![...this.tabs, this.phone].some((kept) =>
                                [...kept.values()].some((card) => card.includes(`"${text}"`)),
                            )
                        )
                            this.unsaved.delete(text);
                    return this.open(page.url);
                },
            ],
            [
                1,
                'the other tab',
                () => {
                    this.tabs.reverse();
                    this.byHand.reverse();
                    this.held.reverse();
                    return this.open(page.url);
                },
            ],
            [2, 'the window gets the focus', () => this.listeners.get('focus')?.forEach((tell) => tell())],
            [
                4,
                'another phone',
                () => {
                    const what = random.pick(['save', 'fix', 'rest', 'take back'] as const);
                    const day = random.pick([this.shownDay() || world.today, world.today]);
                    this.trace.push(`  ${what} ${day}`);
                    world.otherPhone(what, day, number());
                },
            ],
            [
                1,
                'the day moves on',
                () => {
                    const day = Number(world.today.slice(-2));
                    if (day < 28) world.today = `2027-01-${day + 1}`;
                },
            ],
        ];
        if (this.fixes)
            ways.push(
                [
                    6,
                    'fix the day, and press Save when the sum is there',
                    async () => {
                        if (this.labels().includes('Fix the day')) this.press('Fix the day');
                        const boxes = this.hasFix() ? this.inputs().filter(isFree) : [];
                        const ofTheDay = boxes.filter(({ id }) => id !== 'amount');
                        if (ofTheDay.length === 0) return;
                        await this.typeAndSave(random.pick(ofTheDay).id as string, number(), 'Fix the day', isFree);
                    },
                    true,
                ],
                [
                    1,
                    'the button "Fix the day" of a cost',
                    () => this.open(`/w/carinderia/today?shop=shop-1&day=${this.shownDay() || world.today}#fix`),
                ],
                [
                    3,
                    'choose another place on a fix',
                    () => {
                        if (this.hasFix() && this.labels().includes('More')) this.press('More');
                        const places = this.hasFix()
                            ? this.tags(({ id }) => /^paid_out\.\d+\.from$/.test(String(id)))
                            : [];
                        if (places.length === 0) return;
                        const { id, children } = random.pick(places);
                        const { options } = (children as { props: { options: Named[] } }).props;
                        const value = random.pick(['', ...options.map((place) => place.id)]);
                        this.trace.push(`  ${id as string} = "${value}"`);
                        const before = JSON.stringify(this.keptHere('day.fix')?.blanks);
                        this.mounted.change(id as string, value);
                        if (JSON.stringify(this.keptHere('day.fix')?.blanks) === before) return;
                        for (const request of this.pending) request.isOvertaken = true;
                        this.changes('day.fix');
                    },
                    true,
                ],
                [
                    1,
                    'the shop gives up its drawer, or takes it again',
                    () => {
                        if (world.shop === CARINDERIA) world.shop = WITHOUT_DRAWER;
                        else if (world.shop === WITHOUT_DRAWER) world.shop = CARINDERIA;
                    },
                ],
            );
        if (this.says)
            ways.push(
                [
                    2,
                    'take the boxes, and the day moves on',
                    async () => {
                        if (this.labels().includes('Fill the boxes yourself.')) this.press('Fill the boxes yourself.');
                        const day = Number(world.today.slice(-2));
                        if (day < 28) world.today = `2027-01-${day + 1}`;
                        await vi.advanceTimersByTimeAsync(61_000);
                        await this.answerAll();
                        const goOn = this.labels().find((label) => label.startsWith('Go on to'));
                        if (goOn && random.chance(0.5)) this.press(goOn);
                        await this.answerAll();
                    },
                    true,
                ],
                [
                    3,
                    'type a number, delete it, and say another',
                    async () => {
                        if (this.labels().includes('Add a cost')) this.press('Add a cost');
                        const boxes = this.inputs().filter((props) => isFree(props) && props.id !== 'say');
                        if (boxes.length === 0) return;
                        const id = random.pick(boxes).id as string;
                        this.trace.push(`  ${id}`);
                        this.type(id, number());
                        this.type(id, '');
                        if (!this.inputs().some((props) => props.id === 'say' && isFree(props))) return;
                        // It names one cost, and nothing else.
                        const text = String(Number(number()) * 6 + 2);
                        this.type('say', text);
                        const isCostFree = this.isCostFree();
                        const [form] = this.tags((props) => props['aria-label'] === 'Say your day');
                        this.submit(form);
                        this.typing = null;
                        await this.answerAll();
                        if (isCostFree && this.mounted.text().includes('Save the cost below first.'))
                            this.broken.push('I25: nothing is on the card of the cost, and the words did not get it');
                    },
                    true,
                ],
                [
                    8,
                    'say a number, and press',
                    async () => {
                        if (!this.inputs().some((props) => props.id === 'say' && isFree(props))) return;
                        const text = number();
                        this.type('say', text);
                        const [form] = this.tags((props) => props['aria-label'] === 'Say your day');
                        this.submit(form);
                        this.typing = null;
                        if (random.chance(0.5)) await this.answerAll();
                        this.trace.push(`  ${text}`);
                    },
                    true,
                ],
                [
                    5,
                    'answer where a number goes',
                    () => {
                        if (!this.hasOpenNumber() && this.openIn(this.keptCost()).length === 0) return;
                        const places =
                            /^(In the drawer now|GCash|Paid out.*|The (next )?cost.*|Something else|It is no money|Say it again)$/;
                        const label = random.pick(this.labels().filter((one) => places.test(one)));
                        if (!label) return;
                        this.trace.push(`  "${label}"`);
                        this.press(label);
                        if (/^(In the drawer now|GCash|Paid out)/.test(label)) this.changes('day.close');
                    },
                    true,
                ],
                [
                    5,
                    'type how much a number is, and answer where it goes',
                    () => {
                        const fields = this.openFields();
                        if (fields.length === 0) return;
                        const id = (random.chance(0.7) ? fields[0] : random.pick(fields)).id as string;
                        const value = number();
                        this.trace.push(`  ${id} = "${value}"`);
                        this.mounted.enter(id);
                        this.mounted.change(id, value);
                        this.typedFor.set(id, value);
                        this.typing = { id, value };
                        const label = this.labels().find((one) =>
                            /^(In the drawer now|GCash|Paid out|The (next )?cost)/.test(one),
                        );
                        if (!label || random.chance(0.4)) return;
                        this.trace.push(`  "${label}"`);
                        this.typing = null;
                        this.press(label);
                        if (!label.startsWith('The ')) this.changes('day.close');
                    },
                    true,
                ],
                [
                    4,
                    'give up the words',
                    () => {
                        if (!this.pending.some(({ words }) => words)) return;
                        if (this.labels().includes('Fill the boxes yourself.')) this.press('Fill the boxes yourself.');
                    },
                    true,
                ],
            );
        const [, name, go, isPress = false] = random.pick(
            ways.flatMap((way) => Array<(typeof ways)[0]>(way[0]).fill(way)),
        );
        this.trace.push(name);
        if (isPress) {
            this.isFocusOwed = true;
            this.typing = null;
        }
        this.isPressing = isPress;
        await go();
        await this.settle();
        this.isPressing = false;
        this.check(isPress);
        if (this.pending.length === 0) this.isFocusOwed = false;
    }

    private check(isPress: boolean) {
        const fail = (words: string) => this.broken.push(words);
        const evening = this.evening();
        const day = this.shownDay();
        if (!day) this.checkWithoutEvening();

        for (const text of this.unsaved) {
            if (this.isHere(text) || this.settled.has(text)) continue;
            const { texts, order } = this.leaving ?? { texts: new Set<string>(), order: 0 };
            if (!texts.has(text) || (order !== -2 && this.arrivedAfter <= order)) fail(`I1: ${text} is gone`);
            this.unsaved.delete(text);
        }

        const address = dayIn(page.url);
        const isOfEvening = (name: string) => /day\.(close|fix|rest):shop-1(@[\d-]+)?:card-/.test(name);
        const isOfAddress = (name: string) => name.includes(`shop-1${address ? `@${address}` : ''}:card-`);
        const isOut = this.pending.some(({ knock }) => knock?.save && knock.action.startsWith('day.'));
        const locked = [...this.phone].filter(
            ([name, card]) => isOfEvening(name) && isOfAddress(name) && (JSON.parse(card) as KeptCard).isLocked,
        );
        if (locked.length > 0 && !isOut) {
            if (!evening.includes('Save again')) fail('I2: a locked card is not drawn');
            const isTriedAgain = locked.every(([, card]) => {
                const { key } = JSON.parse(card) as { key: string };
                return (this.tries.get(key) ?? 0) > 1;
            });
            if (isTriedAgain && !/Leave (this one|it)/.test(evening)) fail('I2: a locked card has no way out');
        }

        const all = (this.heard.get(day) ?? []).toSorted((one, other) => other.order - one.order);
        const newest = [all[0], all.find(({ isSure }) => isSure)].filter((heard) => heard !== undefined);
        const isUndoing =
            evening.includes('Press Undo again') || this.pending.some(({ knock }) => knock?.action === 'undo');
        const says = (words: string, ...states: Heard['state'][]) => {
            if (newest.length > 0 && !newest.some(({ state }) => states.includes(state)))
                fail(`I3: "${words}" of ${day}, and the newest answer says ${newest[0]?.state}`);
        };
        const hasBoxes = this.hasBoxes();
        const hasFix = this.hasFix();
        // A card waits for the answer of its own press.
        const isHeld =
            evening.includes('Save again') || ((hasBoxes || hasFix) && (isOut || evening.includes('One moment…')));
        if (!isUndoing && !isHeld) {
            if (evening.includes('Saved at')) {
                says('Saved at', 'saved');
                const sold = /Sold(₱[\d,]+?)(?=[^\d,])/.exec(evening)?.[1];
                const ofNewest = newest.map(({ receipt }) => this.soldOf(receipt));
                if (newest.length > 0 && !ofNewest.includes(sold ?? ''))
                    fail(`I3: sold ${sold}, and the newest is ${ofNewest.join(' or ')}`);
                const invoice = /One invoice for all small sales of [^:]+: (₱[\d,]+)\./.exec(evening)?.[1];
                if (invoice && invoice !== sold) fail(`I3: the invoice says ${invoice}, and sold is ${sold}`);
            }
            if (/is saved already\. Nothing was changed\./.test(evening) && hasBoxes) says('saved already', 'saved');
            else if (hasBoxes && all.some(({ isSure }) => isSure)) says('the boxes', 'open', 'rest', 'not saved');
            if (evening.includes('is not saved any more')) says('not saved any more', 'open', 'rest', 'not saved');
            else if (hasFix) {
                says('the fix', 'saved');
                // The note is there exactly while the newest answer names another save than the one under the boxes.
                const under = this.keptHere('day.fix')?.under?.receipt_id;
                const isOther = newest.length > 0 && newest.every(({ receipt }) => receipt !== under);
                const hasNote = evening.includes('was changed. Load it again.');
                if (under && isOther && !hasNote)
                    fail('I14: the day was changed under the fix, and the card does not say it');
                if (under && hasNote && newest.length > 0 && !newest.some(({ receipt }) => receipt !== under))
                    fail('I14: the card says that the day was changed, and it was not');
            }
            if (/2027Closed/.test(evening)) says('Closed', 'rest', 'not saved');
            if (evening.includes('Not closed yet')) says('Not closed yet', 'open', 'not saved');
            this.checkSentence(evening);
            const isSavedByAny = this.toldSaved.has(day);
            if (!isSavedByAny && /Saved at|is saved already\. Nothing was changed\./.test(evening))
                fail('I13: no answer said that the day is saved');
            if (!isSavedByAny && hasBoxes && this.isUnsavedHere() && !evening.includes('Save'))
                fail('I13: numbers without a Save, and no answer said that the day is saved');
            this.checkSave(evening, [all, all.filter(({ isSure }) => isSure)].map(stateOf));
        }

        this.shownDays.add(day);
        const ofAddress = address ?? '';
        const known = new Set([
            ...this.shownDays,
            ...this.todays,
            ofAddress,
            this.nextDay,
            this.world.today,
            ...this.heard.keys(),
        ]);
        for (const sent of this.sentDays) if (!known.has(sent)) fail(`I4: asked for ${sent} on ${day}`);

        if (hasFix && this.isFixOver && !this.isAnyKeptFix()) fail('I16: a fix that is over opened again by itself');
        if (this.shownDay() && page.url.includes('#fix')) fail('I16: the mark is still in the address');
        if (this.wasFix && !hasFix) this.isFixOver = true;
        this.wasFix = hasFix;
        for (const words of brokenIds(this.mounted)) fail(`I17: ${words}`);

        if (this.focused.length > 0 && !isPress && !this.isFocusOwed) fail(`I6: the focus went to ${this.focused[0]}`);

        if (this.tags(({ id }) => id === 'say').length > 0 && this.hasBoxes())
            fail('I20: the box for the words is beside the boxes');
        // The words of another tab, and those that wait behind a card that was left, have a box of their own.
        const isSaid = this.keptHere('day.close')?.words !== undefined || this.valueOf('say') !== '';
        const isOfDay = (taken: Map<string, string>) => taken.get(address ?? '') === day;
        if (isOfDay(this.byHand[0]) && this.hasForm('Say your day') && !isSaid)
            fail('I24: the box for the words came without "Say it"');
        if (this.says && this.hasBoxes()) {
            const isAnyInBoxes = this.inputs().some(
                ({ id, value }) => !['amount', 'what'].includes(id as string) && value,
            );
            if (isAnyInBoxes) this.held[0].set(address ?? '', day);
            else if (!isSaid && !isHeld && !isOfDay(this.byHand[0]) && !isOfDay(this.held[0]))
                fail('I24: the day began with the boxes, and not with the box for the words');
        }
        const isKept = (text: string) =>
            [this.tabs[0], this.phone].some((kept) => [...kept.values()].some((card) => card.includes(`"${text}"`)));
        if ([...this.unsaved].some(isKept) && !isAnythingUnsaved('1'))
            fail('I26: a sign-out would not ask about what is kept and not saved');
        if (this.hasOpenNumber() && evening.includes('Sold')) fail('I19: a sum without a number of the words');
        const { words, blanks } = this.keptHere('day.close') ?? {};
        if (words && blanks) this.keptWords.set(blanks.day as string, words.text);

        this.checkOpenNumbers();

        if (this.costAt > this.pageAskedAt) fail('I3: the page did not ask for the day after a cost');
        if (this.typing) {
            const { id, value } = this.typing;
            const field = this.inputs().find((props) => props.id === id);
            if (field?.value !== value) fail(`I9: "${value}" is not in ${id} any more`);
            else if (!this.mounted.hasFocus(id)) fail(`I9: the focus left ${id}`);
        }
        if (this.broken.length > 0) throw new Error(this.broken.join('\n'));
    }

    /** Each number that waits has a place, and only what was typed for that number. */
    private checkOpenNumbers() {
        const open = [...this.openIn(this.keptHere('day.close')), ...this.openIn(this.keptCost())];
        for (const { id, value } of this.openFields()) {
            const own = open.find((one) => one.id === id);
            if (!own) this.broken.push(`I22: ${id as string} is no number that waits`);
            const isOwn = ['', own?.amounts.length === 1 && own.amounts[0], this.typedFor.get(id as string)].includes(
                value as string,
            );
            if (!isOwn) this.broken.push(`I22: ${value as string} was typed for another number than ${id as string}`);
        }
        const buttonsIn = (node: unknown): string[] => {
            if (Array.isArray(node)) return node.flatMap(buttonsIn);
            if (!node || typeof node !== 'object' || !('props' in node)) return [];
            const { props } = node as { props: Record<string, unknown> };
            const isPlace = 'onClick' in props && props['aria-pressed'] === undefined;
            return isPlace ? [props.children as string] : buttonsIn(props.children);
        };
        for (const { children } of this.tags((props) => props.role === 'group' && 'aria-labelledby' in props)) {
            if (!buttonsIn(children).includes('It is no money')) continue;
            if (!buttonsIn(children).some((name) => !['It is no money', 'Something else'].includes(name)))
                this.broken.push('I23: a number of the words can only be thrown away');
        }
    }

    /** Whether a fix that changes something waits for its turn. */
    private isAnyKeptFix(): boolean {
        const kept = this.keptHere('day.fix');
        const isLocked = [...this.phone.keys()].some((name) => name.includes('day.fix'));
        return isLocked || (kept !== null && holds(kept.blanks));
    }

    /** The sentence on the card in front is the one of the newest answer to it. */
    private checkSentence(evening: string) {
        const titles = { 'day.rest': 'We were closed', 'day.close': 'Close the day', 'day.fix': 'Fix the day' };
        const inFront = Object.entries(titles).find(([, title]) => this.hasForm(title))?.[0];
        if (!inFront) return;
        const newest = this.newestSaid.get(inFront);
        for (const why of this.whys)
            if (evening.includes(why) && newest?.why !== why)
                this.broken.push(`I12: "${why}", and the newest answer is ${newest?.answer}`);
        if (evening.includes('Something is missing.') && newest?.answer !== 'needs_blank')
            this.broken.push(`I12: something is missing, and the newest answer is ${newest?.answer}`);
        if (evening.includes('kept. Press again.') && newest?.answer !== 'none')
            this.broken.push(`I12: no answer yet, and the newest answer is ${newest?.answer}`);
    }

    /** No Save that the door has to refuse, for the state that the page knows. */
    private checkSave(evening: string, states: Array<Evening['state'] | undefined>) {
        const isKnown = (state: Evening['state']) => states.every((known) => known === state);
        const isOnce = this.keptHere('day.rest')?.blanks.how_often !== 'every_week';
        const isRest = this.tags((props) => props['aria-label'] === 'We were closed' && 'onSubmit' in props).length > 0;
        if (!/Save(?!d| again| the cost below)/.test(evening)) return;
        if (this.hasFix()) {
            if (isKnown('open') || isKnown('rest')) this.broken.push('I10: a Save of a fix on a day that is not saved');
            return;
        }
        if (isKnown('saved')) this.broken.push('I10: a Save on a saved day');
        if (isKnown('rest') && isRest && isOnce) this.broken.push('I10: a rest day is offered on a rest day');
    }

    /** Only an address whose day the door does not take is without one, and only when nothing is kept for it. */
    private checkWithoutEvening() {
        const day = dayIn(page.url);
        if (!day || this.world.takes(day)) this.broken.push('The page has no evening');
        const kept = ['day.close', 'day.fix', 'day.rest'].map((action) => this.keptHere(action));
        if (kept.some((card) => card && isWorthKeeping(card))) this.broken.push('A kept evening is not drawn');
    }

    /** Whether the card of a cost holds nothing, and waits for no answer. */
    private isCostFree(): boolean {
        const kept = this.keptCost();
        const isOfToday = this.inputs().every(({ id, value }) => id !== 'day' || value === this.world.today);
        const isIdle = !this.pending.some(({ knock }) => knock?.action === 'cost.save' && knock.save);
        const isEmpty = ['amount', 'what'].every((id) => this.valueOf(id) === '');
        return isIdle && isEmpty && isOfToday && !kept?.isLocked && !kept?.words;
    }

    private async answerAll() {
        for (const request of this.pending.filter(({ visit }) => !visit)) {
            await this.answer(request);
            await this.settle();
        }
        this.cause = undefined;
    }

    private async typeAndSave(
        id: string,
        value: string,
        title: string,
        isFree: (props: Record<string, unknown>) => boolean,
    ) {
        if (this.inputs().some((props) => props.id === id && isFree(props))) this.type(id, value);
        await vi.advanceTimersByTimeAsync(400);
        await this.answerAll();
        const [form] = this.tags((props) => props['aria-label'] === title && 'onSubmit' in props);
        if (form) this.submit(form);
        this.typing = null;
    }

    private soldOf(receipt?: string | null): string {
        const sold = receipt && this.world.receipts.get(receipt)?.sold;
        return sold ? money(sold) : '';
    }

    /** For a walk that fails. */
    state = () => [this.evening(), ...this.tabs[0], ...this.phone].join('\n');

    end() {
        this.pending = [];
        this.mounted.rerender(null as never);
    }
}

async function walk(seed: number, steps: number, changesDays = true, fixes = false, says = false) {
    const one = new Walk(seed, changesDays, fixes, says);
    try {
        await one.start();
        for (let step = 0; step < steps; step++) await one.step();
    } catch (error) {
        throw new Error(`seed ${seed}:\n${(error as Error).message}\n${one.trace.join('\n')}\n${one.state()}`, {
            cause: error,
        });
    }
    one.end();
}

/** VITE_WALK_FROM and VITE_WALK_SEEDS walk other seeds. The number of a walk that fails goes into the rows below. */
const FROM = Number(import.meta.env.VITE_WALK_FROM ?? 1);
const SEEDS = Number(import.meta.env.VITE_WALK_SEEDS ?? 400);
const STEPS = 25;

it.each([
    ['only lines of a list are on the card beside a receipt that is not its save', 1218],
    ['the saved day read that it is open, and the page gets no answer after "Close the day"', 1612],
    ['the saved day reads first that it is a rest day', 697],
    ['"Undo" is pressed while "Go on" waits', 982],
    ['"Go on" gets its day while the page asks for the day before', 90],
    ['the door names a fix that the page does not know', 1877],
    ['"We were closed" under the boxes of a rest day', 770],
    ['a card with numbers on a day that is saved by now', 46],
    ['a pressed "We were closed" for only this day, and a reload on a later day', 673],
    ['a pressed "We were closed" for only this day, and a reload on the same day', 1066],
])('%s (seed %i)', async (_name, seed) => walk(seed, STEPS, false));

it.each([
    ['a press has no answer, and the next look is ready', 119],
    ['numbers on a day whose state the page does not know', 347],
])('%s, while somebody changes the day (seed %i)', async (_name, seed) => walk(seed, STEPS));

it(`${SEEDS} walks of ${STEPS} steps break no rule of the page`, { timeout: 600_000 }, async () => {
    const failures: string[] = [];
    for (let seed = FROM; seed < FROM + SEEDS; seed++) {
        for (const says of [false, true]) {
            await walk(seed, STEPS, true, true, says).catch((error: Error) => failures.push(error.message));
            vi.clearAllTimers();
        }
    }
    expect(
        failures
            .toSorted((one, other) => one.length - other.length)
            .slice(0, 6)
            .join('\n\n'),
    ).toBe('');
});

interface StandingStart {
    id: string;
    blanks: Blanks;
}
const AMOUNTS = ['places.0.amount', 'places.1.amount', 'places.3.amount', 'owed_to_us.0.amount'].map(
    (name) => `shop-1.${name}`,
);
const FIRST_DAY = 'shop-1.first_day';
/** The steps in which nobody types or presses on the card of the first numbers. */
const NOT_ON_THE_CARD = [
    'waits',
    'answer',
    'lost',
    'every answer',
    'seen again',
    'other',
    'another place',
    'a night',
    'reload',
    'the other shop and back',
];
const BANK = { id: 'bank', name: 'BPI', takes_money: true, is_wallet: false };
/** The blanks as the receipt has them: a line without a place or a name is not there. */
const asSaved = (blanks: Blanks): Blanks =>
    Object.fromEntries(
        Object.entries(blanks).map(([name, value]) => [
            name,
            Array.isArray(value) ? value.filter((line) => line.place || line.person || line.amount) : value,
        ]),
    );

/** The card of the first numbers on the page of the shops, for its owner with two shops, with a second person and a network that answers late. */
class StartWalk {
    readonly trace: string[] = [];
    private readonly random: ReturnType<typeof randomOf>;
    private standing: StandingStart | null = null;
    private saves = 0;
    private readonly keys = new Map<string, string>();
    /** What others saved, by its receipt. */
    private readonly ofOthers = new Map<string, string>();
    private places = CARINDERIA.places;
    /** The places in the newest answer of the page, and when that was asked for. */
    private offered = { order: -1, places: CARINDERIA.places };
    private order = 0;
    /** The saves of this person, and those whose numbers stood in the boxes. */
    private readonly known = new Set<string | null>([null]);
    private pending: Array<{ what: string; go: (isLost: boolean) => void }> = [];
    private readonly phone = new Map<string, string>();
    private readonly tab = new Map<string, string>();
    private becomesVisible = () => {};
    private mounted!: Mounted;
    /** Goes up with each card, so that an answer knows whether its card is still there. */
    private cards = 0;
    /** Whether the person typed or pressed on the card since it is there. */
    private isPressedOn = false;
    private readonly begins = Date.now();
    /** A save or an Undo got its answer on the card, and the page has not asked since. */
    private isAskDue = false;
    /** The receipts that each card heard of. The same one again is no news. */
    private readonly heard = new Set<string>();
    /** What the person typed since the card was filled, by its box. */
    private typed = new Map<string, string>();
    private readonly broken: string[] = [];

    constructor(seed: number) {
        this.random = randomOf(seed);
    }

    /** The seconds until the day of the shop ends. */
    private endsIn = () => 86_400 - (Math.floor((Date.now() - this.begins) / 1000) % 86_400);

    private today() {
        const days = Math.floor((Date.now() - this.begins) / 86_400_000);
        return new Date(Date.UTC(2027, 0, 18 + days)).toISOString().slice(0, 10);
    }

    /** This many seconds go by, and every answer arrives in two of them. */
    private async passes(seconds: number) {
        for (let gone = 0; gone < seconds; gone += 2) {
            await vi.advanceTimersByTimeAsync(2_000);
            await this.settle();
            await this.answerAll();
        }
    }

    /** The page stays open until the day of its shop is over, and every answer arrives. */
    private async night() {
        await this.answerAll();
        const before = this.valueOf(FIRST_DAY);
        // A page without an answer asks again after a minute.
        await this.passes(62);
        await vi.advanceTimersByTimeAsync(this.endsIn() * 1000);
        // An answer that was late began its seconds later.
        await this.passes(30);
        const now = this.valueOf(FIRST_DAY);
        if (now === undefined || before === undefined || this.pending.length > 0) return;
        const isKept = [...this.tab.keys(), ...this.phone.keys()].some((name) => name.includes('start.numbers:shop-1'));
        const stands = this.standing ? this.standing.blanks.first_day : this.today();
        if (this.mounted.text().includes('Load again')) return;
        const expected = isKept ? before : stands;
        // Somebody pressed on it, and nothing is on it: it keeps its day, or is filled again.
        if (this.isPressedOn && now === before) return;
        if (now !== expected) this.broken.push(`S10: the first day is ${now}, and not ${expected as string}`);
    }

    private values() {
        const start = {
            shop: 'shop-1',
            shop_today: this.today(),
            receipt: this.standing?.id ?? null,
            blanks: this.standing?.blanks ?? null,
        } as LoadedStart;
        const of = { shop: 'shop-1', name: 'The Carinderia', closes_at: '20:30', open_days: '123456' };
        const shop = { ...of, updated_at: '1' } as LoadedShop;
        const carwash = { id: 'shop-2', name: 'The Carwash' };
        return {
            shops: [shop, { ...shop, shop: carwash.id, name: carwash.name }],
            people: [],
            first: {
                starts: [start, { ...start, shop: carwash.id, receipt: null, blanks: null }],
                shops: [
                    { ...CARINDERIA, places: this.places },
                    { ...CARINDERIA, ...carwash },
                ],
                people: PAGE.people,
            },
        };
    }

    private shown = (blanks: Blanks) => ({
        currency: 'PHP',
        start_now: this.standing && { receipt: this.standing.id },
        lines: [],
        takes_back: [],
        not_known_yet: [],
        seen_hash: `${JSON.stringify(blanks)} over ${this.standing?.id}`,
    });

    private door({ action, repeat_key: key, save, seen_hash: seen, blanks }: Knock): object {
        const before = this.keys.get(key);
        // The owner never saves the shop itself here.
        if (action === 'shop.save')
            return { answer: 'ready', lines: [], seen_hash: 'shop', shop_now: { updated_at: '1' } };
        if (action === 'undo') {
            const isLast = this.standing?.id === blanks.receipt;
            if (!save) return { answer: 'ready', lines: [], seen_hash: 'undo' };
            if (before) return { answer: 'already_done', receipt: this.receipt(before, 'undo') };
            if (!isLast) return { answer: 'refused', why: 'Something newer changed the first numbers.' };
            this.standing = null;
            return { answer: 'done', receipt: this.receipt(this.writes(key), 'undo') };
        }
        if (before) {
            const answer = this.standing?.id === before ? 'already_done' : 'already_taken_back';
            return { answer, receipt: this.receipt(before, action) };
        }
        const shown = this.shown(blanks);
        if (!save) return { answer: 'ready', ...shown };
        if (seen !== shown.seen_hash)
            return { answer: 'question', question: 'look_again', words: 'Look at it again.', ...shown };
        if (!this.known.has(this.standing?.id ?? null))
            this.broken.push(`S1: saved over ${this.standing?.id}, which the person has not seen`);
        this.standing = { id: this.writes(key), blanks: asSaved(blanks) };
        return { answer: 'done', receipt: this.receipt(this.standing.id, action) };
    }

    private writes(key: string): string {
        const id = `start-${++this.saves}`;
        this.keys.set(key, id);
        return id;
    }

    private receipt = (id: string, action: string) => ({
        id,
        action,
        blanks: { shop: 'shop-1', first_day: '2027-01-18' },
        records: [],
        created_at: '2027-01-18T12:41:00Z',
    });

    private arrive(url: string, body?: string): object {
        if (!url.endsWith('/act')) return { day_ends_in: this.endsIn(), ...this.values() };
        return this.door(JSON.parse(body!) as Knock);
    }

    /** The page asks at a random moment, and its answer says what was true when the server read it. */
    private fetch = (url: string, init: RequestInit) =>
        new Promise<Response>((answer, fail) => {
            const said = this.arrive(url, init.body as string | undefined);
            const order = this.order++;
            const card = this.cards;
            if (!url.endsWith('/act')) this.isAskDue = false;
            const go = (isLost: boolean) => {
                if (isLost) return fail(new TypeError('Failed to fetch'));
                const first = (said as { first?: FirstValues }).first;
                const receipt = (said as { receipt?: { id: string } }).receipt?.id;
                const isStart = (said as { receipt?: { action: string } }).receipt?.action === 'start.numbers';
                if (first && order > this.offered.order) this.offered = { order, places: first.shops[0].places };
                if (receipt && isStart) this.known.add(receipt);
                if (receipt && card === this.cards && !this.heard.has(`${card} ${receipt}`)) {
                    this.heard.add(`${card} ${receipt}`);
                    this.isAskDue = true;
                }
                answer(new Response(JSON.stringify(said)));
            };
            const what = url.endsWith('/act') ? (JSON.parse(init.body as string) as Knock).action : 'the page';
            this.pending.push({ what, go });
        });

    async start() {
        startServer();
        vi.stubGlobal(
            'localStorage',
            storageOf(() => this.phone),
        );
        vi.stubGlobal(
            'sessionStorage',
            storageOf(() => this.tab),
        );
        vi.stubGlobal('document', {
            querySelector: () => null,
            cookie: '',
            visibilityState: 'visible',
            addEventListener: (_name: string, listener: () => void) => (this.becomesVisible = listener),
            removeEventListener: () => {},
        });
        vi.stubGlobal('fetch', this.fetch);
        await this.open();
    }

    private async open() {
        this.offered = { order: this.order++, places: this.places };
        this.cards++;
        this.isAskDue = false;
        const props: TodayShopProps = { canSave: true, canStart: true, ...this.values() };
        this.mounted = mount(<TodayShop {...props} />);
        await this.settle();
    }

    private async settle() {
        for (let round = 0; round < 4; round++) {
            this.mounted.text();
            await vi.advanceTimersByTimeAsync(0);
        }
    }

    private valueOf(id: string): string | undefined {
        try {
            return this.mounted.find((props) => props.id === id).value as string;
        } catch {
            return undefined;
        }
    }

    /** The tags of the card of the first numbers, which is under the card of the shop. */
    private tagsOfStart() {
        const tags = tagsOf(this.mounted);
        return tags.slice(tags.findIndex((props) => props['aria-label'] === 'First numbers'));
    }

    /** The owner taps the other shop and comes back. What was typed and taken back stays only while its card is there. */
    private async otherShopAndBack() {
        if (this.valueOf(FIRST_DAY) === undefined) this.typed.clear();
        for (const at of [1, 0]) {
            const shops = tagsOf(this.mounted).filter(({ type, name }) => type === 'radio' && name === 'shop');
            (shops[at].onChange as () => void)();
            this.cards++;
            await this.settle();
            if (this.random.chance(0.5)) await this.answerAll();
        }
        await this.answerAll();
        const drawer = this.valueOf('shop-1.places.0.amount');
        const isKept = [...this.tab.keys(), ...this.phone.keys()].some((name) => name.includes('start.numbers:shop-1'));
        const lines = (this.standing?.blanks.places ?? []) as Line[];
        const stands = lines.find(({ place }) => place === 'drawer')?.amount ?? '';
        if (drawer !== undefined && !isKept && this.pending.length === 0 && drawer !== stands)
            this.broken.push(`S9: the card shows ${drawer}, and ${stands} stands`);
    }

    private hasButton = (label: string) => this.mounted.text().includes(label);

    private type() {
        const id = this.random.pick(AMOUNTS);
        if (this.valueOf(id) === undefined) {
            if (id.includes('places') || !this.hasButton('Who owes you?')) return 'nothing';
            this.mounted.click('Who owes you?');
            return 'a line';
        }
        const field = this.mounted.find((props) => props.id === id);
        const isLocked = this.tagsOfStart().find((props) => 'disabled' in props)!.disabled as boolean;
        if (field.readOnly || isLocked) return 'nothing';
        const value = String(1 + Math.floor(this.random.pick([1, 2, 3, 4, 5]) * 100));
        this.mounted.change(id, value);
        this.typed.set(id, value);
        return `${value} in ${id}`;
    }

    private press(label: string): boolean {
        if (!this.hasButton(label)) return false;
        this.mounted.click(label);
        return true;
    }

    /** The card holds its Undo back while the next card loads. */
    private undo() {
        const isHeldBack = tagsOf(this.mounted).some(({ disabled }) => disabled === true);
        if (this.hasButton('UndoChange') && !isHeldBack) this.press('Undo');
    }

    /** Somebody else saves, changes or takes back the first numbers. */
    private other() {
        if (this.standing && this.random.chance(0.4)) this.standing = null;
        else {
            const id = `start-${++this.saves}`;
            // No other number is like it, so the walk sees whether it was in a box.
            const amount = String(70_000 + this.saves);
            this.ofOthers.set(amount, id);
            this.standing = { id, blanks: { first_day: '2027-01-10', places: [{ place: 'drawer', amount }] } };
        }
        return this.standing?.id ?? 'no start';
    }

    async step() {
        const steps: Record<string, () => unknown> = {
            type: () => this.type(),
            waits: () => vi.advanceTimersByTimeAsync(600),
            save: () => this.save(),
            'save when the sum is there': async () => {
                this.type();
                await vi.advanceTimersByTimeAsync(600);
                await this.answerAll();
                this.save();
                await this.settle();
                await this.answerAll();
            },
            'take back': async () => {
                this.undo();
                await this.settle();
                await this.answerAll();
            },
            answer: () => this.answer(false),
            lost: () => this.answer(true),
            'every answer': () => this.answerAll(),
            undo: () => this.undo(),
            next: () => {
                // The saved card goes, and the boxes hold what stands.
                const isBack = this.hasButton('Taken back');
                if (this.press('Change these numbers') && !isBack) this.typed.clear();
            },
            'load again': () => {
                if (this.press('Load again')) this.typed.clear();
            },
            leave: () => {
                if (this.press('Leave this one') && this.press('Leave it')) this.typed.clear();
            },
            'seen again': () => this.becomesVisible(),
            other: () => this.other(),
            'the other shop and back': () => this.otherShopAndBack(),
            'a night': () => this.night(),
            'another place': () => {
                this.places = this.places === CARINDERIA.places ? [...this.places, BANK] : CARINDERIA.places;
            },
            reload: async () => {
                // The taken back numbers stay only while the page is open.
                if (this.valueOf(FIRST_DAY) === undefined) this.typed.clear();
                this.pending = [];
                this.mounted.rerender(null as never);
                await this.open();
            },
        };
        const often = [
            'type',
            'type',
            'type',
            'waits',
            'waits',
            'save',
            'save',
            'answer',
            'answer',
            'every answer',
            'every answer',
            'save when the sum is there',
            'save when the sum is there',
            'take back',
            'the other shop and back',
            'next',
        ];
        const name = this.random.pick([...often, ...Object.keys(steps)]);
        const said = await steps[name]();
        if (['reload', 'the other shop and back'].includes(name)) this.isPressedOn = false;
        if (!NOT_ON_THE_CARD.includes(name)) this.isPressedOn = true;
        this.trace.push(typeof said === 'string' ? `${name}: ${said}` : name);
        await this.settle();
        this.check();
    }

    private save() {
        if (this.valueOf(FIRST_DAY) === undefined) return;
        const form = this.tagsOfStart().find((props) => 'onSubmit' in props)!;
        (form.onSubmit as (event: object) => void)({ preventDefault: () => {} });
    }

    private async answerAll() {
        for (let round = 0; round < 6 && this.pending.length > 0; round++) {
            this.pending.shift()!.go(false);
            await this.settle();
        }
    }

    private answer(isLost: boolean) {
        if (this.pending.length === 0) return 'nothing';
        const at = Math.floor(this.random.pick([0, 0.3, 0.6, 0.9]) * this.pending.length);
        const [request] = this.pending.splice(at, 1);
        request.go(isLost);
        return request.what;
    }

    private check() {
        const page = this.mounted.text();
        const text = page.slice(page.lastIndexOf('First numbers'));
        for (const words of brokenIds(this.mounted)) this.broken.push(`S7: ${words}`);
        for (const { value } of tagsOf(this.mounted)) {
            const id = this.ofOthers.get(value as string);
            if (id) this.known.add(id);
        }
        const isSavedCard = this.valueOf(FIRST_DAY) === undefined;
        if (isSavedCard && this.isAskDue) this.broken.push('S8: the page did not ask after a save or an Undo');
        if (isSavedCard) {
            if (![...this.known].some(Boolean)) this.broken.push('S2: the card says saved, and no answer said it');
        } else {
            for (const [id, value] of this.typed)
                if (this.valueOf(id) !== value) this.broken.push(`S3: ${value} is not in ${id} any more`);
        }
        const isOut = this.pending.some(({ what }) => what === 'start.numbers');
        const isLocked = [...this.phone.keys()].some((name) => name.includes('start.numbers'));
        const names = this.offered.places.map(({ name }) => name);
        const isFree = !isSavedCard && !isLocked && !isOut;
        if (isFree && !names.every((name) => text.includes(name)))
            this.broken.push('S6: a place of the shop has no box');
        if (isLocked && !isOut && !text.includes('Save again')) this.broken.push('S4: a locked card is not drawn');
        if (text.includes('Load again') && /Save(?!d)/.test(text)) this.broken.push('S5: a Save beside "Load again"');
        if (this.broken.length > 0) throw new Error(this.broken.join('\n'));
    }

    state = () => [this.mounted.text(), ...this.tab, ...this.phone].join('\n');

    end() {
        this.pending = [];
        this.mounted.rerender(null as never);
    }
}

it(`${SEEDS} walks over the first numbers lose no number and save over none`, { timeout: 600_000 }, async () => {
    const failures: string[] = [];
    for (let seed = FROM; seed < FROM + SEEDS; seed++) {
        const one = new StartWalk(seed);
        await one.start();
        try {
            for (let step = 0; step < STEPS; step++) await one.step();
        } catch (error) {
            failures.push(`seed ${seed}:\n${(error as Error).message}\n${one.trace.join('\n')}\n${one.state()}`);
        }
        one.end();
        vi.clearAllTimers();
    }
    const shortest = failures.toSorted((one, other) => one.length - other.length).slice(0, 4);
    expect(shortest.join('\n\n')).toBe('');
});
