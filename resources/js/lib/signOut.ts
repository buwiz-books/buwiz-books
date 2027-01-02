import { router } from '@inertiajs/react';
import { cardsOf } from '@/lib/act';
import { leaveThisPhone } from '@/lib/knock';
import { markSignOut } from '@/lib/mayKeep';
import { phoneStorage, tabStorage } from '@/lib/phoneStorage';

let isRunning = false;

/**
 * Decided: the press itself takes the cards, whether or not the server then signs the person out, because on a shared
 * phone nothing may bring them back. The price: after a sign-out that fails, the person is still signed in without the
 * kept cards, a locked one too, and a cost that is typed again meets "another one?".
 *
 * Decided: this phone gives its push address back, and the sign-out names it, so that the server takes it off the list in
 * the same request. The price is up to 3 seconds for a phone that does not answer, and a phone that signs out without
 * internet stays on the list until its service says that the address is gone.
 */
export function signOut(userId: string | undefined) {
    if (isRunning) return;
    isRunning = true;
    const cards = cardsOf(userId);
    phoneStorage.removeAll(cards);
    tabStorage.removeAll(cards);
    markSignOut(userId);
    void leaveThisPhone().then((phone) =>
        router.post('/logout', phone ? { phone } : undefined, {
            onFinish: () => {
                // A late tap on the page writes the card of this tab again.
                tabStorage.removeAll(cards);
                isRunning = false;
            },
        }),
    );
}
