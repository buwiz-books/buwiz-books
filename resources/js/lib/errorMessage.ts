/** The server's reason for refusing a request, or `fallback` when the body has none to show. */
export function extractErrorMessage(raw: string, fallback: string): string {
    const trimmed = raw.trim();
    if (!trimmed) return fallback;
    try {
        const parsed = JSON.parse(trimmed) as { message?: unknown; error?: unknown } | null;
        if (typeof parsed?.message === 'string' && parsed.message.trim()) return parsed.message.trim();
        if (typeof parsed?.error === 'string' && parsed.error.trim()) return parsed.error.trim();
        return fallback;
    } catch {
        // Plain-text response body
    }
    if (trimmed.startsWith('<')) return fallback;
    return trimmed;
}
