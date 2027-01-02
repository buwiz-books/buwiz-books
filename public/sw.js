// Keeps one page only: "No internet". A page of the books can hold amounts, so none is ever stored.
// The name ends with the start of the SHA-256 of offline.html, so a phone fetches a changed page again.
const STORE = 'books-offline-18bc20b04a87';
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

// A phone takes the right to knock back when a knock shows nothing, so every one shows something.
self.addEventListener('push', (event) => {
    const { title = 'Books', body = '', url = '/today', tag = url } = event.data?.json() ?? {};
    event.waitUntil(
        self.registration.showNotification(title, {
            body,
            icon: '/icons/icon-192.png',
            // The same knock twice is one on the phone.
            tag,
            data: { url },
        }),
    );
});

self.addEventListener('notificationclick', (event) => {
    event.notification.close();
    const url = new URL(event.notification.data.url, self.location.origin).href;
    event.waitUntil(
        self.clients.matchAll({ type: 'window' }).then(([page]) => {
            const open = () => self.clients.openWindow(url);
            // The address of a window is the one that it began with, so nobody knows here which page it shows.
            return page ? page.navigate(url).then((moved) => (moved ?? page).focus(), open) : open();
        }),
    );
});
