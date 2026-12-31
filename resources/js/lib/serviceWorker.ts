/** Shows the page "No internet" when a page can't load. Books also works in a browser that refuses it. */
export function registerServiceWorker() {
    if (typeof navigator === 'undefined' || !('serviceWorker' in navigator)) return;
    navigator.serviceWorker.register('/sw.js').catch(() => {});
}
