/**
 * A storage of the browser, for what may be lost. It can be full, or blocked in a private window: then nothing is kept,
 * and the page goes on with what it has in memory.
 */
function storageFor(theStorage: () => Storage) {
    const names = (start: string): string[] => {
        try {
            return Object.keys(theStorage()).filter((name) => name.startsWith(start));
        } catch {
            return [];
        }
    };
    const remove = (name: string) => {
        try {
            theStorage().removeItem(name);
        } catch {
            // The page goes on without it.
        }
    };
    return {
        names,
        remove,
        removeAll: (start: string) => names(start).forEach(remove),
        get<Kept>(name: string): Kept | null {
            try {
                return JSON.parse(theStorage().getItem(name) ?? 'null') as Kept | null;
            } catch {
                return null;
            }
        },
        set(name: string, kept: object): boolean {
            try {
                theStorage().setItem(name, JSON.stringify(kept));
                return true;
            } catch {
                return false;
            }
        },
    };
}

/** For every tab. */
export const phoneStorage = storageFor(() => localStorage);
/** For one tab. It survives a reload and ends with the tab. */
export const tabStorage = storageFor(() => sessionStorage);
