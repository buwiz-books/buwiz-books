import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { VisitOptions } from '@inertiajs/core';
import { mount } from '@/components/reconciliations/testMount';
import type { PhoneAddress } from '@/lib/knock';
import { storageOf } from '@/lib/testStorage';
import TodayShow from '@/pages/Today/Show';
import type { Blanks, Receipt } from '@/types/act';
import type { Evening, OfferedShop } from './Boxes';
import { CARINDERIA, PAGE, READY, SOFTWARE, type Mounted } from './testEvening';

const page = vi.hoisted(() => ({
    url: '',
    /** How often the person wanted knocks on this phone. */
    knocks: 0,
    /** The address that the phone holds. */
    address: null as PhoneAddress | null,
    visit: (() => {}) as (url: string, options: VisitOptions) => void,
}));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: { visit: (url: string, options: VisitOptions) => page.visit(url, options) },
    usePage: () => ({
        url: page.url,
        props: {
            locale: 'en',
            auth: { user: { id: '1' } },
            workspace: { slug: 'carinderia', functional_currency: 'PHP', timezone: 'Asia/Manila' },
        },
    }),
}));
vi.mock('@/lib/knock', async (original) => ({
    ...(await original<object>()),
    lookAtThisPhone: () => Promise.resolve({ kind: 'can', address: page.address }),
    addThisPhone: () => Promise.resolve({ kind: page.knocks++ % 3 === 0 ? 'failed' : 'added' }),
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

interface Day {
    state: Evening['state'];
    receipt: string | null;
    sold: string | null;
    before: Day | null;
}
const NEVER: Day = { state: 'open', receipt: null, sold: null, before: null };
const dayOn = (date: number) => `2027-01-${String(date).padStart(2, '0')}`;
const dateOf = (day: string) => Number(day.slice(-2));
/** What is counted in the shop: the drawer, or the wallet of a shop without one. */
const numberOn = ({ drawer_now, wallet_in }: Blanks) =>
    (drawer_now as string) || ((wallet_in as Blanks[] | undefined)?.[0]?.amount as string) || '';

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
        readonly shop: OfferedShop,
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

    write(action: string, blanks: Blanks, state: Day['state'] | null, sold: string | null = null): Receipt {
        const id = `receipt-${this.receipts.size + 1}`;
        const ofReceipt = blanks as Receipt['blanks'];
        const receipt = { id, action, blanks: ofReceipt, records: [], created_at: '2027-01-18T12:41:00Z' };
        this.receipts.set(id, { receipt, sold, isBack: false });
        const day = blanks.day as string;
        if (state) this.days.set(day, { state, receipt: id, sold, before: this.of(day) });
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
                if (now.state === 'saved') this.write('day.fix', blanks, 'saved', sold);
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
            const { state, sold, receipt } = this.of(day);
            const isSaved = state === 'saved';
            return {
                answer: 'shown',
                day,
                currency: 'PHP',
                state,
                numbers: isSaved ? { sold, stays_for_tomorrow: null, to_box: null } : null,
                ...(isSaved && { saved_at: '2027-01-18T12:41:00Z', receipt_id: receipt }),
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
        const receipt = this.write(action, blanks, state ?? null, sold);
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
    order: number;
    url: string;
    knock?: Knock;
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

const WEEKDAY = /(?:Mon|Tues|Wednes|Thurs|Fri|Satur|Sun)day, January (\d+), 2027/;
const money = (sold: string) => `₱${Number(sold).toLocaleString('en')}`;
/** Every text that somebody typed in these blanks. */
const textsIn = (value: unknown): string[] =>
    typeof value === 'string'
        ? [value]
        : value && typeof value === 'object'
          ? Object.values(value).flatMap(textsIn)
          : [];

const KNOCK = 'Knock on this phone at closing time.';
const OFFER = { key: 'key', shops: ['shop-1'], marks: ['listed'] };
/** What a phone can hold, and whether it still has to be added. */
const ADDRESSES: [PhoneAddress | null, boolean][] = [
    [null, true],
    [{ mark: 'not listed', key: 'key' }, true],
    [{ mark: 'listed', key: 'an earlier key' }, true],
    [{ mark: 'listed', key: 'key' }, false],
];

/** One person with one phone, two tabs, and everything that can happen around them. */
class Walk {
    readonly trace: string[] = [];
    private readonly random: ReturnType<typeof randomOf>;
    private readonly world: World;
    /** Whether somebody is changing a day just when it is read. It has numbers of its own, so the steps stay the same. */
    private readonly changing: ReturnType<typeof randomOf>;
    /** Whether the person presses "Knock on this phone". It has numbers of its own too. */
    private readonly knocking: ReturnType<typeof randomOf>;
    /** Whether this phone still has to be added. */
    private readonly isPhoneMissing: boolean;
    /** The evening by the newest answer of the page. */
    private evenings: Evening | null = null;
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
    /** The card that this tab keeps while the page shows a locked one of another tab. */
    private waiting = '';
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

    constructor(
        seed: number,
        private readonly changesDays: boolean,
    ) {
        this.random = randomOf(seed);
        this.changing = randomOf(-seed);
        this.knocking = randomOf(seed + 0.5e9);
        [page.address, this.isPhoneMissing] = this.knocking.pick(ADDRESSES);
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
        vi.stubGlobal('window', listens);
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
        const asked = new URLSearchParams(url.split('?')[1]).get('day');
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
        if (this.isFocusOwed) this.focused = [];
        this.isFocusOwed = false;
        this.tries = new Map();
        const name = `day.close:shop-1${asked ? `@${asked}` : ''}:`;
        const isLockedElsewhere = [...this.phone.keys()].some(
            (key) => key.includes(name) && !key.endsWith(this.keptHere('day.close')?.key ?? '-'),
        );
        this.waiting = isLockedElsewhere ? (this.keptHere('day.close')?.key ?? '') : '';
        this.newestPage = -1;
        this.evenings = evening;
        // A kept card looks again for its own day, before the page says which day is shown.
        const ofAddress = `:shop-1${asked ? `@${asked}` : ''}:card-`;
        const lockedHere = [...this.phone].flatMap(([key, card]) =>
            key.includes('day.') && key.includes(ofAddress) ? [(JSON.parse(card) as { blanks: Blanks }).blanks] : [],
        );
        const keptDays = ['day.close', 'day.rest'].flatMap((action) => {
            const kept = this.keptHere(action);
            return kept && (kept.isLocked || holds(kept.blanks)) ? [kept.blanks] : [];
        });
        const pins = [...lockedHere, ...keptDays];
        for (const { day } of pins) this.shownDays.add(day as string);
        this.mounted = mount(
            <TodayShow {...PAGE} shops={[this.world.shop]} today={this.world.today} evening={evening} knock={OFFER} />,
            (element) => void this.focused.push((element.id as string | undefined) ?? 'another element'),
        );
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
        if (knock && ['day.close', 'day.rest', 'day.show'].includes(knock.action)) {
            if (knock.blanks.shop !== 'shop-1') this.broken.push('I4: another shop');
            this.sentDays.push(knock.blanks.day as string);
        }
        if (!knock) {
            this.pageAskedAt = this.order;
            const asked = new URLSearchParams(url.split('?')[1]);
            if (asked.get('shop') !== 'shop-1') this.broken.push(`I4: no shop in ${url}`);
            if (asked.get('day')) this.sentDays.push(asked.get('day')!);
        }
        this.checkWhy(url, knock);
        if (knock) this.newestOf.set(cardOf(knock), this.order);
        if (knock?.action === 'undo') this.newestUndo.set(knock.blanks.receipt as string, this.order);
        return new Promise((resolve, reject) => {
            const mine: Pending = {
                order: this.order++,
                url,
                knock,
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
        request.said = request.knock
            ? this.world.door(request.knock)
            : { ...PAGE, shops: [shop], day_ends_in: 86_400, today, evening: this.eveningOfPage(asked) };
    }

    private lose(request: Pending) {
        this.pending = this.pending.filter((other) => other !== request);
        const { knock, visit } = request;
        this.cause = request;
        if (knock && request.order === this.newestOf.get(knock.action))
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
        } else if ((request.said as { evening: Evening | null }).evening?.state !== 'unknown') {
            this.arrivedAfter = order;
            request.isLate = order < this.newestPage;
            this.newestPage = Math.max(order, this.newestPage);
            const { evening } = request.said as { evening: Evening | null };
            if (!request.isLate) this.evenings = evening;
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
        if (isDone) textsIn(blanks).forEach((text) => this.settled.add(text));
        if (isDone && (save || isSure)) {
            const texts = textsIn(blanks).filter((text) => this.unsaved.delete(text));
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
        const found: Array<Record<string, unknown>> = [];
        try {
            this.mounted.find((props) => {
                if (fits(props)) found.push(props);
                return false;
            });
        } catch {
            // It looks at every tag and takes none.
        }
        return found;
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

    private hasBoxes = () =>
        this.tags((props) => props['aria-label'] === 'Close the day' && 'onSubmit' in props).length > 0;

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
        const labels = this.tags(isFree)
            .map(({ children }) => wordsOf(children).trim())
            .filter((label) => label !== KNOCK);
        // The saved cost holds its Undo back in a fieldset while the next card is on its way.
        const isHeldBack = this.tags(({ disabled, children }) => disabled === true && Boolean(children)).length > 0;
        return labels.filter((label) => label !== 'Undo' || !isHeldBack);
    }

    private isHere(text: string): boolean {
        const isIn = (kept: Map<string, string>) => [...kept.values()].some((card) => card.includes(`"${text}"`));
        return this.inputs().some(({ value }) => value === text) || [...this.tabs, this.phone].some(isIn);
    }

    /** The cards of the evening on this address, as this tab keeps them. */
    private keptHere(action: string): { key: string; blanks: Blanks; isLocked: boolean } | null {
        const day = new URLSearchParams(page.url.split('?')[1]).get('day');
        const kept = this.tabs[0].get(`books.act.1:1:carinderia:${action}:shop-1${day ? `@${day}` : ''}`);
        return kept ? (JSON.parse(kept) as { key: string; blanks: Blanks; isLocked: boolean }) : null;
    }

    private isUnsavedHere(): boolean {
        const onPage = this.inputs().filter(({ id }) => !['amount', 'what'].includes(id as string));
        const kept = this.keptHere('day.close');
        // "Go on" does not empty a card that waits in the tab.
        const texts = [
            ...onPage.map(({ value }) => value as string),
            ...(kept?.key === this.waiting ? [] : textsIn(kept?.blanks)),
        ];
        return (
            texts.some((text) => this.unsaved.has(text)) || this.keptHere('day.rest')?.blanks.how_often === 'every_week'
        );
    }

    private type(id: string, value: string) {
        const was = this.inputs().find((props) => props.id === id)?.value as string;
        this.mounted.enter(id);
        this.mounted.change(id, value);
        const now = this.inputs().find((props) => props.id === id)?.value as string;
        for (const request of this.pending) request.isOvertaken = true;
        // Without its last number the card goes, when the day is closed on another phone.
        if ((now ?? '') !== value || was === value) return;
        this.changes(id === 'amount' ? 'cost.save' : 'day.close');
        // Without its last number the card can go.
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
        const asks = label.startsWith('Go on to') || isNote || isChoiceNote;
        const goesTo = /^Go on to January (\d+)/.exec(label)?.[1];
        if (goesTo) this.nextDay = `2027-01-${goesTo}`;
        const isUnsaved = this.isUnsavedHere();
        if (label === 'Leave them' || (label === 'Leave it' && !this.mounted.text().includes('It may be saved.'))) {
            this.leaving = { texts: new Set(this.unsaved), order: this.order - 1 };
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
            !readOnly && /^(drawer_now|amount|paid_out\.\d+\.(what|amount)|wallet-gcash)$/.test(id as string);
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
                        /^(Leave them|Leave it|Keep|Save again|Leave this one|Load again|Go on to .*|Undo|Close the day)$/;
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
                1,
                'the other tab',
                () => {
                    this.tabs.reverse();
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
        if (this.mounted.text().includes(KNOCK) && this.knocking.chance(0.2)) {
            this.trace.push(`  "${KNOCK}"`);
            this.typing = null;
            const before = this.order;
            this.mounted.click(KNOCK);
            await this.settle();
            if (this.order !== before) this.broken.push('I14: the knock asked the page or the door');
        }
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

        const address = new URLSearchParams(page.url.split('?')[1]).get('day');
        const isOfEvening = (name: string) => /day\.(close|rest):shop-1(@[\d-]+)?:card-/.test(name);
        const isOfAddress = (name: string) => name.includes(`shop-1${address ? `@${address}` : ''}:card-`);
        const isOut = this.pending.some(({ knock }) => knock?.save && knock.action.startsWith('day.'));
        const locked = [...this.phone].filter(([name]) => isOfEvening(name) && isOfAddress(name));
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
        // A card waits for the answer of its own press.
        const isHeld = evening.includes('Save again') || (hasBoxes && (isOut || evening.includes('One moment…')));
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

        if (this.focused.length > 0 && !isPress && !this.isFocusOwed) fail(`I6: the focus went to ${this.focused[0]}`);

        if (this.costAt > this.pageAskedAt) fail('I3: the page did not ask for the day after a cost');
        // The knock is offered beside a saved evening to a phone that is not listed, and its answer stays there.
        const isOffered = [KNOCK, 'This phone knocks at closing time.'].some((words) =>
            this.mounted.text().includes(words),
        );
        if (isOffered !== (this.evenings?.state === 'saved' && this.isPhoneMissing))
            fail(`I14: the knock is ${isOffered ? '' : 'not '}there, and the page says ${this.evenings?.state}`);
        if (this.typing) {
            const { id, value } = this.typing;
            const field = this.inputs().find((props) => props.id === id);
            if (field?.value !== value) fail(`I9: "${value}" is not in ${id} any more`);
            else if (!this.mounted.hasFocus(id)) fail(`I9: the focus left ${id}`);
        }
        if (this.broken.length > 0) throw new Error(this.broken.join('\n'));
    }

    /** The sentence on the card in front is the one of the newest answer to it. */
    private checkSentence(evening: string) {
        const isRest = this.tags((props) => props['aria-label'] === 'We were closed' && 'onSubmit' in props).length > 0;
        if (!isRest && !this.hasBoxes()) return;
        const newest = this.newestSaid.get(isRest ? 'day.rest' : 'day.close');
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
        if (!/Save(?!d| again)/.test(evening)) return;
        if (isKnown('saved')) this.broken.push('I10: a Save on a saved day');
        if (isKnown('rest') && isRest && isOnce) this.broken.push('I10: a rest day is offered on a rest day');
    }

    /** Only an address whose day the door does not take is without one, and only when nothing is kept for it. */
    private checkWithoutEvening() {
        const day = new URLSearchParams(page.url.split('?')[1]).get('day');
        if (!day || this.world.takes(day)) this.broken.push('The page has no evening');
        const kept = ['day.close', 'day.rest'].map((action) => this.keptHere(action));
        if (kept.some((card) => card && (card.isLocked || holds(card.blanks))))
            this.broken.push('A kept evening is not drawn');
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

async function walk(seed: number, steps: number, changesDays = true) {
    const one = new Walk(seed, changesDays);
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
        await walk(seed, STEPS).catch((error: Error) => failures.push(error.message));
        vi.clearAllTimers();
    }
    expect(
        failures
            .toSorted((one, other) => one.length - other.length)
            .slice(0, 6)
            .join('\n\n'),
    ).toBe('');
});
