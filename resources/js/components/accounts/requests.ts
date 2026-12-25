import { getJsonHeaders } from '@/lib/csrf';

export async function postJson<T>(url: string, body: unknown, failureMessage: string): Promise<T> {
    const res = await fetch(url, {
        method: 'POST',
        headers: getJsonHeaders(),
        body: JSON.stringify(body),
    });
    if (!res.ok) {
        const payload = (await res.json().catch(() => null)) as { message?: string } | null;
        throw new Error(payload?.message ?? failureMessage);
    }
    return (await res.json()) as T;
}
