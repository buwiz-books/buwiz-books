import { router } from '@inertiajs/react';

export const NO_INTERNET = 'No internet · Walang internet';

/**
 * Answers a tap that finds no internet. A link loads its page in full, so the service worker shows the page
 * "No internet". Anything else stays on its page, which keeps what someone typed, and shows the message.
 */
export function watchForNoInternet(showMessage: (text: string) => void): () => void {
    let tapped: { method: string; url: URL } | null = null;

    const stops = [
        router.on('start', ({ detail: { visit } }) => {
            // A page refreshes itself in the background without a tap.
            if (!visit.async && !visit.prefetch) tapped = visit;
        }),
        router.on('finish', ({ detail: { visit } }) => {
            if (!visit.async && !visit.prefetch) tapped = null;
        }),
        router.on('networkError', () => {
            if (!tapped) return;
            const { method, url } = tapped;
            if (method === 'get' && url.pathname !== window.location.pathname) window.location.assign(url.href);
            else showMessage(NO_INTERNET);
            return false;
        }),
    ];
    return () => stops.forEach((stop) => stop());
}
