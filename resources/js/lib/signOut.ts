import { useSyncExternalStore } from 'react';
import { router } from '@inertiajs/react';
import { cardsOf } from '@/lib/act';
import { addressOfThisPhone, leaveThisPhone } from '@/lib/knock';
import { markSignOut, markSignOutEnd } from '@/lib/mayKeep';
import { phoneStorage, tabStorage } from '@/lib/phoneStorage';

let isRunning = false;
const listeners = new Set<() => void>();

function setRunning(next: boolean) {
    isRunning = next;
    listeners.forEach((tell) => tell());
}

/**
 * Decided: the press itself takes the cards, whether or not the server then signs the person out, because on a shared
 * phone nothing may bring them back. The price: after a sign-out that fails, the person is still signed in without the
 * kept cards, a locked one too, and a cost that is typed again meets "another one?".
 *
 * Decided: the request leaves with the tap and names the address that this tab saw last, because the page can be closed
 * right after it. The price is a dead address on the list when another tab on the screen got one meanwhile.
 *
 * Decided: no other visit begins until the sign-out is done, because it would cancel the request. The price is a link that
 * does nothing in that time.
 */
export function signOut(userId: string | undefined) {
    if (isRunning) return;
    setRunning(true);
    const cards = cardsOf(userId);
    const removeCards = () => {
        phoneStorage.removeAll(cards);
        tabStorage.removeAll(cards);
    };
    removeCards();
    markSignOut(userId);
    const phone = addressOfThisPhone();
    let stopHolding = () => {};
    router.post('/logout', phone ? { phone } : undefined, {
        onFinish: () => {
            stopHolding();
            // A late tap on the page writes the card of this tab again, and so does another tab.
            removeCards();
            markSignOutEnd(userId);
            setRunning(false);
        },
    });
    stopHolding = router.on('before', ({ detail: { visit } }) => visit.async);
    void leaveThisPhone();
}

/** Whether the button says that the sign-out is on its way. */
export function useIsSigningOut(): boolean {
    return useSyncExternalStore(
        (tell) => {
            listeners.add(tell);
            return () => listeners.delete(tell);
        },
        () => isRunning,
        () => false,
    );
}
