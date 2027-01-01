import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { VisitOptions } from '@inertiajs/core';
import { mount } from '@/components/reconciliations/testMount';
import { storageOf } from '@/lib/testStorage';
import TodayShow from '@/pages/Today/Show';
import type { Blanks, Receipt } from '@/types/act';
import type { Evening } from './Boxes';
import { PAGE, READY, type Mounted } from './testEvening';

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
    days = new Map<string, Day>();
    receipts = new Map<string, { receipt: Receipt; sold: string | null; isBack: boolean }>();
    private keys = new Map<string, { what: string; receipt: string }>();

    of = (day: string) => this.days.get(day) ?? NEVER;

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
        if (action === 'day.show') {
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
        } else {
            if (now.state === 'saved') {
                const { receipt } = this.receipts.get(now.receipt!)!;
                return { answer: 'refused', why: `${day} is saved already. Nothing was changed.`, receipt };
            }
            if (day > this.today) return { answer: 'refused', why: 'This day is after today.' };
        }
        if (action === 'day.close') {
            const at = (blanks.paid_out as Blanks[]).findIndex(({ what, amount }) => Boolean(what) !== Boolean(amount));
            if (!blanks.drawer_now) return needs('drawer_now');
            if (at !== -1) {
                const blank = (blanks.paid_out as Blanks[])[at].what ? 'amount' : 'what';
                const why = 'Fill this in.';
                const list = { name: 'paid_out', why: `Line ${at + 1}, ${blank}: ${why}` };
                return { answer: 'needs_blank', blanks: [{ ...list, lines: [{ line: at + 1, blank, why }] }] };
            }
        }
        const sold = (blanks.drawer_now as string | undefined) ?? null;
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

const needs = (name: string): Said => ({ answer: 'needs_blank', blanks: [{ name, why: 'Fill this in.' }] });

/** A request that has no answer on the page yet. */
interface Pending {
    order: number;
    url: string;
    knock?: Knock;
    visit?: VisitOptions;
    /** What the server said, once the request was there. */
    said?: unknown;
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
    private readonly world = new World();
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
    private isFocusOwed = false;
    private shownDays = new Set<string>();
    private sentDays: string[] = [];
    /** Where the person goes on to. */
    private nextDay = '';
    /** Saves of the evening without an answer since the page opened, by key. */
    private tries = new Map<string, number>();

