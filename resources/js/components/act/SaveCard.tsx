import { useEffect, useState, type ReactNode } from 'react';
import { Line, Note, QuestionCard, BIG_BUTTON } from '@/components/act/QuestionCard';
import type { Card } from '@/lib/act';
import { formatMoney } from '@/lib/money';
import { useTexts } from '@/lib/texts';
import type { Shown } from '@/types/act';

export const CARD =
    'max-w-xl space-y-5 rounded-2xl border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900';

/** One load at a time. `load` says whether it loaded. */
export function useLoad(load: () => Promise<boolean>) {
    const [state, setState] = useState<'ready' | 'loading' | 'failed'>('ready');
    const start = async () => {
        if (state === 'loading') return;
        setState('loading');
        setState((await load()) ? 'ready' : 'failed');
    };
    return { isLoading: state === 'loading', hasFailed: state === 'failed', start, forget: () => setState('ready') };
}

/** The blanks, what the door says about them, and one big Save. */
export function SaveCard({
    card,
    title,
    onLoadAgain = async () => true,
    children,
}: {
    card: Card;
    title: string;
    /** Fills the card with what is there now, and says whether it did. Only a card that changes something needs it. */
    onLoadAgain?: () => Promise<boolean>;
    children: ReactNode;
}) {
    const { view, act } = card;
    const { t } = useTexts();
    const { isLoading, hasFailed, start, forget } = useLoad(onLoadAgain);

    useEffect(forget, [view.says]);

    return (
        <form
            noValidate
            aria-label={title}
            onSubmit={(event) => {
                event.preventDefault();
                void act.press();
            }}
            className={CARD}
        >
            <fieldset disabled={view.isLocked || view.busy || isLoading} className="min-w-0 space-y-5">
                {children}
            </fieldset>
            {view.shown && <ShownLines shown={view.shown} />}
            {hasFailed ? (
                <div role="status">
                    <Line words={t('No answer yet. Try again.')} />
                </div>
            ) : (
                <Note says={view.says} isLocked={view.isLocked} />
            )}
            {view.says?.kind === 'question' ? (
                <QuestionCard card={card} question={view.says.question} />
            ) : view.says?.kind === 'changed' ? (
                <button type="button" aria-disabled={isLoading} onClick={() => void start()} className={BIG_BUTTON}>
                    {t('Load again')}
                </button>
            ) : (
                <button type="submit" aria-disabled={view.busy} className={BIG_BUTTON}>
                    {view.busy ? t('One moment…') : view.isLocked ? t('Save again') : t('Save')}
                </button>
            )}
        </form>
    );
}

/** What the door worked out. No number here comes from the blanks. */
export function ShownLines({ shown }: { shown: Shown }) {
    const { t } = useTexts();
    const places = shown.places ?? [];
    if (shown.lines.length === 0 && places.length === 0) return null;
    return (
        <ul className="divide-y divide-slate-200 rounded-xl bg-slate-50 px-4 text-sm text-slate-700 dark:divide-slate-800 dark:bg-slate-950 dark:text-slate-300">
            {shown.lines.map((line) => (
                <li key={`${line.account_id}:${line.side}`} className="flex justify-between gap-3 py-2.5">
                    <span className="min-w-0 wrap-anywhere">{line.account}</span>
                    <span className="tabular-figures shrink-0 font-semibold">
                        {line.side === 'credit' && '−'}
                        {formatMoney(line.amount, shown.currency, { everyDigit: true })}
                    </span>
                </li>
            ))}
            {places.map((place) => (
                <li key={place.place} className="flex justify-between gap-3 py-2.5">
                    <span className="min-w-0 wrap-anywhere">{place.name}</span>
                    {place.is_new && <span className="shrink-0 font-semibold">{t('New')}</span>}
                </li>
            ))}
        </ul>
    );
}
