import { usePage } from '@inertiajs/react';
import { useTexts } from '@/lib/texts';
import type { SharedProps } from '@/types/books';

/** The one line on every page of a business that is only for practice. */
export function PracticeLine() {
    const { workspace } = usePage<SharedProps>().props;
    const { t, locale } = useTexts();
    if (!workspace?.is_practice) return null;
    return (
        <p
            lang={locale}
            className="bg-amber-100 px-4 py-1.5 text-center text-sm font-semibold text-amber-950 dark:bg-amber-950 dark:text-amber-100"
        >
            {t('Practice. Nothing goes out.')}
        </p>
    );
}

/** Stands in place of a button that a practice business does not have, and says why. */
export function PracticeNote({ words }: { words: string }) {
    const { locale } = useTexts();
    return (
        <p lang={locale} className="text-sm font-medium text-slate-700 dark:text-slate-300">
            {words}
        </p>
    );
}
