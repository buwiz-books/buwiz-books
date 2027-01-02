import { useState } from 'react';
import { Plus } from 'lucide-react';
import { CHIP, CHIP_INPUT, EDGE, EDGE_WRONG, Group, TextBlank, whyOf } from '@/components/act/Blank';
import type { FocusAfterPress } from '@/components/act/QuestionCard';
import { SaveCard, ShownLines, type Loaded } from '@/components/act/SaveCard';
import { ADD, Boxes, type NamedPerson, type OfferedShop } from '@/components/evening/Boxes';
import { asOnTheDay, overSaved, savedBoxes } from '@/components/evening/fixOf';
import { AskFirst, ShopAndDay, type Unsaved } from '@/components/evening/RestCard';
import type { Card, Filling } from '@/lib/act';
import { dayInWords } from '@/lib/dayInWords';
import { formatMoney } from '@/lib/money';
import { useTexts } from '@/lib/texts';
import type { DayNumbers, Shown } from '@/types/act';

/** How the saved day under a fix is now: as the person opened it, saved again with other numbers, or not saved. */
export type UnderFix = 'same' | 'changed' | 'gone';

/**
 * "Fix the day": the boxes of a closing with the saved numbers in them.
 *
 * Decided: the boxes show the day as it was when the person opened them, also after another phone changed it, because a
 * line never changes its place by itself. The price is that the person loads the day again to see the other change.
 */
export function FixCard({
    card,
    shop,
    people,
    numbers,
    drawerId,
    empty,
    under,
    leave,
    here,
}: {
    card: Card;
    shop: OfferedShop;
    people: NamedPerson[];
    /** The saved day under the boxes. */
    numbers: DayNumbers;
    /** The drawer that the day counted. */
    drawerId: string | null;
    empty: Filling;
    under: UnderFix;
    /** Back to the day. Nothing while a request is out or has no answer. */
    leave?: { unsaved?: Unsaved; go: () => Promise<Loaded> };
    here: FocusAfterPress['here'];
}) {
    const { t, locale } = useTexts();
    const day = card.view.blanks.day as string;
    const saved = savedBoxes(numbers, drawerId);
    const onTheDay = asOnTheDay(shop, people, numbers, drawerId);
    const { costs, not_paid, old_debts_paid, money_in_no_sale } = numbers;
    const hasLines = [costs, not_paid, old_debts_paid, money_in_no_sale].some(({ length }) => length > 0);
    const note = {
        same: null,
        changed: t(':day was changed. Load it again.', { day: dayInWords(day, locale, 'long') }),
        gone: t(':day is not saved any more. Nothing was changed.', { day: dayInWords(day, locale, 'long') }),
    }[under];
    return (
        <>
            {note && (
                <p role="status" className="rounded-xl bg-slate-100 px-4 py-3 text-base font-medium dark:bg-slate-800">
                    {note}
                </p>
            )}
            <SaveCard
                card={card}
                title={t('Fix the day')}
                empty={empty}
                isRefused={under === 'gone'}
                drawShown={(shown) => <FixSum shown={shown} />}
            >
                <ShopAndDay name={shop.name} day={day} here={here} />
                <Boxes
                    card={overSaved(card, saved, drawerId)}
                    shop={onTheDay.shop}
                    people={onTheDay.people}
                    saved={saved}
                />
                {numbers.drawer_now !== null && <SaleAfter card={card} />}
                {hasLines && <p className="text-sm text-slate-600 dark:text-slate-400">{t('0 takes a line out.')}</p>}
            </SaveCard>
            {leave && (
                <AskFirst
                    label={under === 'same' ? t('Back to the day') : t('Load again')}
                    unsaved={leave.unsaved}
                    go={leave.go}
                />
            )}
        </>
    );
}

