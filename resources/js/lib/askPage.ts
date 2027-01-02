import { useEffect, useRef, useState } from 'react';
import { usePage } from '@inertiajs/react';
import { getPersonHeader } from '@/lib/csrf';
import { workspacePath, type SharedProps } from '@/types/books';

/** How long a person waits who can not go on without the answer. A later answer counts as none. */
export const WAIT_MS = 30_000;
/** The order in which the page and its cards asked, because the answer to the newest question knows the newest. */
let turns = 0;
export const nextTurn = () => ++turns;
/** How long the page waits when it can go on with what it has. */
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
export async function askPage(url: string, userId: string | undefined, waitMs: number): Promise<PageAnswer> {
    try {
        const response = await fetch(url, {
            headers: { Accept: 'application/json', ...getPersonHeader(userId) },
            // The browser would show a kept answer as the page.
            cache: 'no-store',
            redirect: 'error',
            signal: AbortSignal.timeout(waitMs),
        });
        if (isSignedOut(response)) return { kind: 'signed_out' };
        const values = (await response.json()) as Record<string, unknown> | null;
        return response.ok && values ? { kind: 'values', values } : { kind: 'none' };
    } catch {
        return { kind: 'none' };
    }
}

/** The day is over a moment before the page asks. */
const AFTER_THE_DAY_MS = 1_000;

export const DAY_AGAIN_MS = 60_000;

/** A token of the page that is gone means that its session is gone too. */
export function isSignedOut({ status, headers }: Response): boolean {
    return status === 401 || (status === 403 && headers.get('X-CSRF-Error') === 'token-mismatch');
}

/**
 * What a page of cards shows, asked again when it opens, when it is seen again, and when the day of the business ends.
 *
 * Decided: the page does not trust what the history of the browser gives back, because a save came after it. The price
 * is one more request for each time that it opens, and a failure keeps what is there.
 *
 * Decided: the server says in how many seconds the day ends, because the clock and the zone of a phone can be others.
 * The price is one timer for each page that is open, which asks each minute while no answer has the day.
 *
 * `path` names what the page shows now, in the business of the page when it has one. The page asks again as soon as it is
 * another one.
 */
export function useNewest<Values extends object>(
    path: string,
    given: Values,
    isWhole: (values: Partial<Values>) => boolean,
) {
    const { auth, workspace } = usePage<SharedProps>().props;
    const [userId] = useState(auth.user?.id);
    const [newest, setNewest] = useState(given);
    /** The turn of the request that brought `newest`. */
    const [turn, setTurn] = useState(0);
    /** The path of that request. */
    const [answered, setAnswered] = useState('');
    const pathNow = useRef(path);
    pathNow.current = path;
    const lastAsked = useRef<string>(undefined);
    const asked = useRef(0);
    const shown = useRef(0);
    /** The newest request has no answer yet. */
    const isAsking = useRef(false);
    const isOpen = useRef(false);
    const timer = useRef<ReturnType<typeof setTimeout>>(undefined);

    const ask = async (waitMs: number, askedPath = pathNow.current): Promise<PageAnswer<Values>> => {
        const mine = ++asked.current;
        const turnOfThis = nextTurn();
        lastAsked.current = askedPath;
        isAsking.current = true;
        const answer = await askPage(workspace ? workspacePath(workspace.slug, askedPath) : askedPath, userId, waitMs);
        if (mine === asked.current) isAsking.current = false;
        const { day_ends_in: dayEndsIn, ...rest } = answer.kind === 'values' ? answer.values : {};
        const hasDay = typeof dayEndsIn === 'number' && isWhole(rest as Partial<Values>);
        // An answer that was overtaken by a later one is older than what the page shows.
        if (mine > shown.current) {
            clearTimeout(timer.current);
            const wait = hasDay ? dayEndsIn * 1_000 + AFTER_THE_DAY_MS : DAY_AGAIN_MS;
            if (isOpen.current) timer.current = setTimeout(askByItself, wait);
            if (hasDay) {
                shown.current = mine;
                setNewest(rest as Values);
                setTurn(turnOfThis);
                setAnswered(askedPath);
            }
        }
        if (hasDay) return { kind: 'values', values: rest as Values };
        return answer.kind === 'signed_out' ? answer : { kind: 'none' };
    };

    /** Not for a button: its person waits for an answer of its own. */
    const askByItself = () => {
        if (!isAsking.current) void ask(PAGE_WAIT_MS);
    };

    useEffect(() => {
        isOpen.current = true;
        const askWhenSeen = () => {
            if (document.visibilityState === 'visible') askByItself();
        };
        document.addEventListener('visibilitychange', askWhenSeen);
        window.addEventListener('focus', askByItself);
        return () => {
            isOpen.current = false;
            clearTimeout(timer.current);
            document.removeEventListener('visibilitychange', askWhenSeen);
            window.removeEventListener('focus', askByItself);
        };
    }, []);

    useEffect(() => {
        if (lastAsked.current !== path && answered !== path) void ask(PAGE_WAIT_MS);
    }, [path]);

    return { newest, turn, answered, ask };
}
