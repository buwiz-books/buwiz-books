import { router } from '@inertiajs/react';

export const NO_INTERNET = 'No internet · Walang internet';

/**
 * Answers a tap that finds no internet. Where the service worker runs, a link loads its page in full and gets the page
 * "No internet". Anything else stays on its page, which keeps what someone typed, and shows the message.
 */
export function watchForNoInternet(showMessage: (text: string) => void): () => void {
    let tapped: { id: string; method: string; url: URL } | null = null;

    const stops = [
        router.on('start', ({ detail: { visit } }) => {
            // A page refreshes itself in the background without a tap.
            if (!visit.async && !visit.prefetch) tapped = visit;
        }),
        router.on('finish', ({ detail: { visit } }) => {
            if (visit.id === tapped?.id) tapped = null;
        }),
        router.on('networkError', ({ detail: { error } }) => {
            // The event also carries any other error of a visit, and a refresh can fail while a save is still running.
            if (!tapped || failedAddress(error) !== withoutHash(tapped.url)) return;
            const { method, url } = tapped;
            const isOtherPage = method === 'get' && url.pathname !== window.location.pathname;
            if (isOtherPage && navigator.serviceWorker?.controller) window.location.assign(url.href);
            else showMessage(NO_INTERNET);
            return false;
        }),
    ];
    return () => stops.forEach((stop) => stop());
}

/** The address of a request that got no answer. Inertia names such an error, and its React package has no class for it. */
function failedAddress(error: Error & { url?: string }): string | undefined {
    return error.name === 'HttpNetworkError' ? error.url : undefined;
}

/** The address as the request sends it. */
function withoutHash(url: URL): string {
    const address = new URL(url);
    address.hash = '';
    return address.href;
}
