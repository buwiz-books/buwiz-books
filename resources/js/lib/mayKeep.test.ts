import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { markSignOut, markSignOutEnd, mayKeep, shownAt, watchWhoIsShown } from './mayKeep';

type Listener = (event: { detail: object }) => void;
const listeners = vi.hoisted(() => new Map<string, (event: { detail: object }) => void>());
vi.mock('@inertiajs/react', () => ({
    router: {
        on: (name: string, listener: Listener) => {
            listeners.set(name, listener);
            return () => listeners.delete(name);
        },
    },
}));

const fire = (name: string, detail: object) => listeners.get(name)?.({ detail });
const pageOf = (id: string | null) => ({ props: { auth: { user: id && { id } } } });
const OPENED = Date.parse('2027-01-18T12:00:00Z');
let phone: Map<string, string>;
let stop: () => void;
let lastId = 0;

/** A visit that is asked for now. Its answer comes with `arrive`. */
function visit(part: { only?: string[]; except?: string[] } = {}) {
    const asked = { id: String(++lastId), only: [], except: [], ...part };
    fire('start', { visit: asked });
    return {
        arrive: (id: string | null) => {
            fire('success', { page: pageOf(id), visitId: asked.id });
            fire('finish', { visit: asked });
        },
    };
}

function open(type = 'navigate') {
    vi.stubGlobal('performance', { timeOrigin: OPENED, getEntriesByType: () => [{ type }] });
    stop = watchWhoIsShown();
    fire('navigate', { page: pageOf('1') });
}

const may = (id = '1') => mayKeep(id, shownAt(id));

beforeEach(() => {
    vi.useFakeTimers({ now: OPENED + 1_000 });
    phone = new Map();
    vi.stubGlobal('localStorage', {
        getItem: (name: string) => phone.get(name) ?? null,
        setItem: (name: string, value: string) => phone.set(name, value),
    });
});

afterEach(() => {
    visit().arrive(null);
    stop();
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

it('a tab keeps cards again only after the server showed it the person after the Sign out', () => {
    open();
    expect(may()).toBe(true);
    const before = visit();
    vi.advanceTimersByTime(1);
    markSignOut('1');
    expect([...phone]).toEqual([['books.signed_out.1:1', JSON.stringify({ at: Date.now() })]]);
    expect(may()).toBe(false);

    vi.advanceTimersByTime(1);
    before.arrive('1');
    expect(may()).toBe(false);
    // A visit that is asked for and answered while the sign-out is on its way.
    visit().arrive('1');
    expect(may()).toBe(false);
    vi.advanceTimersByTime(1);
    markSignOutEnd('1');
    expect(may()).toBe(false);
    vi.advanceTimersByTime(1);
    visit().arrive(null);
    expect(may()).toBe(false);
    visit({ only: ['shops'] }).arrive('1');
    visit({ except: ['shops'] }).arrive('1');
    expect(may()).toBe(false);
    visit().arrive('2');
    expect(may()).toBe(false);
    visit().arrive('1');
    expect(may()).toBe(true);
});

it('a Sign out in the future, from before the clock was set back, is ignored', () => {
    open();
    markSignOutEnd('1');
    expect(may()).toBe(false);
    vi.setSystemTime(Date.now() - 1);
    expect(may()).toBe(true);
});

it('the Sign out of one person is not the one of another', () => {
    open();
    markSignOut('1');
    expect([may('1'), may('2')]).toEqual([false, true]);
    markSignOutEnd('1');
    expect([may('1'), may('2')]).toEqual([false, true]);
});

it.each([
    ['navigate', true],
    ['reload', true],
    ['back_forward', false],
])('a page that opens after the Sign out is from the server, or from the history: %s', (type, isShown) => {
    phone.set('books.signed_out.1:1', JSON.stringify({ at: OPENED - 1 }));
    open(type);
    expect(may()).toBe(isShown);
});
