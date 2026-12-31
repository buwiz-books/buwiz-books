import { usePage } from '@inertiajs/react';
import type { SharedProps } from '@/types/books';
import fil from '../../../lang/fil.json';

type Texts = Record<string, string>;
export type Translate = (text: string, values?: Record<string, string | number>) => string;

const LANGUAGES: Record<string, Texts | undefined> = { fil };

/** The English text is the key, so a text without a translation shows in English. */
export function textsFor(locale: string | undefined, languages = LANGUAGES): Translate {
    const texts = locale ? languages[locale] : undefined;
    return (text, values = {}) =>
        (texts?.[text] || text).replace(/:([a-z_]+)/g, (placeholder, name: string) =>
            Object.hasOwn(values, name) ? String(values[name]) : placeholder,
        );
}

export function useTexts() {
    const { locale } = usePage<SharedProps>().props;
    const t = textsFor(locale);
    /** For a sentence of the server. One with a name or a number in it has no translation yet and shows in English. */
    const said: (words: string) => string = t;
    return { t, said, locale };
}
