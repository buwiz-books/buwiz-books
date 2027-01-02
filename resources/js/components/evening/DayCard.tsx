import { Link, usePage } from '@inertiajs/react';
import type { FocusAfterPress } from '@/components/act/QuestionCard';
import { SaveCard, ShownLines, type Loaded } from '@/components/act/SaveCard';
import { Boxes, type NamedPerson, type OfferedShop } from '@/components/evening/Boxes';
import type { Card, Filling } from '@/lib/act';
import { dayInWords } from '@/lib/dayInWords';
import { formatMoney } from '@/lib/money';
import { SaidWords, usePlacesOfDay } from '@/components/evening/SaidWords';
import { AskFirst, ShopAndDay, type Unsaved } from '@/components/evening/RestCard';
import { useTexts } from '@/lib/texts';
import type { Shown } from '@/types/act';
import { workspacePath, type SharedProps } from '@/types/books';

/** The evening of one shop: its boxes, and then its sum. */
export function DayCard({
    card,
    shop,
    people,
    empty,
    isRefused,
    here,
    onAgain,
    unsaved,
}: {
    card: Card;
    shop: OfferedShop;
    people: NamedPerson[];
    empty: Filling;
    isRefused: boolean;
    here: FocusAfterPress['here'];
    /** Takes the words back into their box. It is for a card that they filled. */
    onAgain: () => void;
    /** What that press would take away. */
    unsaved?: Unsaved;
}) {
    const { t } = useTexts();
    const { blanks, words } = card.view;
    const places = usePlacesOfDay(blanks, shop, people);
    return (
        <SaveCard
            card={card}
            title={t('Close the day')}
            empty={empty}
            isRefused={isRefused}
            drawShown={(shown) => <DaySum shown={shown} shopId={shop.id} />}
        >
            <ShopAndDay name={shop.name} day={blanks.day as string} here={here} />
            {words && <SaidWords card={card} words={words} places={places} onAgain={onAgain} unsaved={unsaved} />}
            <Boxes card={card} shop={shop} people={people} />
        </SaveCard>
    );
}

/** Above the card of a day that somebody saved on another phone. */
export function SavedAlready({
    day,
    unsaved,
    onLoad,
}: {
    day: string;
    unsaved?: Unsaved;
    onLoad: () => Promise<Loaded>;
}) {
    const { t, locale } = useTexts();
    return (
        <div className="space-y-3">
            <p role="status" className="rounded-xl bg-slate-100 px-4 py-3 text-base font-medium dark:bg-slate-800">
                {t(':day is saved already. Nothing was changed.', { day: dayInWords(day, locale, 'long') })}
            </p>
            <AskFirst label={t('Load again')} unsaved={unsaved} go={onLoad} />
        </div>
    );
}

/** The sum of the door. No number here is worked out by the page. */
function DaySum({ shown, shopId }: { shown: Shown; shopId: string }) {
    const { workspace } = usePage<SharedProps>().props;
    const { t, locale } = useTexts();
    const money = (amount = '') => formatMoney(amount, shown.currency, { everyDigit: true, hideZeroCentavos: true });
    const paidWith = shown.lines.filter(({ part, side }) => part === 'sales' && side === 'debit');
    const openDays = shown.open_days_before ?? [];
    return (
        <section
            aria-label={t('The sum')}
            className="space-y-3 rounded-xl bg-slate-50 p-4 text-slate-700 dark:bg-slate-950 dark:text-slate-300"
        >
            <div>
                <p className="text-base font-semibold">{t('Sold')}</p>
                <p className="tabular-figures text-4xl font-bold text-slate-900 wrap-anywhere dark:text-slate-100">
                    {money(shown.sold)}
                </p>
                {shown.it_fits && <p className="mt-1 text-base">{t('The same as the register.')}</p>}
                {shown.it_fits === false && (
                    <p className="mt-1 text-base">
                        {t('Gap to the register: :amount', { amount: money(shown.gap ?? '') })}
                    </p>
                )}
            </div>
            <ul className="text-base">
                {paidWith.map((line, position) => (
                    <li key={position} className="flex justify-between gap-3 py-0.5">
                        <span className="min-w-0 wrap-anywhere">{line.person?.name ?? line.account}</span>
                        <span className="tabular-figures shrink-0 font-semibold">{money(line.amount)}</span>
                    </li>
                ))}
            </ul>
            {(shown.saved_earlier ?? []).length > 0 && (
                <p className="text-sm">
                    {t('Saved before:')}{' '}
                    {shown.saved_earlier?.map(({ what, amount }) => `${what} ${money(amount)}`).join(', ')}
                </p>
            )}
            {openDays.length > 0 && (
                <p className="flex flex-wrap items-center gap-x-3 text-sm">
                    {t('Not closed yet:')}
                    {openDays.map((day) => (
                        <Link
                            key={day}
                            href={workspacePath(workspace?.slug ?? '', `/today?shop=${shopId}&day=${day}`)}
                            className="inline-flex min-h-11 items-center font-semibold underline underline-offset-4"
                        >
                            {dayInWords(day, locale, 'long')}
                        </Link>
                    ))}
                </p>
            )}
            <details>
                <summary className="flex min-h-11 cursor-pointer items-center text-base font-medium underline underline-offset-4">
                    {t('Every line')}
                </summary>
                <ShownLines shown={shown} />
            </details>
        </section>
    );
}
