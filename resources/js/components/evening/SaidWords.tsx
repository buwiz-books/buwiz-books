import { useState } from 'react';
import { BOX, EDGE } from '@/components/act/Blank';
import { useFocusAfterPress } from '@/components/act/QuestionCard';
import {
    moneyPlaces,
    NEW_LINE,
    useFullNames,
    type List,
    type NamedPerson,
    type OfferedShop,
} from '@/components/evening/Boxes';
import { AskFirst, type Unsaved } from '@/components/evening/RestCard';
import type { Card } from '@/lib/act';
import { useTexts } from '@/lib/texts';
import type { Blanks, Line, OpenNumber, Words } from '@/types/act';

/** Where a number can go, and what the card has then. */
interface Place {
    name: string;
    put: (amount: string) => Partial<Blanks>;
    /** What the next card has instead, for a number that has no room on this one. */
    next?: (amount: string) => Blanks;
}

/** The places of a number. What the words say comes first, and the others after one more press. */
export interface Offered {
    first: Place[];
    others: Place[];
}

/** A person and a place that the words name for a number, or nothing for one that they do not name. */
interface Named {
    person: string;
    place: string;
    label: string;
}

/**
 * Each person with each place that the words name for a number.
 *
 * Decided: a place that the words name stands on the button, and the drawer then too, because the person sees where the
 * money comes from before they press. The price is one button for each place.
 */
export function useNamed(people: NamedPerson[]) {
    const fullName = useFullNames();
    return ({ known }: OpenNumber, shop: OfferedShop | undefined, withDrawer = false): Named[] => {
        const nameOf = (place: string) => shop?.places.find(({ id }) => id === place)?.name;
        const named = known.places.filter((place) => nameOf(place));
        const drawer = withDrawer && named.length > 0 ? shop?.drawer_id : null;
        const places = [...named, ...(drawer && !named.includes(drawer) ? [drawer] : [])];
        const persons = known.people.map((id) => {
            const person = people.find((one) => one.id === id);
            return { id, name: person ? fullName(person) : id };
        });
        return (persons.length > 0 ? persons : [{ id: '', name: '' }]).flatMap((person) =>
            (places.length > 0 ? places : ['']).map((place) => ({
                person: person.id,
                place,
                label: [person.name, nameOf(place)].filter(Boolean).join(' · '),
            })),
        );
    };
}

const labelled = (...words: Array<string | null>) => words.filter(Boolean).join(' · ');

/** What the person sees first. Without a name in the words there is nothing to pick from, and they see every place. */
const firstIf = ({ known }: OpenNumber, sort: string, first: Place[]) =>
    known.goes_to === sort && known.people.length + known.places.length > 0 ? first : [];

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
export function usePlacesOfDay(
    blanks: Blanks,
    shop: OfferedShop,
    people: NamedPerson[],
): (open: OpenNumber) => Offered {
    const { t } = useTexts();
    const namedBy = useNamed(people);
    const line = (list: List, name: string, filled: Line = {}) => ({
        name,
        put: (amount: string) => ({
            [list]: withLine(blanks[list] as Line[], { ...NEW_LINE[list], ...filled, amount }),
        }),
    });
    const isFree = (place: string) => !(blanks.wallet_in as Line[]).some((one) => one.place === place && one.amount);
    return (open) => {
        const { what, people, places } = open.known;
        // These come from the drawer, which is no place that the words name.
        const drawer = places.length > 0 ? (shop.places.find(({ id }) => id === shop.drawer_id)?.name ?? null) : null;
        const alone = (blank: string, name: string, isOffered = true) =>
            isOffered && blanks[blank] === '' ? [{ name, put: (amount: string) => ({ [blank]: amount }) }] : [];
        const named = (withDrawer = false) => namedBy(open, shop, withDrawer);
        const paidOut = (withDrawer = false) =>
            named(withDrawer).map(({ person, place, label }) =>
                line('paid_out', labelled(t('Paid out'), what, label), { what: what ?? '', person, from: place }),
            );
        // Money comes in to no card. When the words name only such a place, the person picks from the others.
        const taking = moneyPlaces(shop).map(({ id }) => id);
        const allowed = places.filter((place) => taking.includes(place));
        const into = places.length > 0 && allowed.length === 0 ? taking : allowed;
        const cameIn = (withDrawer = false) =>
            namedBy({ ...open, known: { ...open.known, places: into } }, shop, withDrawer);
        const oldDebt = (withDrawer = false) =>
            cameIn(withDrawer).map(({ person, place, label }) =>
                line('old_debts_paid', labelled(t('Old debt paid'), label), { person, place }),
            );
        const notPaid = namedBy({ ...open, known: { ...open.known, places: [] } }, shop).map(({ person, label }) =>
            line('not_paid', labelled(t('Not paid yet'), label), { person }),
        );
        const wallets = shop.places.filter(({ id, takes_money: takesMoney }) => takesMoney && isFree(id));
        const walletsIn = wallets.map(({ id, name }) => line('wallet_in', name, { place: id }));
        const first = [
            ...firstIf(open, 'paid_out', paidOut()),
            ...firstIf(open, 'old_debts_paid', oldDebt()),
            ...(people.length > 0 ? firstIf(open, 'not_paid', notPaid) : []),
            ...firstIf(
                open,
                'wallet_in',
                walletsIn.filter((_, at) => places.includes(wallets[at].id)),
            ),
        ];
        return {
            first,
            others: [
                ...alone('drawer_now', t('In the drawer now'), shop.has_drawer),
                ...walletsIn,
                ...paidOut(true),
                ...notPaid,
                ...oldDebt(true),
                ...alone('i_took', labelled(t('I took'), drawer), shop.has_drawer),
                ...alone('stays_for_tomorrow', t('Stays for tomorrow'), shop.has_drawer && shop.has_box),
                ...cameIn().map(({ person, place, label }) =>
                    line('money_in_no_sale', labelled(t('Money in, no sale'), label), { person, place }),
                ),
                ...alone('said_total', t('Total by the register')),
            ],
        };
    };
}

