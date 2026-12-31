import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { NO_INTERNET, watchForNoInternet } from './noInternet';

type Listener = (event: { detail: unknown }) => unknown;

const listeners = vi.hoisted(() => new Map<string, (event: { detail: unknown }) => unknown>());

vi.mock('@inertiajs/react', () => ({
    router: {
        on: (name: string, listener: Listener) => {
            listeners.set(name, listener);
            return () => listeners.delete(name);
        },
    },
}));

const assign = vi.fn();
const showMessage = vi.fn();
let stop: () => void;

let lastId = 0;

/** What Inertia raises when a request gets no answer. */
const networkError = (url: string) => Object.assign(new Error('Network error'), { name: 'HttpNetworkError', url });

function start(method: string, path: string, background = {}) {
    const url = new URL(path, 'https://books.test');
    const visit = { id: String(++lastId), method, url, async: false, prefetch: false, ...background };
    listeners.get('start')?.({ detail: { visit } });
    const address = url.href.split('#')[0];
    return {
        fail: (error: Error = networkError(address)) => listeners.get('networkError')?.({ detail: { error } }),
        finish: () => listeners.get('finish')?.({ detail: { visit } }),
    };
}

function visitWithoutInternet(method: string, path: string, background = {}) {
    const visit = start(method, path, background);
    const answer = visit.fail();
    visit.finish();
    return answer;
}

beforeEach(() => {
    vi.stubGlobal('window', { location: { pathname: '/account', assign } });
    vi.stubGlobal('navigator', { serviceWorker: { controller: {} } });
    stop = watchForNoInternet(showMessage);
});

afterEach(() => {
    stop();
    vi.unstubAllGlobals();
    vi.clearAllMocks();
});

it('loads the page of a link in full, so the service worker answers', () => {
    expect(visitWithoutInternet('get', '/w/carinderia?tab=1')).toBe(false);
    expect(assign).toHaveBeenCalledExactlyOnceWith('https://books.test/w/carinderia?tab=1');
    expect(showMessage).not.toHaveBeenCalled();
});

it.each([
    ['patch', '/account/language'],
    ['post', '/logout'],
    ['get', '/account?search=ice'],
])('stays on the page and shows the message in both languages: %s %s', (method, path) => {
    expect(visitWithoutInternet(method, path)).toBe(false);
    expect(showMessage).toHaveBeenCalledExactlyOnceWith(NO_INTERNET);
    expect(NO_INTERNET).toContain('No internet');
    expect(NO_INTERNET).toContain('Walang internet');
    expect(assign).not.toHaveBeenCalled();
});

it('says nothing when a page refreshes itself', () => {
    visitWithoutInternet('get', '/w/carinderia', { async: true });
    visitWithoutInternet('get', '/w/carinderia', { prefetch: true });
    expect(assign).not.toHaveBeenCalled();
    expect(showMessage).not.toHaveBeenCalled();
});

it('answers a link to a part of a page', () => {
    expect(visitWithoutInternet('get', '/w/carinderia#day')).toBe(false);
    expect(assign).toHaveBeenCalledExactlyOnceWith('https://books.test/w/carinderia#day');
});

it('leaves any other error as it is', () => {
    const visit = start('get', '/w/carinderia');
    const error = Object.assign(new TypeError('The page could not be shown'), {
        url: 'https://books.test/w/carinderia',
    });
    expect(visit.fail(error)).toBeUndefined();
    expect(assign).not.toHaveBeenCalled();
    expect(showMessage).not.toHaveBeenCalled();
});

it('answers only for the request that failed', () => {
    const save = start('patch', '/account/language');
    const refresh = start('get', '/w/carinderia', { async: true });
    expect(refresh.fail()).toBeUndefined();
    refresh.finish();
    expect(showMessage).not.toHaveBeenCalled();

    expect(save.fail()).toBe(false);
    expect(showMessage).toHaveBeenCalledOnce();
});

it.each([
    ['does not control the page yet', { serviceWorker: { controller: null } }],
    ['is not offered by the browser', {}],
])('stays on the page when a service worker %s', (_, browser) => {
    vi.stubGlobal('navigator', browser);
    expect(visitWithoutInternet('get', '/w/carinderia')).toBe(false);
    expect(showMessage).toHaveBeenCalledExactlyOnceWith(NO_INTERNET);
    expect(assign).not.toHaveBeenCalled();
});
