export function getCsrfHeaders(): Record<string, string> {
    if (typeof document === 'undefined') return {};
    const meta = document.querySelector<HTMLMetaElement>('meta[name="csrf-token"]')?.content;
    if (meta) return { 'X-CSRF-TOKEN': meta };
    const match = document.cookie.match(/(?:^|;\s*)XSRF-TOKEN=([^;]+)/);
    if (match?.[1]) return { 'X-XSRF-TOKEN': decodeURIComponent(match[1]) };
    return {};
}

/** The person that the page was made for. The server answers 401 when somebody else is signed in by now. */
export function getPersonHeader(userId: string | undefined): Record<string, string> {
    return userId ? { 'X-Books-Person': userId } : {};
}

export function getJsonHeaders(): Record<string, string> {
    return {
        ...getCsrfHeaders(),
        'Content-Type': 'application/json',
        Accept: 'application/json',
    };
}
