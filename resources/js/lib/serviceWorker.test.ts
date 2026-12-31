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
    const self = {
        addEventListener: (name: string, listener: Listener) => (listeners[name] = listener),
        skipWaiting: () => Promise.resolve(),
        clients: { claim: () => Promise.resolve() },
    };
    runInNewContext(readFileSync('public/sw.js', 'utf8'), { self, caches, fetch, Request });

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
    return { stored, names, start, open };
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
