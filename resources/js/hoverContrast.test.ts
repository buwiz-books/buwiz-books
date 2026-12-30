import { expect, test } from 'vite-plus/test';

const sources = import.meta.glob<string>(['./**/*.tsx', '!./**/*.test.tsx'], {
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
                    /(^|\s)hover:bg-(white|\w+-(50|100|200))(\s|$)/.test(classes) &&
                    !/(^|\s)dark:hover:bg-/.test(classes),
            )
            .map((classes) => `${path}: ${classes}`),
    );

    expect(missing).toEqual([]);
});
