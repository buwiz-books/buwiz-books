import { useState } from 'react';
import { BOX, EDGE } from '@/components/act/Blank';
import { useFocusAfterPress } from '@/components/act/QuestionCard';
import { NEW_LINE, type List, type OfferedShop } from '@/components/evening/Boxes';
import { AskFirst, type Unsaved } from '@/components/evening/RestCard';
import type { Card } from '@/lib/act';
import { useTexts } from '@/lib/texts';
import type { Blanks, Line, OpenNumber, Words } from '@/types/act';

/** Where a number can go, and what the card has then. */
interface Place {
    name: string;
    put: (amount: string) => Partial<Blanks>;
}

/** The lines with one more. It takes the first empty line, and no other line moves. */
function withLine(lines: Line[], line: Line): Line[] {
    const at = lines.findIndex((one) => Object.values(one).every((value) => value === ''));
    return at === -1 ? [...lines, line] : lines.map((one, position) => (position === at ? line : one));
}

/**
 * The places of an evening that can take one more number.
 *
 * Decided: a box that holds a number is not offered, because one tap would take the number in it away. The price is that
 * such a number is changed in its box.
 */
export function usePlacesOfDay(blanks: Blanks, shop: OfferedShop): Place[] {
    const { t } = useTexts();
    const alone = (blank: string, name: string, isOffered = true) =>
        isOffered && blanks[blank] === '' ? [{ name, put: (amount: string) => ({ [blank]: amount }) }] : [];
    const line = (list: List, name: string, filled: Line = {}) => ({
        name,
        put: (amount: string) => ({
            [list]: withLine(blanks[list] as Line[], { ...NEW_LINE[list], ...filled, amount }),
        }),
    });
    const isFree = (place: string) => !(blanks.wallet_in as Line[]).some((one) => one.place === place && one.amount);
    return [
        ...alone('drawer_now', t('In the drawer now'), shop.has_drawer),
        ...shop.places
            .filter(({ id, takes_money: takesMoney }) => takesMoney && isFree(id))
            .map(({ id, name }) => line('wallet_in', name, { place: id })),
        line('paid_out', t('Paid out')),
        line('not_paid', t('Not paid yet')),
        line('old_debts_paid', t('Old debt paid')),
        ...alone('i_took', t('I took'), shop.has_drawer),
        ...alone('stays_for_tomorrow', t('Stays for tomorrow'), shop.has_drawer && shop.has_box),
        line('money_in_no_sale', t('Money in, no sale')),
        ...alone('said_total', t('Total by the register')),
    ];
}

/** The words that filled the card, and what is left to say about them. */
export function SaidWords({
    card,
    words: { text, turn_id: turn, read },
    places,
    onAgain,
    unsaved,
}: {
    card: Card;
    words: Words;
    places: Place[];
    /** Takes the words back into their box. */
    onAgain?: () => void;
    unsaved?: Unsaved;
}) {
    const { t } = useTexts();
    const focus = useFocusAfterPress();
    if (!read) return null;
    const people = Object.values(card.view.blanks).flatMap((value) =>
        Array.isArray(value) ? value.map(({ person }) => person) : [],
    );
    // What the person typed instead is not new any more.
    const newPeople = read.new_people.filter((name, at, all) => people.includes(name) && all.indexOf(name) === at);
    const leftOut = [...read.not_money, ...read.weak];
    return (
        <section aria-label={t('What you said')} className="space-y-3">
            <p
                ref={read.open.length === 0 ? focus.here : undefined}
                tabIndex={-1}
                className="border-l-4 border-slate-300 pl-3 text-base wrap-anywhere whitespace-pre-line focus:outline-none dark:border-slate-700"
            >
                {text}
            </p>
            {!read.is_read && <p className="text-base font-medium">{t('Fill the boxes yourself.')}</p>}
            {newPeople.map((name) => (
                <p key={name} className="text-base font-medium">
                    {t('New person: :name', { name })}
                </p>
            ))}
            {leftOut.length > 0 && (
                <p className="text-sm">{t('Left out: :numbers', { numbers: leftOut.join(', ') })}</p>
            )}
            {read.taken_back.length > 0 && (
                <p className="text-sm">{t('You took back: :numbers', { numbers: read.taken_back.join(', ') })}</p>
            )}
            {read.open.map((open, at) => (
                <WhereDoesItGo
                    key={nameOfOpen(read.open, at)}
                    id={`${turn}.${nameOfOpen(read.open, at)}`}
                    open={open}
                    places={places}
                    here={at === 0 ? focus.here : undefined}
                    onAnswer={(blanks) => {
                        focus.pressed();
                        card.act.answerNumber(at, blanks);
                    }}
                />
            ))}
            {onAgain && !card.view.busy && !card.view.isLocked && (
                <AskFirst
                    label={t('Say it again')}
                    unsaved={unsaved}
                    go={async () => {
                        onAgain();
                        return 'loaded';
                    }}
                />
            )}
        </section>
    );
}

