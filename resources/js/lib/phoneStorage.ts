/**
 * The storage of the phone, for what may be lost. It can be full, or blocked in a private window: then nothing is kept,
 * and the page goes on with what it has in memory.
 */
export const phoneStorage = {
    get<Kept>(name: string): Kept | null {
        try {
            return JSON.parse(localStorage.getItem(name) ?? 'null') as Kept | null;
        } catch {
            return null;
        }
    },
    /** Says whether the phone keeps it. */
    set(name: string, kept: object): boolean {
        try {
            localStorage.setItem(name, JSON.stringify(kept));
            return true;
        } catch {
            return false;
        }
    },
    /** The names of everything that starts with this. */
    names(start: string): string[] {
        try {
            return Object.keys(localStorage).filter((name) => name.startsWith(start));
        } catch {
            return [];
        }
    },
    remove(name: string) {
        try {
            localStorage.removeItem(name);
        } catch {
            // The page goes on without it.
        }
    },
};