/**
 * The places of a number on the card of a cost.
 *
 * Decided: a card holds one cost, so a second total waits for a card of its own, which comes as soon as this one is saved.
 * The reason is that each cost has its own receipt and its own Undo. The price is one save for each.
 */
export function usePlacesOfCost(
    blanks: Blanks,
    shop: OfferedShop | undefined,
    people: NamedPerson[],
    emptyNext: Blanks,
): (open: OpenNumber) => Offered {
    const { t } = useTexts();
    const namedBy = useNamed(people);
    return (open) => {
        const { what } = open.known;
        const isNext = blanks.amount !== '';
        const place = ({ person, place, label }: Named): Place => {
            const filled = {
                ...(what && { what }),
                ...(person && { who_got_it: person }),
                ...(place && { paid_from: place }),
            };
            return {
                name: labelled(isNext ? t('The next cost') : t('The cost'), what, label),
                put: (amount) => (isNext ? {} : { ...filled, amount }),
                next: isNext ? (amount) => ({ ...emptyNext, ...filled, amount }) : undefined,
            };
        };
        const first = firstIf(open, 'cost_total', namedBy(open, shop).map(place));
        return { first, others: namedBy(open, shop, true).map(place) };
    };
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
    places: (open: OpenNumber) => Offered;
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
    const waiting = read.waiting ?? [];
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
            {waiting.length > 0 && (
                <p className="tabular-figures text-sm">
                    {t('The next cost: :numbers', {
                        numbers: waiting
                            .map(({ amount, what }) => labelled(amount as string, what as string))
                            .join(', '),
                    })}
                </p>
            )}
            {/* Other words are another turn, so what was typed for a number never goes to one of another text. */}
            {read.open.map((open, at) => (
                <WhereDoesItGo
                    key={`${turn}.${open.name}`}
                    id={`${turn}.${open.name}`}
                    open={open}
                    places={places(open)}
                    here={at === 0 ? focus.here : undefined}
                    onAnswer={(blanks, next) => {
                        focus.pressed();
                        card.act.answerNumber(open.name, blanks, next);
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
    places: Offered;
    here?: (element: HTMLElement | null) => void;
    onAnswer: (blanks: Partial<Blanks>, next?: Blanks) => void;
}) {
    const { t } = useTexts();
    const [amount, setAmount] = useState(amounts.length === 1 ? amounts[0] : '');
    const [isOther, setIsOther] = useState(false);
    const isFirst = places.first.length > 0 && !isOther;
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
                {(isFirst ? places.first : places.others).map(({ name, put, next }, at) => (
                    <button
                        key={at}
                        type="button"
                        aria-disabled={amount.trim() === ''}
                        onClick={() => amount.trim() !== '' && onAnswer(put(amount.trim()), next?.(amount.trim()))}
                        className={PLACE}
                    >
                        {name}
                    </button>
                ))}
                {isFirst && (
                    <button type="button" onClick={() => setIsOther(true)} className={PLACE}>
                        {t('Something else')}
                    </button>
                )}
                <button type="button" onClick={() => onAnswer({})} className={PLACE}>
                    {t('It is no money')}
                </button>
            </div>
        </div>
    );
}

const PLACE =
    'inline-flex min-h-11 items-center rounded-xl border border-slate-300 bg-white px-4 py-2 text-left text-base font-medium text-slate-800 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-app-action-primary)] aria-disabled:opacity-60 aria-pressed:border-[var(--color-app-action-primary)] aria-pressed:bg-[var(--color-app-action-primary)] aria-pressed:text-white dark:border-slate-700 dark:bg-slate-950 dark:text-slate-100';
