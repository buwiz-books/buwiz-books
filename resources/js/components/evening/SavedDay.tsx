import { useEffect, useRef, useState } from 'react';
import { Check, Undo2 } from 'lucide-react';
import { usePage } from '@inertiajs/react';
import { Note, QUIET_BUTTON } from '@/components/act/QuestionCard';
import { CARD } from '@/components/act/SaveCard';
import { UndoButton } from '@/components/act/SavedCard';
import { useDay } from '@/lib/act';
import { dayInWords } from '@/lib/dayInWords';
import { formatMoney } from '@/lib/money';
import { ShopAndDay } from '@/components/evening/RestCard';
import { useTexts } from '@/lib/texts';
import type { DayShown } from '@/types/act';
import type { SharedProps } from '@/types/books';

/**
 * A saved day, as the door has it now.
 *
 * Decided: the page asks the door for the day and does not show what is on the card, because another person can have
 * changed it since. The price is one more request after each save.
 */
export function SavedDay({
    shopId,
    shopName,
    day,
    why,
    oneInvoice,
    canUndo,
    next,
    onUndone,
    onOpen,
}: {
    shopId: string;
    shopName: string;
    day: string;
    /** The sentence of the door, when the day was saved before with another card. */
    why?: string;
    oneInvoice: string | null;
    canUndo: boolean;
    /** The day that the page has by now, when it is another one. */
    next?: { day: string; go: () => void };
    onUndone: () => void;
    /** Shows the boxes of the day that was taken back. */
    onOpen: () => void;
}) {
    const card = useDay(shopId, day);
    const { workspace } = usePage<SharedProps>().props;
    const { t, said, locale } = useTexts();
    const now = card.view.day;
    const [saved, setSaved] = useState<DayShown>();
    const [undone, setUndone] = useState<string>();
    const [isUndoing, setIsUndoing] = useState(false);
    const heading = useRef<HTMLHeadingElement>(null);
    useEffect(() => {
        if (now?.state === 'saved') setSaved(now);
    }, [now]);

    const { receipt_id: receipt, saved_at: savedAt, numbers } = saved ?? {};
    // After the Undo of a fix the day is saved as it was before it, with another receipt.
    const isTakenBack = receipt !== undefined && undone === receipt;
    const isGone = now !== undefined && now.state !== 'saved' && !saved;
    // The Save button is gone, so the keyboard and the screen reader go on from here.
    useEffect(() => heading.current?.focus(), [isTakenBack, receipt]);

    const money = (amount = '') => formatMoney(amount, saved?.currency, { everyDigit: true, hideZeroCentavos: true });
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
            <ShopAndDay name={shopName} day={day} />
            {why && (
                <p className="rounded-xl bg-slate-100 px-4 py-3 text-base font-medium dark:bg-slate-800">{said(why)}</p>
            )}
            {saved && (
                <>
                    <h2
                        ref={heading}
                        tabIndex={-1}
                        className="flex items-center gap-2 text-base font-bold text-emerald-800 focus:outline-none dark:text-emerald-300"
                    >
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
            {saved && !isTakenBack && (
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
                        <p>{t('One invoice for all small sales of today: :amount.', { amount: money(oneInvoice) })}</p>
                    )}
                </div>
            )}
            {!saved && <Note says={card.view.says} />}
            {isGone && <p className="text-2xl font-bold">{t('Not closed yet')}</p>}
            {!saved && !isGone && card.view.says && (
                <button type="button" onClick={() => void card.act.press()} className={QUIET_BUTTON}>
                    {t('Load again')}
                </button>
            )}
            {saved && canUndo && !isTakenBack && receipt && (
                <UndoButton
                    key={receipt}
                    receiptId={receipt}
                    onWaiting={setIsUndoing}
                    onUndone={() => {
                        setUndone(receipt);
                        void card.act.press();
                        onUndone();
                    }}
                />
            )}
            {(isTakenBack || isGone) && canUndo && (
                <button type="button" onClick={onOpen} className={QUIET_BUTTON}>
                    {t('Close the day')}
                </button>
            )}
            {next && !isTakenBack && !isUndoing && (
                <button type="button" onClick={next.go} className={QUIET_BUTTON}>
                    {t('Go on to :day', { day: dayInWords(next.day, locale, 'long') })}
                </button>
            )}
        </section>
    );
}
