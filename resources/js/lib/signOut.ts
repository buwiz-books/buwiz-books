import { router } from '@inertiajs/react';
import { cardsOf } from '@/lib/act';
import { phoneStorage } from '@/lib/phoneStorage';

/**
 * Decided: the cards of this person come back only when the sign-out got no answer at all, because privacy on a shared
 * phone comes first. The price is that an answer with an error loses a locked card, and a saved cost that is typed again
 * meets "another one?".
 */
export function signOut(userId: string | undefined) {
    const start = cardsOf(userId);
    // Before the request, because the page can be closed in between.
    const cards = takeOff(start);
    let isAnswered = true;
    const noAnswer = () => {
        isAnswered = false;
        putBack(cards);
    };
    router.post('/logout', undefined, {
        // Every other error of a visit comes after the answer.
        onNetworkError: (error) => {
            if (error.name === 'HttpNetworkError') noAnswer();
        },
        onCancel: noAnswer,
        // A second tap cancels the first request, which puts the cards back.
        onFinish: () => {
            if (isAnswered) takeOff(start);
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
