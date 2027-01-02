import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { watchWhoHasThisPhone } from './thisPhone';

type Listener = (event: { detail: object }) => void;
const on = vi.hoisted(() => ({ navigate: (() => {}) as (event: { detail: object }) => void }));
vi.mock('@inertiajs/react', () => ({
    router: {
        on: (_name: string, listener: Listener) => {
            on.navigate = listener;
            return () => {};
        },
    },
}));

/** What the browser holds, and whose list the server has each address on. */
let held: string | null;
let lists: Record<string, string>;
let answer: () => Response | null;
let asked: string[];

const subscription = (endpoint: string) => ({
    endpoint,
    unsubscribe: () => {
        held = null;
        return Promise.resolve(true);
    },
});

beforeEach(() => {
    held = 'address-1';
    lists = { 'address-1': '1' };
    answer = () => null;
    asked = [];
    const pushManager = { getSubscription: () => Promise.resolve(held && subscription(held)) };
    vi.stubGlobal('navigator', { serviceWorker: { getRegistration: () => Promise.resolve({ pushManager }) } });
    vi.stubGlobal('fetch', (url: string, init: RequestInit) => {
        const userId = (init.headers as Record<string, string>)['X-Books-Person'];
        const { address } = JSON.parse(init.body as string) as { address: string };
        asked.push(`${url} ${userId} ${address}`);
        const refused = answer();
        if (refused) return Promise.resolve(refused);
        const isMine = lists[address] === userId;
        if (!isMine) delete lists[address];
        return Promise.resolve(new Response(JSON.stringify({ is_mine: isMine })));
    });
    watchWhoHasThisPhone();
});
afterEach(() => vi.unstubAllGlobals());

async function opens(id: string | null) {
    on.navigate({ detail: { page: { props: { auth: { user: id && { id } } } } } });
    for (let round = 0; round < 20; round++) await Promise.resolve();
    await new Promise((end) => setTimeout(end, 0));
}
const ASKS = '/account/phones/this';

it('a phone stays with its person, who is asked about once for all pages of a tab', async () => {
    await opens('1');
    await opens('1');
    expect(asked).toEqual([`${ASKS} 1 address-1`]);
    expect([held, lists]).toEqual(['address-1', { 'address-1': '1' }]);
});

it.each([
    ['a password link opens a page', ['2']],
    ['the session ended, and the page to sign in came between', ['1', null, '2']],
    ['another tab signed somebody else in', ['1', '2']],
])('another person is signed in without a sign-out: %s', async (_name, people) => {
    for (const person of people) await opens(person);
    expect(asked.at(-1)).toBe(`${ASKS} 2 address-1`);
    expect([held, lists]).toEqual([null, {}]);
    // The person before has no phone here any more.
    await opens('1');
    expect(asked.at(-1)).toBe(`${ASKS} 2 address-1`);
});

it.each([
    ['the page was made for somebody who is not signed in any more', () => new Response('{}', { status: 401 })],
    ['the server fails', () => new Response('{}', { status: 500 })],
    [
        'there is no internet',
        () => {
            throw new TypeError('Failed to fetch');
        },
    ],
])('nothing changes, and the next page asks again: %s', async (_name, fails) => {
    answer = fails;
    await opens('2');
    expect([held, lists]).toEqual(['address-1', { 'address-1': '1' }]);
    answer = () => null;
    await opens('2');
    expect([held, lists]).toEqual([null, {}]);
});

it('an address that a press got meanwhile stays', async () => {
    answer = () => {
        held = 'address-2';
        return null;
    };
    await opens('2');
    expect(held).toBe('address-2');
});

it('a browser without an address asks nothing', async () => {
    held = null;
    await opens('1');
    vi.stubGlobal('navigator', {});
    await opens('2');
    expect(asked).toEqual([]);
});
