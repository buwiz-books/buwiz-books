import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import { expect, it } from 'vitest';

type Listener = (event: Record<string, unknown>) => void;

/** Runs public/sw.js with a store that remembers every page it is given. */
function startWorker(fetch: (request: { url: string }) => Promise<string>) {
    const listeners: Record<string, Listener> = {};
    const stored = new Map<string, string>();
    const keep = (request: { url: string }) => {
        stored.set(request.url, `stored ${request.url}`);
        return Promise.resolve();
    };
    const store = { add: keep, put: keep };
    const names = new Set(['books-offline-earlier']);
    const caches = {
        open: (name: string) => {
            names.add(name);
            return Promise.resolve(store);
        },
        keys: () => Promise.resolve([...names]),
        delete: (name: string) => Promise.resolve(names.delete(name)),
        match: (url: string) => Promise.resolve(stored.get(url)),
    };
    class Request {
        constructor(readonly url: string) {}
    }
    const knocks: object[] = [];
    /** The windows of the app. `url` is the address that a window began with, as a browser gives it. */
    const pages: Array<{ url: string; shows: string; isMoving: boolean }> = [];
    const opened: string[] = [];
    const self = {
        addEventListener: (name: string, listener: Listener) => (listeners[name] = listener),
        skipWaiting: () => Promise.resolve(),
        location: { origin: 'https://books.test' },
        registration: {
            showNotification: (title: string, options: object) => {
                knocks.push({ title, ...options });
                return Promise.resolve();
            },
        },
        clients: {
            claim: () => Promise.resolve(),
            matchAll: () =>
                Promise.resolve(
                    pages.map((page) => ({
                        url: page.url,
                        navigate: (url: string) => {
                            if (!page.isMoving) return Promise.reject(new TypeError('Not controlled'));
                            page.shows = url;
                            return Promise.resolve(null);
                        },
                        focus: () => opened.push(`focus ${page.shows}`),
                    })),
                ),
            openWindow: (url: string) => opened.push(`open ${url}`),
        },
    };
    runInNewContext(readFileSync('public/sw.js', 'utf8'), { self, caches, fetch, Request, URL });

    const start = async (name: string) => {
        let work: unknown;
        listeners[name]({ waitUntil: (promise: unknown) => (work = promise) });
        await work;
    };
    const open = async (url: string, mode = 'navigate') => {
        let answer: unknown;
        listeners.fetch({ request: { url, mode }, respondWith: (promise: unknown) => (answer = promise) });
        return await answer;
    };
    const hear = async (name: string, event: object) => {
        let work: unknown;
        listeners[name]({ ...event, waitUntil: (promise: unknown) => (work = promise) });
        await work;
    };
    return { stored, names, start, open, hear, knocks, pages, opened };
}

it('the_service_worker_keeps_one_page_only', async () => {
    let online = true;
    const worker = startWorker(({ url }) =>
        online ? Promise.resolve(`live ${url}`) : Promise.reject(new Error('No internet')),
    );
    await worker.start('install');
    await worker.start('activate');

    expect(await worker.open('/home')).toBe('live /home');
    expect(await worker.open('/account')).toBe('live /account');
    expect(await worker.open('/w/carinderia/transactions')).toBe('live /w/carinderia/transactions');
    expect(await worker.open('/w/carinderia/transactions', 'cors')).toBeUndefined();
    expect([...worker.stored.keys()]).toEqual(['/offline.html']);

    online = false;
    expect(await worker.open('/w/carinderia/transactions')).toBe('stored /offline.html');
});

it('a changed offline page gets a new store, and the earlier one goes', async () => {
    const content = createHash('sha256').update(readFileSync('public/offline.html')).digest('hex').slice(0, 12);
    const worker = startWorker(({ url }) => Promise.resolve(url));
    await worker.start('install');
    await worker.start('activate');
    expect([...worker.names], 'Put this name in STORE in public/sw.js').toEqual([`books-offline-${content}`]);
});

it('shows each knock, and a press shows its page, whatever the open window shows', async () => {
    const worker = startWorker(({ url }) => Promise.resolve(url));
    const url = '/w/carinderia/today?shop=shop-1&day=2027-01-18';
    const tag = 'day.close:shop-1:2027-01-18:evening';
    const knock = { title: 'The Carinderia', body: 'How was the day?', url, tag };
    await worker.hear('push', { data: { json: () => knock } });
    // A knock without a text still shows something.
    await worker.hear('push', { data: null });
    expect(worker.knocks).toEqual([
        { title: knock.title, body: knock.body, icon: '/icons/icon-192.png', tag, data: { url } },
        { title: 'Books', body: '', icon: '/icons/icon-192.png', tag: '/today', data: { url: '/today' } },
    ]);
    const press = { notification: { close: () => {}, data: { url } } };
    const asked = `https://books.test${url}`;
    await worker.hear('notificationclick', press);
    expect(worker.opened).toEqual([`open ${asked}`]);

    // It began with the day that the knock asks for, and the person went on to another page.
    worker.pages.push({ url: asked, shows: 'https://books.test/account', isMoving: true });
    await worker.hear('notificationclick', press);
    expect(worker.opened.at(-1)).toBe(`focus ${asked}`);

    // The worker may not move a window that it does not control.
    worker.pages.splice(0, 1, { url: asked, shows: 'https://books.test/account', isMoving: false });
    await worker.hear('notificationclick', press);
    expect(worker.opened).toEqual([`open ${asked}`, `focus ${asked}`, `open ${asked}`]);
});
