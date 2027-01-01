/** How long the card waits for an open page to get its newest values. */
export const PAGE_WAIT_MS = 5_000;

export type PageAnswer =
    | { kind: 'values'; values: Record<string, unknown> }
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
