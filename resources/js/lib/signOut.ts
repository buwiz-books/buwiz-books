import { router } from '@inertiajs/react';
import { cardsOf } from '@/lib/act';
import { phoneStorage } from '@/lib/phoneStorage';

/**
 * Decided: the cards of this person leave the phone before the request, and come back when it fails, because a page that
 * is closed in between must not leave them on a shared phone. The price is that closing it then loses a locked card.
 */
export function signOut(userId: string | undefined) {
    const start = cardsOf(userId);
    const cards = takeOff(start);
    let isFailed = false;
    const fail = () => {
        isFailed = true;
        putBack(cards);
    };
    router.post('/logout', undefined, {
        onHttpException: fail,
        // Any other error of a visit comes after the answer, so the person is signed out.
        onNetworkError: (error) => {
            if (error.name === 'HttpNetworkError') fail();
        },
        onCancel: fail,
        // A second tap cancels the first request, which puts the cards back.
        onFinish: () => {
            if (!isFailed) takeOff(start);
        },
    });
}

function takeOff(start: string): Array<[name: string, kept: object]> {
    return phoneStorage.names(start).flatMap((name) => {
        const kept = phoneStorage.get<object>(name);
        phoneStorage.remove(name);
        return kept ? [[name, kept]] : [];
    });
}

/** What the page kept in the meantime is newer, and an index lists both. */
function putBack(cards: Array<[name: string, kept: object]>) {
    for (const [name, kept] of cards) {
        const now = phoneStorage.get<object>(name);
        if (Array.isArray(kept)) phoneStorage.set(name, [...new Set([...kept, ...((now as string[] | null) ?? [])])]);
        else if (!now) phoneStorage.set(name, kept);
    }
}
