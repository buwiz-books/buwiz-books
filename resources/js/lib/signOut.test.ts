import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { VisitOptions } from '@inertiajs/core';
import { signOut } from './signOut';
import { storageOf } from './testStorage';

const post = vi.hoisted(() => vi.fn<(url: string, data: object | undefined, options: VisitOptions) => void>());
vi.mock('@inertiajs/react', () => ({ router: { post }, usePage: () => ({}) }));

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

/** The phone gives its address back first. */
const theRequest = () => vi.advanceTimersByTimeAsync(0);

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
])('the press takes the cards of this person off the phone and the tab for good: %s', async (_name, how) => {
    signOut('1');
    expect({ ...phone }).toEqual(left);
    expect([...tab.keys()]).toEqual(['books.act.1:12:carinderia:cost.save']);
    await theRequest();
    expect(post.mock.lastCall?.slice(0, 2)).toEqual(['/logout', undefined]);
    finish(how);
    expect({ ...phone }).toEqual(left);
});

it('a second tap does nothing while a sign-out is running', async () => {
    signOut('1');
    signOut('1');
    await theRequest();
    signOut('1');
    await theRequest();
    expect(post).toHaveBeenCalledTimes(1);
    finish();
    signOut('1');
    await theRequest();
    expect(post).toHaveBeenCalledTimes(2);
    finish();
});

it('signs out when the storage is blocked', async () => {
    vi.stubGlobal('localStorage', undefined);
    signOut('1');
    await theRequest();
    expect(post).toHaveBeenCalledTimes(1);
    finish();
});

const ADDRESS = 'https://fcm.googleapis.com/fcm/send/jen-android';
const held = (unsubscribe: () => Promise<boolean>) => ({ endpoint: ADDRESS, unsubscribe });

it.each([
    ['gives its address back', held(() => Promise.resolve(true)), 0, { phone: ADDRESS }],
    ['has no internet', held(() => Promise.reject(new Error('No internet'))), 0, { phone: ADDRESS }],
    ['does not answer', held(() => new Promise(() => {})), 3_000, { phone: ADDRESS }],
    ['gets no knocks', null, 0, undefined],
])('names the phone that leaves the list: a phone that %s', async (_name, subscription, waits, named) => {
    const unsubscribe = subscription && vi.spyOn(subscription, 'unsubscribe');
    const pushManager = { getSubscription: () => Promise.resolve(subscription) };
    vi.stubGlobal('navigator', { serviceWorker: { getRegistration: () => Promise.resolve({ pushManager }) } });
    signOut('1');
    if (waits) {
        await vi.advanceTimersByTimeAsync(waits - 1);
        expect(post).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(1);
    }
    await theRequest();
    expect(post.mock.lastCall?.slice(0, 2)).toEqual(['/logout', named]);
    if (unsubscribe) expect(unsubscribe).toHaveBeenCalledTimes(1);
    finish();
});
