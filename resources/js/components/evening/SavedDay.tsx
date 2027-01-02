import { useEffect, useRef, useState } from 'react';
import { Check, Undo2 } from 'lucide-react';
import { usePage } from '@inertiajs/react';
import { Note, NotLoaded, QUIET_BUTTON, type FocusAfterPress } from '@/components/act/QuestionCard';
import { CARD } from '@/components/act/SaveCard';
import { UndoButton } from '@/components/act/SavedCard';
import type { Evening } from '@/components/evening/Boxes';
import { useDay } from '@/lib/act';
import type { PageAnswer } from '@/lib/askPage';
import { dayInWords } from '@/lib/dayInWords';
import { formatMoney } from '@/lib/money';
import { GoOn, ShopAndDay, type NextDay } from '@/components/evening/RestCard';
import { useTexts } from '@/lib/texts';
import type { DayShown, Heard } from '@/types/act';
import type { SharedProps } from '@/types/books';

/**
 * A saved day, as the door has it now.
 *
 * Decided: the page asks the door for the day and does not show what is on the card, because another person can have
 * changed it since. The price is one more request after each save.
 *
 * Decided: after an Undo the card says nothing of the day until the door has given it again, and the page asks for its
 * newest values too, because what was there before the Undo is not true any more. The price is a card without a number
 * while the network is slow.
 *
 * Decided: when the page brings another state or another save of this day, the card reads the day again in the same way,
 * because an Undo must be for the save that the person sees. The same after a request of its own that got no answer: no
 * number stands as the one of the day when the page knows a newer save. The price is one more request when another phone
 * was there.
 */
