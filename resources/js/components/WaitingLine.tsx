import { Link, usePage } from '@inertiajs/react';
import { useTexts } from '@/lib/texts';
import type { SharedProps } from '@/types/books';

/** The way to the questions, on every page but the one that asks them. */
export function WaitingLine({ waiting }: { waiting: number }) {
    const { url } = usePage<SharedProps>();
    const { t, locale } = useTexts();
    if (waiting === 0 || url?.split(/[?#]/)[0] === '/today') return null;
    return (
        <Link
            href="/today"
            lang={locale}
            className="flex h-11 items-center justify-center bg-emerald-100 px-4 text-base font-semibold text-emerald-950 underline underline-offset-4 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-[var(--color-app-action-primary)] dark:bg-emerald-950 dark:text-emerald-100"
        >
            {waiting === 1 ? t('1 question for you') : t(':count questions for you', { count: waiting })}
        </Link>
    );
}