/** A sale that came after the count. The door asks whether the total has it already. */
function SaleAfter({ card }: { card: Card }) {
    const { t } = useTexts();
    const [isOpen, setIsOpen] = useState(false);
    if (!isOpen && !card.act.hasBox('sale_after')) {
        return (
            <button type="button" onClick={() => setIsOpen(true)} className={ADD}>
                <Plus aria-hidden className="size-4" />
                {t('A sale after the count')}
            </button>
        );
    }
    const why = whyOf(card, 'is_inside');
    return (
        <>
            <TextBlank
                card={{ ...card, view: { ...card.view, blanks: { sale_after: '', ...card.view.blanks } } }}
                name="sale_after"
                label={t('A sale after the count')}
                kind="money"
            />
            <Group id="is_inside" label={t('In the total already?')} why={why}>
                {[true, false].map((isInside) => (
                    <label key={String(isInside)} className={`${CHIP} ${why ? EDGE_WRONG : EDGE}`}>
                        <input
                            id={`is_inside-${isInside ? 'yes' : 'no'}`}
                            type="radio"
                            name="is_inside"
                            checked={card.view.blanks.is_inside === isInside}
                            onChange={() => card.act.change({ is_inside: isInside })}
                            className={CHIP_INPUT}
                        />
                        {isInside ? t('Yes') : t('No')}
                    </label>
                ))}
            </Group>
        </>
    );
}

/** What the door says that changes: each number as it is saved, and as it will be. */
function FixSum({ shown }: { shown: Shown }) {
    const { t } = useTexts();
    const { was, will_be: willBe, takes_back: takesBack = [], day } = shown;
    if (!was || !willBe) return null;
    const money = (amount: string | null | undefined) =>
        amount == null ? '—' : formatMoney(amount, shown.currency, { everyDigit: true, hideZeroCentavos: true });
    const wallets = [...was.wallet_in, ...willBe.wallet_in]
        .map(({ place }) => place)
        .filter((place, at, all) => all.findIndex(({ id }) => id === place.id) === at);
    const inWallet = (numbers: DayNumbers, id: string | null) =>
        numbers.wallet_in.find(({ place }) => place.id === id)?.amount;
    const rows = [
        { label: t('Sold'), before: was.sold, after: willBe.sold },
        { label: t('Paid out'), before: was.paid_out, after: willBe.paid_out },
        { label: t('I took'), before: was.i_took, after: willBe.i_took },
        ...wallets.map(({ id, name }) => ({ label: name, before: inWallet(was, id), after: inWallet(willBe, id) })),
        { label: t('In the drawer now'), before: was.drawer_now, after: willBe.drawer_now },
        { label: t('Stays for tomorrow'), before: was.stays_for_tomorrow, after: willBe.stays_for_tomorrow },
        { label: t('Box at home'), before: was.to_box, after: willBe.to_box },
        { label: t('Total by the register'), before: was.said_total, after: willBe.said_total },
        { label: t('Gap'), before: was.gap, after: willBe.gap },
    ].filter(({ before, after }) => before !== after);
    // Only a line on another day than the card says its day.
    const linesOf = (lines: Shown['lines']) => ({
        ...shown,
        lines: lines.map((line) => ({ ...line, day: line.day === day ? undefined : line.day })),
    });
    return (
        <section
            aria-label={t('What changes')}
            className="space-y-3 rounded-xl bg-slate-50 p-4 text-slate-700 dark:bg-slate-950 dark:text-slate-300"
        >
            <ul className="space-y-2">
                {rows.map(({ label, before, after }) => (
                    <li key={label}>
                        <p className="text-base font-semibold">{label}</p>
                        <p className="tabular-figures flex flex-wrap items-baseline gap-x-3">
                            <s className="text-lg">{money(before)}</s>
                            <strong className="text-3xl text-slate-900 wrap-anywhere dark:text-slate-100">
                                {money(after)}
                            </strong>
                        </p>
                    </li>
                ))}
            </ul>
            <details open={rows.length === 0}>
                <summary className="flex min-h-11 cursor-pointer items-center text-base font-medium underline underline-offset-4">
                    {t('Every line')}
                </summary>
                <div className="space-y-3">
                    {takesBack.length > 0 && <p className="text-sm font-semibold">{t('Taken back')}</p>}
                    <ShownLines shown={linesOf(takesBack)} />
                    {shown.lines.length > 0 && <p className="text-sm font-semibold">{t('New')}</p>}
                    <ShownLines shown={linesOf(shown.lines)} />
                </div>
            </details>
        </section>
    );
}
