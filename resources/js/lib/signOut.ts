import { router } from '@inertiajs/react';
import { cardsOf } from '@/lib/act';
import { phoneStorage } from '@/lib/phoneStorage';

/**
 * Decided: signing out takes the cards of this person off the phone first, locked ones too, because a phone can be
 * shared. The price is that a cost that was saved without an answer and is typed again meets "another one?".
 */
export function signOut(userId: string | undefined) {
    phoneStorage.removeAll(cardsOf(userId));
    router.post('/logout');
}
