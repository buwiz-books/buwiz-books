import type { ReactNode } from 'react';
import { BOX, EDGE, LABEL } from '@/components/act/Blank';
import { BIG_BUTTON, QUIET_BUTTON, type FocusAfterPress } from '@/components/act/QuestionCard';
import { CARD } from '@/components/act/SaveCard';
import { Microphone } from '@/components/evening/Microphone';
import { NotSaved } from '@/components/evening/NotSaved';
import { ShopAndDay } from '@/components/evening/RestCard';
import type { Card } from '@/lib/act';
import { useTexts } from '@/lib/texts';

/** The most letters that the server takes. */
const LONGEST = 1000;

/**
 * One box for the whole evening. Its words fill the card, and the card is saved with a press of its own.
 *
 * Decided: the box and the boxes for the numbers are never there together, because what fills the card would land on
 * numbers that somebody types. The price is one tap for a person who types the numbers.
 */
export function SayBox({
    card,
    shopName,
    isRefused,
    here,
    onSend,
    onByHand,
    children,
}: {
    card: Card;
    shopName: string;
    /** The page knows that the door takes no evening for this day now. */
    isRefused: boolean;
    here: FocusAfterPress['here'];
    onSend: () => void;
    onByHand: () => void;
    children?: ReactNode;
}) {
    const { t } = useTexts();
    const { view, act } = card;
    const text = view.words?.text ?? '';
    const isNothing = text.trim() === '';
    return (
        <form
            noValidate
            aria-label={t('Say your day')}
            onSubmit={(event) => {
                event.preventDefault();
                if (!isRefused && !isNothing) onSend();
            }}
            className={CARD}
        >
            <ShopAndDay name={shopName} day={view.blanks.day as string} here={here} />
            <div>
                <label htmlFor="say" className={LABEL}>
                    {t('How was the day?')}
                </label>
                <textarea
                    id="say"
                    rows={4}
                    maxLength={LONGEST}
                    autoComplete="off"
                    placeholder={t('3,270 in the drawer, GCash 780, I took 300.')}
                    value={text}
                    readOnly={view.busy}
                    onChange={(event) => act.say(event.target.value)}
                    className={`${BOX} ${EDGE} py-3 text-lg`}
                />
            </div>
            {!isRefused && (
                <Microphone text={text} longest={LONGEST} isBusy={view.busy} onText={(words) => act.say(words)} />
            )}
            {view.words && !view.busy && <NotSaved says={view.says} isKept={act.isKept} />}
            {!isRefused && (
                <>
                    <button type="submit" aria-disabled={view.busy || isNothing} className={BIG_BUTTON}>
                        {view.busy ? t('One moment…') : t('Fill the card')}
                    </button>
                    <button type="button" onClick={onByHand} className={QUIET_BUTTON}>
                        {t('Fill the boxes yourself.')}
                    </button>
                </>
            )}
            {children}
        </form>
    );
}
