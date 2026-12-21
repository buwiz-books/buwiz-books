/** The server's reason for refusing a save, or `fallback` when it gave none. */
export function saveError(errors: Record<string, string>, fallback: string): string {
    return errors.form ?? Object.values(errors)[0] ?? fallback;
}
