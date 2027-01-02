import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { addressOfThisPhone } from './knock';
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
let becomesVisible: () => void;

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
    becomesVisible = () => {};
    vi.stubGlobal('document', {
        visibilityState: 'visible',
        cookie: '',
        querySelector: () => null,
        addEventListener: (_name: string, listener: () => void) => (becomesVisible = listener),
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

it('a tab that is looked at again knows the address that another tab got', async () => {
    await opens('1');
    held = 'address-2';
    becomesVisible();
    await new Promise((end) => setTimeout(end, 0));
    expect(addressOfThisPhone()).toBe('address-2');
});

/** One lock for all tabs, as browsers have it. */
function locksOfTheBrowser() {
    let last: Promise<unknown> = Promise.resolve();
    return {
        request: (_name: string, work: () => Promise<unknown>) => {
            const mine = last.then(work);
            last = mine.catch(() => {});
            return mine;
        },
    };
}

/** The table "Two tabs at the same moment" of section 14 in `docs/plans/blueprint/steps/step-1.md`. */
it.each([
    ['another tab opens while this one adds', 'adds', 'opens', ['address-new', { 'address-new': '1' }]],
    ['this tab adds while another one opens', 'opens', 'adds', ['address-new', { 'address-new': '1' }]],
    ['another tab signs out while this one adds', 'adds', 'leaves', [null, { 'address-new': '1' }]],
    ['this tab adds again right after a Sign out', 'leaves', 'adds', ['address-new', { 'address-new': '1' }]],
    ['another tab opens while this one removes', 'removes', 'opens', [null, {}]],
] as const)('%s', async (_name, first, second, [holds, listed]) => {
    lists = {};
    const wait = () => new Promise((end) => setTimeout(end, 1));
    const pushManager = {
        getSubscription: () => Promise.resolve(held && subscription(held)),
        subscribe: async () => {
            held = 'address-new';
            await wait();
            return { toJSON: () => ({ endpoint: held, keys: {} }) };
        },
    };
    const worker = Promise.resolve({ pushManager });
    vi.stubGlobal('Notification', { requestPermission: () => Promise.resolve('granted') });
    vi.stubGlobal('navigator', {
        userAgent: 'Android',
        locks: locksOfTheBrowser(),
        serviceWorker: { ready: worker, getRegistration: () => worker },
    });
    vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
        const { address } = (init.body ? JSON.parse(init.body as string) : {}) as { address: string };
        await wait();
        if (url === '/account/phones/this') return new Response(JSON.stringify({ is_mine: lists[address] === '1' }));
        if (init.method === 'DELETE') lists = {};
        else lists[address] = '1';
        return new Response('{}', { status: init.method === 'DELETE' ? 200 : 201 });
    });
    if (first === 'removes') lists = { 'address-1': '1' };
    /** Each tab has modules of its own. */
    const act = async (what: 'adds' | 'opens' | 'leaves' | 'removes') => {
        vi.resetModules();
        const [knock, { checkThisPhone }] = [await import('./knock'), await import('./thisPhone')];
        switch (what) {
            case 'adds':
                return () => knock.addThisPhone('AQID', '1');
            case 'opens':
                return () => checkThisPhone('1');
            case 'leaves':
                return () => knock.leaveThisPhone();
            case 'removes':
                return async () => knock.removePhone('phone-1', await knock.markOf('address-1'), '1');
        }
    };
    const [one, other] = [await act(first), await act(second)];
    const isDone = one();
    // The first one is in the middle of its work.
    if (first !== 'leaves') await wait();
    await Promise.all([isDone, other()]);
    expect([held, lists]).toEqual([holds, listed]);
});

it('without locks the tab keeps the order itself, and work that never ends holds the next one up only for a while', async () => {
    vi.useFakeTimers();
    const { alone } = await import('./knock');
    const done: string[] = [];
    const never = alone(() => new Promise(() => {})).catch(() => done.push('cut off'));
    const next = alone(() => Promise.resolve(done.push('next')));
    await vi.advanceTimersByTimeAsync(44_999);
    expect(done).toEqual([]);
    await vi.advanceTimersByTimeAsync(1);
    await Promise.all([never, next]);
    expect(done.toSorted()).toEqual(['cut off', 'next']);
    vi.useRealTimers();
});