/** The same one while others are answered. A sentence can have a number twice. */
const nameOfOpen = (all: OpenNumber[], at: number) =>
    `${all[at].number.replaceAll(' ', '-')}.${all.slice(0, at).filter(({ number }) => number === all[at].number).length}`;

/** One number that waits. Save stays closed until the person says where it goes. */
function WhereDoesItGo({
    id,
    open: { number, amounts, times },
    places,
    here,
    onAnswer,
}: {
    id: string;
    open: OpenNumber;
    places: Place[];
    here?: (element: HTMLElement | null) => void;
    onAnswer: (blanks: Partial<Blanks>) => void;
}) {
    const { t } = useTexts();
    const [amount, setAmount] = useState(amounts.length === 1 ? amounts[0] : '');
    return (
        <div
            role="group"
            aria-labelledby={`${id}-question`}
            className="space-y-3 rounded-xl border border-amber-300 bg-amber-50 p-4 text-amber-950 dark:border-amber-800 dark:bg-amber-950/40 dark:text-amber-100"
        >
            <p
                id={`${id}-question`}
                ref={here}
                tabIndex={-1}
                className="text-base font-semibold wrap-anywhere focus:outline-none"
            >
                {t('I heard “:number”. Where does it go?', { number })}
            </p>
            {times && <p className="text-base">{t(':count times :each is :total?', { ...times })}</p>}
            {amounts.length > 1 && (
                <div className="flex flex-wrap gap-2">
                    {amounts.map((one) => (
                        <button
                            key={one}
                            type="button"
                            aria-pressed={one === amount}
                            onClick={() => setAmount(one)}
                            className={`${PLACE} tabular-figures`}
                        >
                            {one}
                        </button>
                    ))}
                </div>
            )}
            <input
                id={id}
                aria-label={t('How much?')}
                placeholder={t('How much?')}
                inputMode="decimal"
                autoComplete="off"
                value={amount}
                onChange={(event) => setAmount(event.target.value)}
                className={`${BOX} ${EDGE} tabular-figures text-base`}
            />
            <div className="flex flex-wrap gap-2">
                {places.map(({ name, put }, at) => (
                    <button
                        key={at}
                        type="button"
                        aria-disabled={amount.trim() === ''}
                        onClick={() => amount.trim() !== '' && onAnswer(put(amount.trim()))}
                        className={PLACE}
                    >
                        {name}
                    </button>
                ))}
                <button type="button" onClick={() => onAnswer({})} className={PLACE}>
                    {t('It is no money')}
                </button>
            </div>
        </div>
    );
}

const PLACE =
    'inline-flex min-h-11 items-center rounded-xl border border-slate-300 bg-white px-4 text-base font-medium text-slate-800 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-app-action-primary)] aria-disabled:opacity-60 aria-pressed:border-[var(--color-app-action-primary)] aria-pressed:bg-[var(--color-app-action-primary)] aria-pressed:text-white dark:border-slate-700 dark:bg-slate-950 dark:text-slate-100';
