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

function visitWithoutInternet(method: string, path: string, background = {}) {
    const visit = { method, url: new URL(path, 'https://books.test'), async: false, prefetch: false, ...background };
    listeners.get('start')?.({ detail: { visit } });
    const answer = listeners.get('networkError')?.({ detail: { error: new Error('Failed to fetch') } });
    listeners.get('finish')?.({ detail: { visit } });
    return answer;
}

beforeEach(() => {
    vi.stubGlobal('window', { location: { pathname: '/account', assign } });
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
