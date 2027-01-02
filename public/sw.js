// Keeps one page only: "No internet". A page of the books can hold amounts, so none is ever stored.
// The name ends with the start of the SHA-256 of offline.html, so a phone fetches a changed page again.
const STORE = 'books-offline-5b06b661fe4f';
const OFFLINE_PAGE = '/offline.html';

self.addEventListener('install', (event) => {
    event.waitUntil(
        caches
            .open(STORE)
            .then((store) => store.add(new Request(OFFLINE_PAGE, { cache: 'reload' })))
            .then(() => self.skipWaiting()),
    );
});

self.addEventListener('activate', (event) => {
    event.waitUntil(
        caches
            .keys()
            .then((names) => Promise.all(names.filter((name) => name !== STORE).map((name) => caches.delete(name))))
            .then(() => self.clients.claim()),
    );
});

self.addEventListener('fetch', (event) => {
    if (event.request.mode !== 'navigate') return;
    event.respondWith(fetch(event.request).catch(() => caches.match(OFFLINE_PAGE)));
});
