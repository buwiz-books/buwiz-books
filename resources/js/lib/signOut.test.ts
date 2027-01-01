import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { VisitOptions } from '@inertiajs/core';
import { signOut } from './signOut';

const post = vi.hoisted(() => vi.fn<(url: string, data: undefined, options: Callbacks) => void>());
vi.mock('@inertiajs/react', () => ({ router: { post }, usePage: () => ({}) }));

type Callbacks = Required<Pick<VisitOptions, 'onHttpException' | 'onNetworkError' | 'onCancel' | 'onFinish'>>;

const locked = JSON.stringify({ isLocked: true });
const INDEX = 'books.act.1:1:carinderia:cost.save';
const mine = {
    [INDEX]: '["card-a","card-b"]',
    [`${INDEX}:card-a`]: locked,
    [`${INDEX}:card-b`]: '{}',
    'books.act.1:1:carwash:shop.save': '["card-c"]',
    'books.act.1:1:carwash:shop.save:card-c': '{}',
};
const others = {
    'books.act.1:12:carinderia:cost.save': '["card-d"]',
    'books.act.1:12:carinderia:cost.save:card-d': locked,
    theme: '"dark"',
};

let phone: Record<string, string>;

beforeEach(() => {
    post.mockReset();
    phone = { ...mine, ...others };
    const methods = {
        getItem: (name: string) => phone[name] ?? null,
        setItem: (name: string, value: string) => void (phone[name] = value),
        removeItem: (name: string) => void delete phone[name],
    };
    for (const [name, value] of Object.entries(methods)) Object.defineProperty(phone, name, { value });
    vi.stubGlobal('localStorage', phone);
});

afterEach(() => vi.unstubAllGlobals());

/** Presses Sign out, and gives what Inertia calls with the answer. */
function press(): Callbacks {
    signOut('1');
    expect(post.mock.lastCall?.[0]).toBe('/logout');
    return post.mock.lastCall![2];
}

type End = (calls: Callbacks) => unknown;
const noInternet = Object.assign(new Error('No answer'), { name: 'HttpNetworkError' });
const answers = (status: number) => ({ status, data: '', headers: {} });

it.each<[string, End, 'gone' | 'there']>([
    ['it succeeds', () => {}, 'gone'],
    ['it succeeds, and the next page does not load', (calls) => calls.onNetworkError(new Error('No chunk')), 'gone'],
    ['no internet', (calls) => calls.onNetworkError(noInternet), 'there'],
    ['a failure of the server', (calls) => calls.onHttpException(answers(500)), 'there'],
    ['another visit cancels it', (calls) => calls.onCancel(), 'there'],
])('the cards of this person after the request to sign out: %s', (_name, end, cards) => {
    const calls = press();
    expect({ ...phone }).toEqual(others);
    end(calls);
    calls.onFinish({} as never);
    expect({ ...phone }).toEqual(cards === 'gone' ? others : { ...mine, ...others });
});

it('a second tap leaves no card behind', () => {
    const first = press();
    const second = press();
    first.onCancel();
    first.onFinish({} as never);
    second.onFinish({} as never);
    expect({ ...phone }).toEqual(others);
});

it('a card that the page kept in the meantime stays', () => {
    const calls = press();
    phone[INDEX] = '["card-b","card-e"]';
    phone[`${INDEX}:card-b`] = locked;
    phone[`${INDEX}:card-e`] = '{}';
    calls.onNetworkError(noInternet);
    expect(phone).toMatchObject({
        [INDEX]: '["card-a","card-b","card-e"]',
        [`${INDEX}:card-a`]: locked,
        [`${INDEX}:card-b`]: locked,
        [`${INDEX}:card-e`]: '{}',
    });
});

it('signs out when the storage is blocked', () => {
    vi.stubGlobal('localStorage', undefined);
    press().onFinish({} as never);
    expect(post).toHaveBeenCalledTimes(1);
});
