import { router } from '@inertiajs/react';
import { cardsOf } from '@/lib/act';
import { markSignOut } from '@/lib/mayKeep';
import { phoneStorage } from '@/lib/phoneStorage';

let isRunning = false;

/**
 * Decided: the press itself takes the cards, whether or not the server then signs the person out, because on a shared
 * phone nothing may bring them back. The price: after a sign-out that fails, the person is still signed in without the
 * kept cards, a locked one too, and a cost that is typed again meets "another one?".
 */
export function signOut(userId: string | undefined) {
    if (isRunning) return;
    isRunning = true;
    phoneStorage.removeAll(cardsOf(userId));
    markSignOut(userId);
    router.post('/logout', undefined, { onFinish: () => (isRunning = false) });
}
