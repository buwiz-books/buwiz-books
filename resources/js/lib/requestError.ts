interface ApiErrorPayload {
    error?: string;
    message?: string;
}

export const TOO_MANY_REQUESTS = 'Too many requests. Try again in a minute.';

class RefusedRequest extends Error {}

/** The JSON body of an answer. A refusal is thrown with the server's own reason, a server failure with `fallback`. */
export async function readMachineJson<T extends object>(res: Response, fallback = ''): Promise<T> {
    const payload = (await res.json().catch(() => null)) as (T & ApiErrorPayload) | null;
    if (res.status >= 500) throw new RefusedRequest(fallback);
    if (res.status === 429) throw new RefusedRequest(TOO_MANY_REQUESTS);
    if (!res.ok) throw new RefusedRequest(payload?.message ?? payload?.error ?? fallback);
    return (payload ?? {}) as T;
}

/** The server's reason for a refusal, or `fallback` when it gave none or could not be reached. */
export function requestErrorMessage(error: unknown, fallback: string): string {
    return error instanceof RefusedRequest && error.message ? error.message : fallback;
}
