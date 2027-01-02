import { Link, usePage } from '@inertiajs/react';
import { QUIET_BUTTON } from '@/components/act/QuestionCard';
import { useTexts } from '@/lib/texts';
import type { Says } from '@/types/act';
import type { SharedProps } from '@/types/books';

/**
 * Words that have no card yet, and what the last press got.
 *
 * Decided: they never go by themselves, also when the internet is back, because what fills a card is a press of the
 * person. The price is one more tap.
 */
export function NotSaved({ says, isKept }: { says: Says | null; isKept: boolean }) {
    const { t, said } = useTexts();
    const { url } = usePage<SharedProps>();
    const why = () => {
        switch (says?.kind) {
            case undefined:
            case 'check':
            case 'needs_blank':
            case 'question':
            case 'refused':
            case 'changed':
            case 'saved':
                return null;
            case 'no_answer':
                return t('No answer yet. Press again.');
            case 'signed_out':
                return t('You are signed out.');
            case 'stopped':
                return says.why ? said(says.why) : t('Reload the page and try again.');
        }
    };
    const line = why();
    return (
        <div role="status" className="space-y-3">
            <div className="rounded-xl bg-slate-100 px-4 py-3 text-base dark:bg-slate-800">
                <p className="font-semibold">{t('Not saved yet.')}</p>
                {line && <p>{line}</p>}
                {isKept && <p className="text-sm">{t('Your words stay on this phone.')}</p>}
            </div>
            {says?.kind === 'signed_out' && (
                <Link href={url} className={QUIET_BUTTON}>
                    {t('Sign in')}
                </Link>
            )}
        </div>
    );
}
