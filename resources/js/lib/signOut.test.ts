import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { VisitOptions } from '@inertiajs/core';
import { heldByThisPhone } from './knock';
import { mayKeep } from './mayKeep';
import { signOut } from './signOut';
import { storageOf } from './testStorage';

const post = vi.hoisted(() => vi.fn<(url: string, data: object | undefined, options: VisitOptions) => void>());
/** What Inertia asks before each visit. */
const before = vi.hoisted(() => new Set<(event: { detail: { visit: { async: boolean } } }) => boolean>());
vi.mock('@inertiajs/react', () => ({
    router: {
        post,
        on: (_name: string, asks: (event: { detail: { visit: { async: boolean } } }) => boolean) => {
            before.add(asks);
            return () => before.delete(asks);
        },
    },
    usePage: () => ({}),
}));

const locked = JSON.stringify({ isLocked: true });
const mine = {
    'books.act.1:1:carinderia:cost.save:card-a': locked,
    'books.act.1:1:carinderia:cost.save:card-b': locked,
    'books.act.1:1:carwash:shop.save:card-c': locked,
};
const others = {
    'books.act.1:12:carinderia:cost.save:card-d': locked,
    'books.signed_out.1:12': '{"at":1}',
    theme: '"dark"',
};
const NOW = Date.parse('2027-01-18T12:00:00Z');
const left = { ...others, 'books.signed_out.1:1': `{"at":${NOW}}` };

let phone: Record<string, string>;
let tab: Map<string, string>;

beforeEach(() => {
    post.mockReset();
    phone = { ...mine, ...others };
    Object.defineProperty(phone, 'getItem', { value: (name: string) => phone[name] ?? null });
    Object.defineProperty(phone, 'removeItem', { value: (name: string) => delete phone[name] });
    Object.defineProperty(phone, 'setItem', { value: (name: string, value: string) => (phone[name] = value) });
    vi.useFakeTimers({ now: NOW });
    vi.stubGlobal('localStorage', phone);
    tab = new Map([
        ['books.act.1:1:carinderia:cost.save', '{}'],
        ['books.act.1:12:carinderia:cost.save', '{}'],
    ]);
    vi.stubGlobal(
        'sessionStorage',
        storageOf(() => tab),
    );
});

afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

/** What Inertia calls at the end of the request. */
function finish(how?: (calls: VisitOptions) => unknown) {
    const calls = post.mock.lastCall![2];
    how?.(calls);
    calls.onFinish?.({} as never);
}

it.each<[string, ((calls: VisitOptions) => unknown)?]>([
    ['it succeeds'],
    ['it gets no answer', (calls) => calls.onNetworkError?.(new Error('No answer'))],
    ['it gets an error', (calls) => calls.onHttpException?.({ status: 500, data: '', headers: {} })],
    ['it is cancelled', (calls) => calls.onCancel?.()],
])('the press takes the cards of this person off the phone and the tab for good: %s', (_name, how) => {
    signOut('1');
    expect({ ...phone }).toEqual(left);
    expect([...tab.keys()]).toEqual(['books.act.1:12:carinderia:cost.save']);
    expect(post.mock.lastCall?.slice(0, 2)).toEqual(['/logout', undefined]);
    finish(how);
    expect({ ...phone }).toEqual(left);
});

it('a second tap does nothing while a sign-out is running', () => {
    signOut('1');
    signOut('1');
    expect(post).toHaveBeenCalledTimes(1);
    finish();
    signOut('1');
    expect(post).toHaveBeenCalledTimes(2);
    finish();
});

it('signs out when the storage is blocked', () => {
    vi.stubGlobal('localStorage', undefined);
    signOut('1');
    expect(post).toHaveBeenCalledTimes(1);
    finish();
});

const ADDRESS = 'https://fcm.googleapis.com/fcm/send/jen-android';

/** The table "What a sign-out sends" of section 14 in `docs/plans/blueprint/steps/step-1.md`. */
it.each([
    ['gives its address back', () => Promise.resolve(true), { phone: ADDRESS }],
    ['has no internet', () => Promise.reject(new Error('No internet')), { phone: ADDRESS }],
    ['does not answer', () => new Promise<boolean>(() => {}), { phone: ADDRESS }],
    ['gets no knocks', null, undefined],
])('the request leaves with the tap and names the phone: a phone that %s', async (_name, gives, named) => {
    const unsubscribe = vi.fn(gives ?? undefined);
    const getSubscription = vi.fn(() => Promise.resolve(gives && { endpoint: ADDRESS, unsubscribe }));
    const serviceWorker = { getRegistration: () => Promise.resolve({ pushManager: { getSubscription } }) };
    vi.stubGlobal('navigator', { serviceWorker });
    // The check at the opening of the page saw it.
    await heldByThisPhone();
    getSubscription.mockClear();

    signOut('1');
    // The page can be closed now: nothing was awaited.
    expect(post.mock.lastCall?.slice(0, 2)).toEqual(['/logout', named]);
    expect([getSubscription, unsubscribe].map((asked) => asked.mock.calls.length)).toEqual([0, 0]);
    await vi.advanceTimersByTimeAsync(0);
    expect(unsubscribe).toHaveBeenCalledTimes(gives ? 1 : 0);
    finish();
    // A phone that never answers holds the next one up only for a while.
    await vi.advanceTimersByTimeAsync(45_000);
});

it('nothing is kept, and no other visit begins, until the sign-out is done', () => {
    signOut('1');
    vi.advanceTimersByTime(5);
    // The server showed this page before it handled the sign-out.
    const shownAt = Date.now();
    vi.advanceTimersByTime(5);
    expect([mayKeep('1', shownAt), mayKeep('12', shownAt)]).toEqual([false, true]);
    const begins = (async: boolean) => [...before].every((asks) => asks({ detail: { visit: { async } } }));
    expect([begins(false), begins(true)]).toEqual([false, true]);

    // Another tab was shown the person in that time, and kept a card.
    phone['books.act.1:1:carinderia:cost.save:card-e'] = locked;
    finish();
    expect({ ...phone }).toEqual({ ...left, 'books.signed_out.1:1': `{"at":${NOW + 10}}` });
    expect([mayKeep('1', shownAt), begins(false)]).toEqual([false, true]);
    expect(mayKeep('1', Date.now() + 1)).toBe(true);
});
