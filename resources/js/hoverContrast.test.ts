import { expect, test } from 'vite-plus/test';

const sources = import.meta.glob<string>(['./**/*.{ts,tsx}', '!./**/*.test.{ts,tsx}'], {
    query: '?raw',
    import: 'default',
    eager: true,
});

// A light `hover:` background outranks a plain `dark:` one, so without its own dark colour it hides the light text.
test('light hover backgrounds have a dark counterpart', () => {
    const missing = Object.entries(sources).flatMap(([path, source]) =>
        [...source.matchAll(/(["'])((?:(?!\1)[^\n])*)\1/g)]
            .map(([, , classes]) => classes)
            .filter(
                (classes) =>
                    /(^|\s)dark:(bg|text)-/.test(classes) &&
                    /(^|\s)(?!dark:)([\w-]+:)*(group-)?hover:([\w-]+:)*bg-(white|\w+-(50|100|200)(\/\d+)?)(\s|$)/.test(
                        classes,
                    ) &&
                    !/(^|\s)([\w-]+:)*dark:([\w-]+:)*bg-\S*/.test(classes.replaceAll(/(^|\s)(?!\S*hover:)\S+/g, ' ')),
            )
            .map((classes) => `${path}: ${classes}`),
    );

    expect(missing).toEqual([]);
});
