import { useEffect, useRef, useState } from 'react';
import { usePage } from '@inertiajs/react';
import { askPage, PAGE_WAIT_MS } from '@/lib/askPage';
import type { AtHand, SharedProps } from '@/types/books';

const NOTHING: AtHand = { waiting: 0, standing: 0 };
const listeners = new Set<() => void>();

/** The door has answered a save, so another question can wait now, or none. */
export function tellSaved() {
    for (const listen of listeners) listen();
}

/**
 * What the page of all businesses has for this person to answer or to forget.
 *
 * Decided: an open page asks again when it opens, after each save and when it is seen again, because a question comes from
 * a save, also from one on another phone. The price is a small request each time, and a failure keeps what is there.
 */
export function useAtHand(): AtHand {
    const { auth, at_hand: given } = usePage<SharedProps>().props;
    const [userId] = useState(auth?.user?.id);
    const [newest, setNewest] = useState({ given, atHand: given });
    const givenNow = useRef(given);
    givenNow.current = given;
    const asked = useRef(0);

    useEffect(() => {
        // A page without a person has nothing to ask.
        if (!givenNow.current) return;
        const ask = async () => {
            const mine = ++asked.current;
            const givenThen = givenNow.current;
            const answer = await askPage('/today/at-hand', userId, PAGE_WAIT_MS);
            if (mine !== asked.current || answer.kind !== 'values') return;
            const { waiting, standing } = answer.values;
            if (typeof waiting === 'number' && typeof standing === 'number')
                setNewest({ given: givenThen, atHand: { waiting, standing } });
        };
        const askWhenSeen = () => {
            if (document.visibilityState === 'visible') void ask();
        };
        const askNow = () => void ask();
        askNow();
        listeners.add(askNow);
        document.addEventListener('visibilitychange', askWhenSeen);
        window.addEventListener('focus', askNow);
        return () => {
            asked.current++;
            listeners.delete(askNow);
            document.removeEventListener('visibilitychange', askWhenSeen);
            window.removeEventListener('focus', askNow);
        };
    }, []);

    // A visit brings a newer number than the answer from before it.
    return (newest.given === given ? newest.atHand : given) ?? NOTHING;
}

/** Whether the person has a reason to open the page of all businesses. */
export const hasAllBusinesses = (businesses: number, { waiting, standing }: AtHand) =>
    businesses > 1 || waiting > 0 || standing > 0;
