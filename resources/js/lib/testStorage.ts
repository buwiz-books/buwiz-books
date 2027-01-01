/** A storage for tests whose names are its own keys, as in a browser. */
export function storageOf(kept: () => Map<string, string>) {
    return new Proxy(
        {
            getItem: (name: string) => kept().get(name) ?? null,
            setItem: (name: string, value: string) => void kept().set(name, value),
            removeItem: (name: string) => void kept().delete(name),
        },
        {
            ownKeys: () => [...kept().keys()],
            getOwnPropertyDescriptor: () => ({ enumerable: true, configurable: true }),
        },
    );
}
