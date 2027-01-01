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
    set(name: string, kept: object) {
        try {
            localStorage.setItem(name, JSON.stringify(kept));
        } catch {
            // The page goes on without it.
        }
    },
    /** Removes everything whose name starts with this. */
    removeAll(start: string) {
        try {
            for (const name of Object.keys(localStorage)) if (name.startsWith(start)) localStorage.removeItem(name);
        } catch {
            // The page goes on without it.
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
