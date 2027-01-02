import { router } from '@inertiajs/react';
import { phoneStorage } from '@/lib/phoneStorage';
import type { SharedProps } from '@/types/books';

/** Who the server last showed this tab as signed in, and when the page was asked for. Only in memory. */
let shown: { userId: string; at: number } | null = null;

const signOutOf = (userId: string | undefined) => `books.signed_out.1:${userId}`;

export function markSignOut(userId: string | undefined) {
    phoneStorage.set(signOutOf(userId), { at: Date.now() });
}

export function shownAt(userId: string | undefined): number {
    return shown && shown.userId === userId ? shown.at : 0;
}

/**
 * Decided: a tab writes cards to the phone only if the server showed it this person after their last Sign out here,
 * because another tab, or a late tap, would bring them back. The price is that the lock of an older tab ends with it.
 */
export function mayKeep(userId: string | undefined, shownAt: number): boolean {
    const signOut = phoneStorage.get<{ at: number }>(signOutOf(userId));
    // The clock of the phone was set back since then, and the time of that Sign out says nothing any more.
    const isLater = signOut !== null && signOut.at > Date.now();
    return !signOut || isLater || shownAt > signOut.at;
}

/**
 * Writes what a page that opens later finds: on the phone a card, words or a cost that waits, and in the tab such a cost.
 *
 * Decided: no other function writes to the phone for a person, because a Sign out in another tab can come before the answer
 * to a save. The price is that a cost that waits goes with that Sign out.
 */
export function keepFor(userId: string | undefined, storage: typeof phoneStorage, name: string, card: object): boolean {
    return mayKeep(userId, shownAt(userId)) && storage.set(name, card);
}

/** The time is the one of the request: an answer that was on its way during the Sign out is older than it. */
export function watchWhoIsShown(): () => void {
    const started = new Map<string, number>();
    const show = ({ props }: { props: object }, at: number) => {
        const user = (props as Partial<SharedProps>).auth?.user;
        shown = user ? { userId: user.id, at } : null;
    };

    const stopFirst = router.on('navigate', ({ detail: { page } }) => {
        stopFirst();
        const [navigation] = performance.getEntriesByType('navigation') as PerformanceNavigationTiming[];
        // The history of the browser gives back a page that the server did not show now.
        if (navigation?.type !== 'back_forward') show(page, performance.timeOrigin);
    });
    const stops = [
        stopFirst,
        router.on('start', ({ detail: { visit } }) => {
            // A part of a page does not say again who is signed in.
            if (visit.only.length === 0 && visit.except.length === 0) started.set(visit.id, Date.now());
        }),
        router.on('success', ({ detail: { page, visitId } }) => {
            const at = started.get(visitId ?? '');
            if (at !== undefined) show(page, at);
        }),
        router.on('finish', ({ detail: { visit } }) => void started.delete(visit.id)),
    ];
    return () => stops.forEach((stop) => stop());
}
