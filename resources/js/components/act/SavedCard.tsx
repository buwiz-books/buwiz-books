import { useEffect, useRef, useState } from 'react';
import { Check, Undo2 } from 'lucide-react';
import {
    Note,
    NotLoaded,
    QUIET_BUTTON,
    QuestionCard,
    moveFocus,
    useFocusAfterPress,
} from '@/components/act/QuestionCard';
import { CARD, ShownLines, useLoad, type Loaded } from '@/components/act/SaveCard';
import { useUndo } from '@/lib/act';
import { useTexts } from '@/lib/texts';
import type { Saved } from '@/types/act';

interface SavedCardProps {
    saved: Saved;
    title: string;
    detail: string;
    hasUndo: boolean;
    nextLabel: string;
    onNext: () => Promise<Loaded>;
    /** What was saved is taken back. */
    onUndone?: () => void;
    /** Whether an Undo is out and has no answer. */
    onWaiting?: (isWaiting: boolean) => void;
}

/**
 * Decided: while a request that the person started is on its way, the card holds back its other buttons, because the
 * next card would hide the answer. The price is that an Undo without an answer holds them until it gets one, and a clear
 * no is one.
 */
export function SavedCard({ saved, title, detail, hasUndo, nextLabel, onNext, onUndone, onWaiting }: SavedCardProps) {
    const { t } = useTexts();
    const [isUndone, setIsUndone] = useState(false);
    const [isUndoing, setIsUndoing] = useState(false);
    const { isLoading: isLeaving, failure, start } = useLoad(onNext);
    const heading = useRef<HTMLHeadingElement>(null);
    const isPressed = useRef(saved.isPressed);
    const isTakenBack = isUndone || saved.how === 'already_taken_back';

    // The Save button is gone, so the keyboard and the screen reader go on from here.
    useEffect(() => {
        if (isPressed.current) moveFocus(heading.current);
    }, [isTakenBack]);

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
            {saved.how === 'other_values' && !isTakenBack && (
                <p role="status" className="rounded-xl bg-slate-100 px-4 py-3 text-base font-medium dark:bg-slate-800">
                    {t('This was saved before, with other values. Nothing was changed.')}
                </p>
            )}
            {failure && <NotLoaded failure={failure} />}
            <div className="space-y-3">
                {hasUndo && !isTakenBack && (
                    <fieldset disabled={isLeaving} className="min-w-0">
                        <UndoButton
                            receiptId={saved.receipt.id}
                            onUndone={(isPressedHere) => {
                                isPressed.current = isPressedHere;
                                setIsUndone(true);
                                onUndone?.();
                            }}
                            onWaiting={(isWaiting) => {
                                setIsUndoing(isWaiting);
                                onWaiting?.(isWaiting);
                            }}
                        />
                    </fieldset>
                )}
                <button
                    type="button"
                    aria-disabled={isUndoing || isLeaving}
                    onClick={() => !isUndoing && void start()}
                    className={QUIET_BUTTON}
                >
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
export function UndoButton({
    receiptId,
    business,
    onUndone,
    onWaiting,
}: {
    receiptId: string;
    /** The business of the receipt, on a page that shows more than one. */
    business?: string;
    /** Whether a press got this answer, or only a look. */
    onUndone: (isPressed: boolean) => void;
    /** Whether an Undo is out and has no answer. */
    onWaiting?: (isWaiting: boolean) => void;
}) {
    const card = useUndo(receiptId, business);
    const { t, locale } = useTexts();
    const { says, shown, busy, isLocked } = card.view;
    const isUndone = says?.kind === 'saved';
    const isWaiting = busy || (isLocked && says?.kind === 'no_answer');
    const focus = useFocusAfterPress();

    useEffect(() => onWaiting?.(isWaiting), [isWaiting]);

    useEffect(() => {
        if (says?.kind === 'saved') onUndone(says.isPressed === true);
        // The parent makes a new function each time it draws.
    }, [isUndone]);

    return (
        <div lang={locale} className="space-y-3">
            {says && shown && <ShownLines shown={shown} />}
            <Note says={says} isUndo business={business} />
            {isUndone ? (
                // Also when the page around it does not load again.
                <p role="status" className="flex min-h-12 items-center justify-center text-base font-semibold">
                    {t('Taken back')}
                </p>
            ) : says?.kind === 'question' ? (
                <QuestionCard
                    card={card}
                    question={says.question}
                    again={t('Undo')}
                    onNo={() => {
                        focus.pressed();
                        card.act.no({ blanks: card.view.blanks, filledFrom: '' });
                    }}
                />
            ) : (
                <button
                    ref={focus.here}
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
