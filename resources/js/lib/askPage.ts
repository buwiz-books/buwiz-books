import { useEffect, useRef, useState } from 'react';
import { usePage } from '@inertiajs/react';
import { workspacePath, type SharedProps } from '@/types/books';

/** How long the card waits for an open page to get its newest values. */
export const PAGE_WAIT_MS = 5_000;

export type PageAnswer<Values = Record<string, unknown>> =
    | { kind: 'values'; values: Values }
    /** No answer, or one that is not from the page. */
    | { kind: 'none' }
    | { kind: 'signed_out' };

/**
 * Asks the address of an open page for its newest values.
 *
 * Decided: it is a plain request, because a visit to a page without a session would leave the card. The price is that
 * the values stay the old ones until the server answers.
 */
export async function askPage(url: string): Promise<PageAnswer> {
    try {
        const response = await fetch(url, {
            headers: { Accept: 'application/json' },
            // The browser would show a kept answer as the page.
            cache: 'no-store',
            redirect: 'error',
            signal: AbortSignal.timeout(PAGE_WAIT_MS),
        });
        if (isSignedOut(response)) return { kind: 'signed_out' };
        const values = (await response.json()) as Record<string, unknown> | null;
        return response.ok && values ? { kind: 'values', values } : { kind: 'none' };
    } catch {
        return { kind: 'none' };
    }
}

/** A token of the page that is gone means that its session is gone too. */
export function isSignedOut({ status, headers }: Response): boolean {
    return status === 401 || (status === 403 && headers.get('X-CSRF-Error') === 'token-mismatch');
}

/**
 * What a page of cards shows, asked again when it opens and when it is seen again.
 *
 * Decided: the page does not trust what the history of the browser gives back, because a save came after it. The price
 * is one more request for each time that it opens, and a failure keeps what is there.
 */
export function useNewest<Values extends object>(
    path: string,
    given: Values,
    isWhole: (values: Partial<Values>) => boolean,
) {
    const { workspace } = usePage<SharedProps>().props;
    const [newest, setNewest] = useState(given);
    const asked = useRef(0);
    const shown = useRef(0);

    const ask = async (): Promise<PageAnswer<Values>> => {
        const mine = ++asked.current;
        const answer = await askPage(workspacePath(workspace?.slug ?? '', path));
        if (answer.kind !== 'values') return answer;
        if (!isWhole(answer.values as Partial<Values>)) return { kind: 'none' };
        const values = answer.values as Values;
        // An answer that was overtaken by a later one is older than what the page shows.
        if (mine > shown.current) {
            shown.current = mine;
            setNewest(values);
        }
        return { kind: 'values', values };
    };

    useEffect(() => {
        void ask();
        const askWhenSeen = () => {
            if (document.visibilityState === 'visible') void ask();
        };
        document.addEventListener('visibilitychange', askWhenSeen);
        return () => document.removeEventListener('visibilitychange', askWhenSeen);
    }, []);

    return { newest, ask };
}