export function SavedDay({
    shop,
    day,
    known,
    knownTurn,
    pageTurn,
    shopName,
    why,
    canUndo,
    next,
    isToday,
    onUndoing,
    onUndone,
    onRead,
    onNotSaved,
    onOpen,
    onChanged,
    isFixAsked,
    onFix,
    focus,
}: {
    shop: string;
    day: string;
    /** What the page knows of this day. Nothing while it has no answer about it. */
    known?: Evening;
    /** When that was asked for, in the count of `nextTurn`. */
    knownTurn: number;
    /** The same for the newest answer of the page. */
    pageTurn: number;
    shopName: string;
    /** The sentence of the door, when the day was saved before with another card. */
    why?: string;
    canUndo: boolean;
    next?: NextDay;
    /** Whether it is the day that the shop has now. */
    isToday: boolean;
    onUndoing: () => void;
    /** The save with this receipt was taken back here. Asks for the newest values of the page. */
    onUndone: (receipt?: string) => Promise<PageAnswer<object>>;
    /** What the door says of the day. */
    onRead: (heard?: Heard) => void;
    /** The door says that the day is not saved. */
    onNotSaved: (state: DayShown['state']) => void;
    /** Shows the boxes of the day that was taken back. */
    onOpen: (heard?: Heard) => void;
    /** The day is not saved any more, and not by an Undo on this card. */
    onChanged: (state: DayShown['state'], heard?: Heard) => void;
    /** The address asks for the fix, so it opens as soon as the day is here. */
    isFixAsked: boolean;
    /** Opens the boxes with the numbers of this day. */
    onFix: (saved: DayShown) => void;
    /** To what the page shows after a press. */
    focus: FocusAfterPress;
}) {
    const card = useDay(shop, day);
    const { workspace } = usePage<SharedProps>().props;
    const { t, said, locale } = useTexts();
    const { busy, says } = card.view;
    /** Nothing while the door has not answered the newest question. */
    const now = busy || says ? undefined : card.view.day;
    /** The day as it was before the Undo on this card. */
    const [before, setBefore] = useState<DayShown>();
    /** The newest values of the page, which an Undo asks for. */
    const [pageAnswer, setPageAnswer] = useState<'here' | 'asked' | 'none' | 'signed_out'>('here');
    const [isUndoing, setIsUndoing] = useState(false);
    /** The card read the day again because the page brought another state of it. */
    const [hasChanged, setHasChanged] = useState(false);
    const compared = useRef(known);
    const comparedTurn = useRef(pageTurn);

    // After the Undo of a fix the day is saved as it was before it, with another receipt.
    const saved = now?.state === 'saved' ? now : undefined;
    const isTakenBack = now !== undefined && !saved && before !== undefined && pageAnswer === 'here';
    const isGone = now !== undefined && !saved && !before;
    const shown = saved ?? (isTakenBack ? before : undefined);
    const { receipt_id: receipt, saved_at: savedAt, numbers } = shown ?? {};
    const dayFailure = (before || hasChanged) && says ? (says.kind === 'signed_out' ? 'signed_out' : 'none') : null;
    const failure = dayFailure ?? (pageAnswer === 'none' || pageAnswer === 'signed_out' ? pageAnswer : null);
    const isReading = busy || (!saved && pageAnswer === 'asked');
    // The amount of the page can be the one of another save.
    const oneInvoice = known?.receipt_id === receipt ? known?.one_invoice : null;
    const askPage = async (undone?: string) => {
        setPageAnswer('asked');
        const answer = await onUndone(undone);
        setPageAnswer(answer.kind === 'values' ? 'here' : answer.kind);
    };
    /** After an Undo both are asked again, whichever had no answer. */
    const readAgain = () => {
        focus.pressed();
        void card.act.press();
        if (before) void askPage();
    };
    useEffect(() => {
        // Another request brought the newest values of the page, after the one of this card got none.
        const isBrought = pageAnswer !== 'asked' && pageTurn > comparedTurn.current;
        if (!known || compared.current === known || !now || isUndoing || !(pageAnswer === 'here' || isBrought)) return;
        compared.current = known;
        comparedTurn.current = pageTurn;
        setPageAnswer('here');
        if (now.state === known.state && (now.receipt_id ?? null) === known.receipt_id) return;
        setBefore(undefined);
        setHasChanged(true);
        // The door was asked later than the page, so its answer is the day as it is now.
        if (knownTurn > (card.view.heard?.turn ?? -1)) void card.act.press();
    }, [known, pageTurn, now, isUndoing, pageAnswer]);
    useEffect(() => {
        if (now) onRead(card.view.heard);
        if (now && now.state !== 'saved') onNotSaved(now.state);
    }, [now]);
    useEffect(() => {
        const isNews = hasChanged || (now?.state === 'rest' && !before);
        if (isNews && now && now.state !== 'saved') onChanged(now.state, card.view.heard);
    }, [hasChanged, now]);

    useEffect(() => {
        if (saved && canUndo && isFixAsked) onFix(saved);
    }, [saved, isFixAsked]);

    const money = (amount = '') => formatMoney(amount, shown?.currency, { everyDigit: true, hideZeroCentavos: true });
    const at = (time: string) =>
        new Intl.DateTimeFormat(locale ?? 'en', {
            hour: 'numeric',
            minute: '2-digit',
            timeZone: workspace?.timezone,
        })
            .format(new Date(time))
            .toLowerCase();
    const { stays_for_tomorrow: stays, to_box: toBox } = numbers ?? {};

    return (
        <section className={CARD} aria-label={t('The saved day')}>
            {/* Its numbers can come long after the press, so the focus goes to what is there at once. */}
            <ShopAndDay name={shopName} day={day} here={focus.here} />
            {why && (!now || saved) && (
                <p className="rounded-xl bg-slate-100 px-4 py-3 text-base font-medium dark:bg-slate-800">{said(why)}</p>
            )}
            {/* The focus is on the day above by then, so this is said. */}
            <div role="status" className="space-y-5 empty:hidden">
                {shown && (
                    <>
                        <h2 className="flex items-center gap-2 text-base font-bold text-emerald-800 dark:text-emerald-300">
                            {isTakenBack ? (
                                <Undo2 aria-hidden className="size-5" />
                            ) : (
                                <Check aria-hidden className="size-5" />
                            )}
                            {isTakenBack ? t('Taken back') : t('Saved at :time.', { time: at(savedAt ?? '') })}
                        </h2>
                        <div>
                            <p className="text-base font-semibold">{t('Sold')}</p>
                            <p
                                className={`tabular-figures text-5xl font-bold wrap-anywhere ${isTakenBack ? 'line-through' : ''}`}
                            >
                                {money(numbers?.sold)}
                            </p>
                        </div>
                    </>
                )}
            </div>
            {saved && (
                <div className="space-y-1 text-base">
                    {stays != null && (
                        <p>
                            {t('Leave :amount in the drawer.', { amount: money(stays) })}{' '}
                            {toBox != null &&
                                toBox !== '0' &&
                                t('Put :amount in the box at home.', { amount: money(toBox) })}
                        </p>
                    )}
                    {oneInvoice && (
                        <p>
                            {isToday
                                ? t('One invoice for all small sales of today: :amount.', { amount: money(oneInvoice) })
                                : t('One invoice for all small sales of :day: :amount.', {
                                      day: dayInWords(day, locale, 'long'),
                                      amount: money(oneInvoice),
                                  })}
                        </p>
                    )}
                </div>
            )}
            {isReading && (
                <p role="status" className="text-base">
                    {t('One moment…')}
                </p>
            )}
            {failure ? <NotLoaded failure={failure} /> : <Note says={says} />}
            {isGone && <p className="text-2xl font-bold">{t('Not closed yet')}</p>}
            {(failure || says) && (
                <button type="button" onClick={readAgain} className={QUIET_BUTTON}>
                    {t('Load again')}
                </button>
            )}
            {saved && canUndo && !isUndoing && (
                <button
                    type="button"
                    onClick={() => {
                        focus.pressed();
                        onFix(saved);
                    }}
                    className={QUIET_BUTTON}
                >
                    {t('Fix the day')}
                </button>
            )}
            {saved && canUndo && receipt && (
                <UndoButton
                    key={receipt}
                    receiptId={receipt}
                    onWaiting={(isWaiting) => {
                        setIsUndoing(isWaiting);
                        if (isWaiting) onUndoing();
                    }}
                    onUndone={(isPressed) => {
                        if (isPressed) focus.pressed();
                        setBefore(saved);
                        setHasChanged(false);
                        setIsUndoing(false);
                        void card.act.press();
                        void askPage(receipt);
                    }}
                />
            )}
            {(isTakenBack || isGone) && canUndo && (
                <button type="button" onClick={() => onOpen(card.view.heard)} className={QUIET_BUTTON}>
                    {t('Close the day')}
                </button>
            )}
            {!isReading && !isUndoing && <GoOn next={next} />}
        </section>
    );
}