    constructor(seed: number) {
        this.random = randomOf(seed);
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
        vi.stubGlobal('document', { querySelector: () => null, cookie: '', visibilityState: 'visible', ...listens });
        vi.stubGlobal('window', listens);
        vi.stubGlobal('fetch', (url: string, init: RequestInit) => this.fetch(url, init));
        page.visit = (url, visit) => {
            this.pending.push({
                order: this.order++,
                url,
                visit,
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
        const evening = this.world.evening(asked ?? undefined);
        this.heard = new Map();
        this.tell(evening.day, { order: -1, state: evening.state, receipt: evening.receipt_id, isSure: true });
        this.saved = null;
        if (this.isFocusOwed) this.focused = [];
        this.isFocusOwed = false;
        this.tries = new Map();
        // A kept card looks again for its own day, before the page says which day is shown.
        for (const action of ['day.close', 'day.rest']) {
            const kept = this.keptHere(action);
            if (kept) this.shownDays.add(kept.blanks.day as string);
        }
        this.mounted = mount(
            <TodayShow {...PAGE} today={this.world.today} evening={evening} />,
            (element) => void this.focused.push((element.id as string | undefined) ?? 'another element'),
        );
        await this.settle();
    }

    private async settle() {
        for (let round = 0; round < 6; round++) {
            this.mounted.text();
            await vi.advanceTimersByTimeAsync(0);
        }
    }

    private tell(day: string, heard: Heard) {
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
            const asked = new URLSearchParams(url.split('?')[1]);
            if (asked.get('shop') !== 'shop-1') this.broken.push(`I4: no shop in ${url}`);
            if (asked.get('day')) this.sentDays.push(asked.get('day')!);
        }
        if (knock?.action === 'undo') this.newestUndo.set(knock.blanks.receipt as string, this.order);
        return new Promise((resolve, reject) => {
            const mine: Pending = { order: this.order++, url, knock, isOvertaken: false, resolve, reject };
            this.pending.push(mine);
            init.signal?.addEventListener('abort', () => {
                if (!this.pending.includes(mine)) return;
                // The server can still get it.
                if (this.random.chance(0.5)) this.process(mine);
                this.lose(mine);
            });
        });
    }

    private process(request: Pending) {
        if (request.said !== undefined) return;
        const asked = new URLSearchParams(request.url.split('?')[1]).get('day') ?? undefined;
        const { today } = this.world;
        request.said = request.knock
            ? this.world.door(request.knock)
            : { ...PAGE, day_ends_in: 86_400, today, evening: this.world.evening(asked) };
    }

    private lose(request: Pending) {
        this.pending = this.pending.filter((other) => other !== request);
        const { knock, visit } = request;
        if (knock?.save) this.tries.set(knock.repeat_key, (this.tries.get(knock.repeat_key) ?? 0) + 1);
        if (!visit) return request.reject(new TypeError('Failed to fetch'));
        visit.onNetworkError?.(new Error('offline'));
        visit.onFinish?.({} as never);
    }

    private async answer(request: Pending) {
        this.process(request);
        this.pending = this.pending.filter((other) => other !== request);
        const { knock, visit, order, isOvertaken } = request;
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
        if (knock) this.hear(knock, request.said as Said, order, !isOvertaken);
        else {
            this.arrivedAfter = order;
            const { evening } = request.said as { evening: Evening };
            this.tell(evening.day, { order, state: evening.state, receipt: evening.receipt_id, isSure: true });
        }
        request.resolve(new Response(JSON.stringify(request.said)));
    }

    private hear({ action, blanks, save }: Knock, said: Said, order: number, isSure: boolean) {
        const isDone = said.answer === 'done' || said.answer === 'already_done';
        if (action === 'undo') {
            // The button waits only for the newest answer.
            if (!isDone || this.newestUndo.get(blanks.receipt as string) !== order) return;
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
        if (action === 'cost.save') return;
        const day = blanks.day as string;
        if (action === 'day.show') {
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
        const cost = this.tags(({ 'aria-label': label }) => label === 'Add a cost').length > 0;
        return cost ? text.slice(0, text.indexOf('How much?')) : text.slice(0, text.lastIndexOf('Add a cost'));
    }

    private shownDay(): string {
        const found = WEEKDAY.exec(this.mounted.text());
        if (!found) throw new Error('The card names no day');
        return `2027-01-${found[1].padStart(2, '0')}`;
    }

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
        return this.tags(isFree).map(({ children }) => wordsOf(children).trim());
    }

    private isHere(text: string): boolean {
        const isIn = (kept: Map<string, string>) => [...kept.values()].some((card) => card.includes(`"${text}"`));
        return this.inputs().some(({ value }) => value === text) || [...this.tabs, this.phone].some(isIn);
    }

    /** The cards of the evening on this address, as this tab keeps them. */
    private keptHere(action: string): { blanks: Blanks; isLocked: boolean } | null {
        const day = new URLSearchParams(page.url.split('?')[1]).get('day');
        const kept = this.tabs[0].get(`books.act.1:1:carinderia:${action}:shop-1${day ? `@${day}` : ''}`);
        return kept ? (JSON.parse(kept) as { blanks: Blanks; isLocked: boolean }) : null;
    }

    private isUnsavedHere(): boolean {
        const onPage = this.inputs().filter(({ id }) => !['amount', 'what'].includes(id as string));
        const texts = [...onPage.map(({ value }) => value as string), ...textsIn(this.keptHere('day.close')?.blanks)];
        return (
            texts.some((text) => this.unsaved.has(text)) || this.keptHere('day.rest')?.blanks.how_often === 'every_week'
        );
    }

    private type(id: string, value: string) {
        const was = this.inputs().find((props) => props.id === id)?.value as string;
        this.mounted.change(id, value);
        const now = this.inputs().find((props) => props.id === id)?.value as string;
        for (const request of this.pending) request.isOvertaken = true;
        // Without its last number the card goes, when the day is closed on another phone.
        if ((now ?? '') !== value || was === value) return;
        this.unsaved.delete(was);
        if (value) this.unsaved.add(value);
    }

    private press(label: string) {
        const isNote = label === 'Load again' && this.evening().includes('In the drawer now');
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
        (form.onSubmit as (event: object) => void)({ preventDefault: () => {} });
    }

    async step() {
        const { random, world } = this;
        this.shownDays = new Set([this.shownDay()]);
        this.sentDays = [];
        this.focused = [];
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
                    const drawer = this.inputs().find((props) => props.id === 'drawer_now' && isFree(props));
                    if (drawer) this.type('drawer_now', number());
                    await vi.advanceTimersByTimeAsync(400);
                    for (const request of this.pending.filter(({ visit }) => !visit)) {
                        await this.answer(request);
                        await this.settle();
                    }
                    const [form] = this.tags((props) => props['aria-label'] === 'Close the day' && 'onSubmit' in props);
                    if (form) this.submit(form);
                },
                true,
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
                    if (chip) this.mounted.change('how_often-every_week', '');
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
                    const day = random.pick([this.shownDay(), world.today]);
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
        if (isPress) this.isFocusOwed = true;
        await go();
        await this.settle();
        this.check(isPress);
        if (this.pending.length === 0) this.isFocusOwed = false;
    }

    private check(isPress: boolean) {
        const fail = (words: string) => this.broken.push(words);
        const evening = this.evening();
        const day = this.shownDay();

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
        const hasBoxes = evening.includes('In the drawer now');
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
        }

        this.shownDays.add(day);
        const known = new Set([...this.shownDays, this.nextDay, this.world.today, ...this.heard.keys()]);
        for (const sent of this.sentDays) if (!known.has(sent)) fail(`I4: asked for ${sent} on ${day}`);

        if (this.focused.length > 0 && !isPress && !this.isFocusOwed) fail(`I6: the focus went to ${this.focused[0]}`);
        if (this.broken.length > 0) throw new Error(this.broken.join('\n'));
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

async function walk(seed: number, steps: number) {
    const one = new Walk(seed);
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
    ['only lines of a list are on the card beside a receipt that is not its save', 2699],
    ['the saved day read that it is open, and the page gets no answer after "Close the day"', 219],
    ['the saved day reads first that it is a rest day', 1890],
    ['"Undo" is pressed while "Go on" waits', 1996],
])('%s (seed %i)', async (_name, seed) => walk(seed, STEPS));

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
