import { useEffect, useRef, useState } from 'react';
import { Check, Undo2 } from 'lucide-react';
import { Note, QUIET_BUTTON, QuestionCard } from '@/components/act/QuestionCard';
import { CARD, ShownLines } from '@/components/act/SaveCard';
import { useUndo } from '@/lib/act';
import { useTexts } from '@/lib/texts';
import type { Saved } from '@/types/act';

interface SavedCardProps {
    saved: Saved;
    /** The number or the name, from the receipt. */
    title: string;
    detail: string;
    /** Whether the action of the receipt can be taken back. */
    hasUndo: boolean;
    nextLabel: string;
    onNext: () => void;
}

export function SavedCard({ saved, title, detail, hasUndo, nextLabel, onNext }: SavedCardProps) {
    const { t } = useTexts();
    const [isUndone, setIsUndone] = useState(false);
    const heading = useRef<HTMLHeadingElement>(null);
    const isTakenBack = isUndone || saved.how === 'already_taken_back';

    // The Save button is gone, so the keyboard and the screen reader go on from here.
    useEffect(() => heading.current?.focus(), [isTakenBack]);

    return (
        <section className={CARD}>
            <h2
                ref={heading}
                tabIndex={-1}
                className="flex items-center gap-2 text-base font-bold text-emerald-800 focus:outline-none dark:text-emerald-300"
            >
                {isTakenBack ? <Undo2 aria-hidden className="size-5" /> : <Check aria-hidden className="size-5" />}
                {isTakenBack ? t('Taken back') : t('Saved')}
            </h2>
            <div>
                <p className={`tabular-figures text-4xl font-bold wrap-anywhere ${isTakenBack ? 'line-through' : ''}`}>
                    {title}
                </p>
                <p className="mt-1 text-base text-slate-600 wrap-anywhere dark:text-slate-400">{detail}</p>
            </div>
            {saved.how === 'other_values' && (
                <p role="status" className="rounded-xl bg-slate-100 px-4 py-3 text-base font-medium dark:bg-slate-800">
                    {t('This was saved before, with other values. Nothing was changed.')}
                </p>
            )}
            <div className="space-y-3">
                {hasUndo && !isTakenBack && (
                    <UndoButton receiptId={saved.receipt.id} onUndone={() => setIsUndone(true)} />
                )}
                <button type="button" onClick={onNext} className={QUIET_BUTTON}>
                    {nextLabel}
                </button>
            </div>
        </section>
    );
}

/**
 * Decided: the card with the receipt is what a person sees before they press Undo, so its lines show only when the door
 * asks or was slow. The price is that the day of the opposite entry shows only for a closed month.
 */
export function UndoButton({ receiptId, onUndone }: { receiptId: string; onUndone: () => void }) {
    const card = useUndo(receiptId);
    const { t, locale } = useTexts();
    const { says, shown, busy } = card.view;
    const isUndone = says?.kind === 'saved';

    useEffect(() => {
        if (isUndone) onUndone();
        // The parent makes a new function each time it draws.
    }, [isUndone]);

    return (
        <div lang={locale} className="space-y-3">
            {says && shown && <ShownLines shown={shown} />}
            <Note says={says} />
            {says?.kind === 'question' ? (
                <QuestionCard card={card} question={says.question} />
            ) : (
                <button
                    type="button"
                    aria-disabled={busy}
                    onClick={() => void card.act.press()}
                    className={QUIET_BUTTON}
                >
                    {busy ? t('One moment…') : t('Undo')}
                </button>
            )}
        </div>
    );
}
