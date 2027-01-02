import { useRef, useState } from 'react';
import { Plus } from 'lucide-react';
import {
    type Card,
    BOX,
    EDGE,
    EDGE_WRONG,
    GoneMark,
    Group,
    LABEL,
    Options,
    TextBlank,
    Why,
    idOf,
    whyOfLines,
} from '@/components/act/Blank';
import { filledBlanks, type Filling } from '@/lib/act';
import { dayInWords } from '@/lib/dayInWords';
import { nameKey } from '@/lib/nameKey';
import { useTexts } from '@/lib/texts';
import type { Blanks, Line } from '@/types/act';

export interface Named {
    id: string;
    name: string;
}

export interface NamedPerson extends Named {
    /** What tells people with the same name apart. Nobody else has it. */
    namesake?: { kind: 'customer' | 'vendor' | 'employee' | 'other'; contact: string | null; added_on: string };
}

export interface OfferedPlace extends Named {
    /** Whether a closing takes a number for it. The drawer is counted, and a card is a debt. */
    takes_money: boolean;
    is_wallet: boolean;
}

export interface OfferedShop extends Named {
    drawer_id: string | null;
    has_drawer: boolean;
    has_box: boolean;
    places: OfferedPlace[];
}

export interface Evening {
    shop: string;
    day: string;
    /** Unknown: the door did not show the day, and `why` says what it said. */
    state: 'open' | 'saved' | 'rest' | 'unknown';
    why?: string;
    /** What the one invoice for the small sales of a saved day says, where the country wants one. */
    one_invoice: string | null;
    /** The save that this is the state of. Only a saved day has one. */
    receipt_id: string | null;
    /** The day that the shop has now, by the clock of the door. */
    shop_today: string;
}

export const NEW_LINE = {
    paid_out: { what: '', amount: '', person: '', from: '' },
    wallet_in: { place: '', amount: '' },
    not_paid: { person: '', amount: '' },
    old_debts_paid: { person: '', amount: '', place: '' },
    money_in_no_sale: { why: '', amount: '', person: '', place: '' },
    owed_to_us: { person: '', amount: '' },
    we_owe: { person: '', what: '', amount: '' },
    deposits: { person: '', amount: '' },
} satisfies Record<string, Line>;
export type List = keyof typeof NEW_LINE;

/**
 * Which fields of a line the door asks for, by the table "What a line needs" in section 9 of
 * `docs/plans/blueprint/steps/step-1.md`. Without a drawer each line has to name its place.
 */
export function isRequired(list: List, blank: string, line: Line, hasDrawer: boolean): boolean {
    if (blank === 'amount') return true;
    switch (list) {
        case 'paid_out':
            return blank === 'what' || (blank === 'from' && !hasDrawer);
        case 'wallet_in':
            return blank === 'place';
        case 'not_paid':
        case 'owed_to_us':
        case 'deposits':
            return blank === 'person';
        case 'we_owe':
            return blank === 'person' || blank === 'what';
        case 'old_debts_paid':
            return blank === 'person' || (blank === 'place' && !hasDrawer);
        case 'money_in_no_sale':
            return (
                blank === 'why' ||
                (blank === 'person' && ['deposit', 'borrowed'].includes(line.why)) ||
                (blank === 'place' && !hasDrawer)
            );
    }
}

/** The boxes as a fresh page shows them. */
export function emptyEvening(
    { shop, day }: Pick<Evening, 'shop' | 'day'>,
    { has_drawer: hasDrawer }: OfferedShop,
): Filling {
    return {
        blanks: {
            shop,
            day,
            drawer_start: '',
            drawer_now: '',
            paid_out: hasDrawer ? [NEW_LINE.paid_out] : [],
            wallet_in: [],
            not_paid: [],
            old_debts_paid: [],
            i_took: '',
            money_in_no_sale: [],
            said_total: '',
            stays_for_tomorrow: '',
        },
        filledFrom: '',
    };
}

export const moneyPlaces = ({ places, drawer_id: drawerId }: OfferedShop) =>
    places.filter((place) => place.takes_money || place.id === drawerId);

/**
 * Whether nothing is on a card of the evening: no box and no line of a closing holds anything, a fix changes nothing, and
 * "We were closed" has only the choice that it begins with.
 *
 * Decided: both cards ask only this, and never whether somebody pressed on them, because a press leaves nothing that the
 * person would miss. The price is that "We were closed" for only this day is pressed again after a reload.
 */
export function isEmptyEvening(blanks: Blanks): boolean {
    return filledBlanks(blanks).every(
        (name) =>
            name === 'shop' ||
            name === 'day' ||
            (name === 'how_often' && blanks.how_often === 'once') ||
            // The answer about a sale that is not there.
            (name === 'is_inside' && !blanks.sale_after),
    );
}

export const ADD =
    'inline-flex min-h-11 items-center gap-1 rounded-xl border border-dashed border-slate-400 px-3 text-sm font-medium text-slate-700 hover:bg-slate-100 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-app-action-primary)] disabled:opacity-60 dark:border-slate-600 dark:text-slate-200 dark:hover:bg-slate-800';

/**
 * The boxes of one evening.
 *
 * Decided: what most evenings have is in sight, and the rest opens with one tap, because a short card is filled faster.
 * The price is that a person looks for the register under "Something else" the first time.
 *
 * Decided: the box for what stays is empty and has no number filled in, because that number is often what the drawer began
 * with, and the person counts first. The price is that Jen types it each evening.
 */
export function Boxes({
    card,
    shop,
    people,
    saved = {},
}: {
    card: Card;
    shop: OfferedShop;
    people: NamedPerson[];
    /** The numbers that stand while their box is empty: the saved ones, under a fix. */
    saved?: Blanks;
}) {
    const { t } = useTexts();
    const { blanks, busy } = card.view;
    const [hasTotal, setHasTotal] = useState(false);
    const [showsRare, setShowsRare] = useState(false);
    /** The line that was just added takes the focus. */
    const added = useRef('');
    const lines = (list: List) => blanks[list] as Line[];

    const wallets = shop.places.filter((place) => place.is_wallet);
    const otherPlaces = shop.places.filter((place) => place.takes_money && !place.is_wallet);
    const isOfWallet = (line: Line) => wallets.some(({ id }) => id === line.place);
    const isPaidElsewhere = lines('wallet_in').some((line) => !isOfWallet(line));
    const money = moneyPlaces(shop);
    const whyIn = [
        { id: 'owner_put', name: t('I put it in') },
        { id: 'deposit', name: t('Deposit') },
        { id: 'borrowed', name: t('Borrowed') },
    ];
    const groups: Array<{ list: List; label: string; isHere: boolean; isRare?: boolean }> = [
        { list: 'not_paid', label: t('Not paid yet'), isHere: lines('not_paid').length > 0 },
        { list: 'old_debts_paid', label: t('Old debt paid'), isHere: lines('old_debts_paid').length > 0 },
        { list: 'paid_out', label: t('Paid out'), isHere: lines('paid_out').length > 0 },
        {
            list: 'wallet_in',
            label: t('Paid into another place'),
            isHere: isPaidElsewhere || otherPlaces.length === 0,
            isRare: true,
        },
        {
            list: 'money_in_no_sale',
            label: t('Money in, no sale'),
            isHere: lines('money_in_no_sale').length > 0,
            isRare: true,
        },
    ];
    const add = (list: List) => {
        if (busy) return;
        added.current = `${list}.${lines(list).length}`;
        card.act.change({ [list]: [...lines(list), NEW_LINE[list]] });
    };
    const list = { card, people, added, hasDrawer: shop.has_drawer, saved, onAdd: add };
    const placeholderOf = (name: string) => saved[name] as string | undefined;
    const words = { what: t('What for?'), person: t('Who?') };

    return (
        <>
            <People id={idOf(card, 'people')} people={people} />
            {card.act.hasBox('drawer_start') && (
                <TextBlank card={card} name="drawer_start" label={t('In the drawer this morning')} kind="money" />
            )}
            {(shop.has_drawer || card.act.hasBox('drawer_now')) && (
                <TextBlank
                    card={card}
                    name="drawer_now"
                    label={t('In the drawer now')}
                    kind="money"
                    isBig
                    placeholder={placeholderOf('drawer_now')}
                />
            )}
            <div>
                <div className="grid grid-cols-2 items-end gap-3 has-[[role=alert]]:items-start">
                    {wallets.map((place) => (
                        <WalletBox key={place.id} card={card} place={place} saved={(saved.wallet_in ?? []) as Line[]} />
                    ))}
                    {(shop.has_drawer || card.act.hasBox('i_took')) && (
                        <TextBlank
                            card={card}
                            name="i_took"
                            label={t('I took')}
                            kind="money"
                            placeholder={placeholderOf('i_took')}
                        />
                    )}
                    {((shop.has_drawer && shop.has_box) || card.act.hasBox('stays_for_tomorrow')) && (
                        <TextBlank
                            card={card}
                            name="stays_for_tomorrow"
                            label={t('Stays for tomorrow')}
                            kind="money"
                            placeholder={placeholderOf('stays_for_tomorrow')}
                        />
                    )}
                    {(hasTotal || card.act.hasBox('said_total')) && (
                        <TextBlank
                            card={card}
                            name="said_total"
                            label={t('Total by the register')}
                            kind="money"
                            placeholder={placeholderOf('said_total')}
                        />
                    )}
                </div>
                {!isPaidElsewhere && <Why id={idOf(card, 'wallet_in')} why={whyOfLines(card, 'wallet_in').whole} />}
            </div>
            {lines('paid_out').length > 0 && (
                <LinesBlank
                    {...list}
                    name="paid_out"
                    label={t('Paid out')}
                    first={{ blank: 'what', label: words.what }}
                    more={[
                        { blank: 'person', label: words.person },
                        { blank: 'from', label: t('Paid from'), isPlace: true, options: shop.places },
                    ]}
                />
            )}
            {lines('not_paid').length > 0 && (
                <LinesBlank
                    {...list}
                    name="not_paid"
                    label={t('Not paid yet')}
                    first={{ blank: 'person', label: words.person }}
                />
            )}
            {lines('old_debts_paid').length > 0 && (
                <LinesBlank
                    {...list}
                    name="old_debts_paid"
                    label={t('Old debt paid')}
                    first={{ blank: 'person', label: words.person }}
                    more={[{ blank: 'place', label: t('Paid into'), isPlace: true, options: money }]}
                />
            )}
            {isPaidElsewhere && (
                <LinesBlank
                    {...list}
                    name="wallet_in"
                    label={t('Paid into another place')}
                    first={{ blank: 'place', label: t('Which place?'), options: otherPlaces }}
                    isHidden={isOfWallet}
                />
            )}
            {lines('money_in_no_sale').length > 0 && (
                <LinesBlank
                    {...list}
                    name="money_in_no_sale"
                    label={t('Money in, no sale')}
                    first={{ blank: 'why', label: t('Why?'), options: whyIn }}
                    more={[
                        { blank: 'person', label: words.person },
                        { blank: 'place', label: t('Paid into'), isPlace: true, options: money },
                    ]}
                />
            )}
            <div className="flex flex-wrap gap-2">
                {groups.map(
                    ({ list: name, label, isHere, isRare }) =>
                        !isHere &&
                        (!isRare || showsRare) && (
                            <button key={name} type="button" onClick={() => add(name)} className={ADD}>
                                <Plus aria-hidden className="size-4" />
                                {label}
                            </button>
                        ),
                )}
                {showsRare && !hasTotal && !card.act.hasBox('said_total') && (
                    <button type="button" onClick={() => setHasTotal(true)} className={ADD}>
                        <Plus aria-hidden className="size-4" />
                        {t('Total by the register')}
                    </button>
                )}
                {!showsRare && (
                    <button type="button" onClick={() => setShowsRare(true)} className={ADD}>
                        <Plus aria-hidden className="size-4" />
                        {t('Something else')}
                    </button>
                )}
            </div>
        </>
    );
}

/** The names that a field for a person offers. */
export function People({ id, people }: { id: string; people: NamedPerson[] }) {
    return (
        <datalist id={id}>
            {people.map(({ id, name }) => (
                <option key={id} value={name} />
            ))}
        </datalist>
    );
}

const isId = (value: string, people: NamedPerson[]) => people.some(({ id }) => id === value);
const LOOKS_LIKE_ID = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i;

/** The line holds the ID of a person who is not offered any more. */
const isGonePerson = (value: string, people: NamedPerson[]) => LOOKS_LIKE_ID.test(value) && !isId(value, people);

/** A line holds a typed name, or the ID of a person who was chosen among namesakes. */
function nameOf(value: string, people: NamedPerson[]): string {
    return people.find(({ id }) => id === value)?.name ?? (isGonePerson(value, people) ? '' : value);
}

function namesakesOf(value: string, people: NamedPerson[]): NamedPerson[] {
    const key = nameKey(nameOf(value, people));
    return people.filter(({ namesake, name }) => namesake && nameKey(name) === key);
}

/** The name of a person, and for namesakes what the list of people says beside it. */
export function useFullNames() {
    const { t, locale } = useTexts();
    const kinds = { customer: t('Customer'), vendor: t('Supplier'), employee: t('Employee'), other: t('Other') };
    return ({ name, namesake }: NamedPerson) => {
        if (!namesake) return name;
        const added = () => t('added :day', { day: dayInWords(namesake.added_on, locale, 'long') });
        return [name, kinds[namesake.kind], namesake.contact ?? added()].join(' · ');
    };
}

/** The number of one wallet. It is a line of `wallet_in` only while it holds something. */
function WalletBox({ card, place, saved }: { card: Card; place: OfferedPlace; saved: Line[] }) {
    const { blanks, busy } = card.view;
    const lines = blanks.wallet_in as Line[];
    const position = lines.findIndex((line) => line.place === place.id);
    const line = lines.at(position === -1 ? lines.length : position);
    const change = (amount: string) => {
        const filled = { place: place.id, amount };
        const all = line ? lines.map((other) => (other === line ? filled : other)) : [...lines, filled];
        card.act.change({ wallet_in: all.filter((other) => other !== filled || amount !== '') });
    };
    const { whole, at } = whyOfLines(card, 'wallet_in');
    // The box is its line, whatever the door says of that line.
    const why = line && at(position);
    const isWrong = Boolean(why ?? whole);
    const id = idOf(card, `wallet-${place.id}`);
    return (
        <div>
            <label htmlFor={id} className={`${LABEL} wrap-anywhere`}>
                {place.name}
            </label>
            <input
                id={id}
                inputMode="decimal"
                autoComplete="off"
                placeholder={saved.find((line) => line.place === place.id)?.amount}
                value={line?.amount ?? ''}
                readOnly={busy}
                onChange={(event) => change(event.target.value)}
                aria-invalid={isWrong}
                aria-describedby={why ? `${id}-why` : undefined}
                className={`${BOX} ${isWrong ? EDGE_WRONG : EDGE} text-base`}
            />
            <Why id={id} why={why} />
        </div>
    );
}

interface Blank {
    blank: string;
    label: string;
    isPlace?: boolean;
    options?: Named[];
}

interface LinesProps {
    card: Card;
    people: NamedPerson[];
    name: List;
    label: string;
    /** What stands beside the amount. */
    first: Blank;
    /** What most lines do not need. */
    more?: Blank[];
    hasDrawer: boolean;
    added: { current: string };
    saved: Blanks;
    isHidden?: (line: Line) => boolean;
    onAdd: (list: List) => void;
}

/**
 * The lines of one list.
 *
 * Decided: a line that is empty again is no line for the door, so there is no button to take one out. The price is an
 * empty line on the card.
 */
export function LinesBlank({
    card,
    people,
    name,
    label,
    first,
    more = [],
    hasDrawer,
    added,
    saved,
    isHidden,
    onAdd,
}: LinesProps) {
    const { t } = useTexts();
    const [isWide, setIsWide] = useState(false);
    const lines = card.view.blanks[name] as Line[];
    const { whole, at } = whyOfLines(card, name);
    const savedLines = (saved[name] ?? []) as Line[];
    const isShown = (line: Line, position: number, { blank }: Blank) =>
        isWide || isRequired(name, blank, line, hasDrawer) || card.act.hasBox(`${name}.${position}.${blank}`);
    const change = (position: number, blank: string, value: string) =>
        card.act.change({
            [name]: lines.map((line, at) => (at === position ? { ...line, [blank]: value } : line)),
        });
    const cell = (line: Line, position: number, blank: Blank) => {
        return (
            <Cell
                key={blank.blank}
                id={idOf(card, `${name}.${position}.${blank.blank}`)}
                peopleId={idOf(card, 'people')}
                blank={blank}
                people={people}
                value={line[blank.blank] ?? ''}
                standing={savedLines.at(position)?.[blank.blank]}
                // A saved number belongs to its place, and another place has a line of its own.
                isFixed={name === 'wallet_in' && blank === first && position < savedLines.length}
                isReadOnly={card.view.busy}
                why={at(position, blank.blank)}
                isWrong={whole !== undefined}
                none={blank.isPlace && hasDrawer ? t('The drawer') : blank.label}
                focusWhenAdded={(element) => {
                    if (!element || added.current !== `${name}.${position}` || blank !== first) return;
                    added.current = '';
                    element.focus();
                }}
                onChange={(value) => change(position, blank.blank, value)}
            />
        );
    };
    return (
        <Group id={idOf(card, name)} label={label} why={whole}>
            <ul className="w-full space-y-2">
                {lines.map((line, position) => {
                    if (isHidden?.(line)) return null;
                    const others = more.filter((blank) => isShown(line, position, blank));
                    return (
                        <li key={position} className="grid grid-cols-[minmax(0,1fr)_7rem] items-start gap-2">
                            {cell(line, position, first)}
                            {cell(line, position, { blank: 'amount', label: t('Amount') })}
                            {others.length > 0 && (
                                <div className="col-span-2 grid grid-cols-2 gap-2 pb-2">
                                    {others.map((blank) => cell(line, position, blank))}
                                </div>
                            )}
                        </li>
                    );
                })}
            </ul>
            <button type="button" onClick={() => onAdd(name)} className={ADD} aria-label={`${t('Add')}: ${label}`}>
                <Plus aria-hidden className="size-4" />
                {t('Add')}
            </button>
            {lines.some((line, position) => more.some((blank) => !isShown(line, position, blank))) && (
                <button
                    type="button"
                    onClick={() => setIsWide(true)}
                    aria-label={`${t('More')}: ${label}`}
                    className="inline-flex min-h-11 items-center px-3 text-base font-medium text-slate-700 underline underline-offset-4 focus-visible:outline-2 focus-visible:outline-[var(--color-app-action-primary)] disabled:opacity-60 dark:text-slate-300"
                >
                    {t('More')}
                </button>
            )}
        </Group>
    );
}

/** One field of a line, and the sentence of the door about it. */
function Cell({ why, isWrong, ...field }: Omit<FieldProps, 'look'> & { why?: string; isWrong: boolean }) {
    const id = field.id;
    const look = `${BOX} text-base ${why || isWrong ? EDGE_WRONG : EDGE}`;
    return (
        <div className="min-w-0">
            <Field {...field} look={look} whyId={why && `${id}-why`} />
            <Why id={id} why={why} />
        </div>
    );
}

interface FieldProps {
    id: string;
    /** The list of names on its card. */
    peopleId: string;
    blank: Blank;
    people: NamedPerson[];
    value: string;
    /** What counts while the field is empty. */
    standing?: string;
    isFixed: boolean;
    /** What an empty choice says. */
    none: string;
    isReadOnly: boolean;
    look: string;
    whyId?: string;
    focusWhenAdded: (element: HTMLElement | null) => void;
    onChange: (value: string) => void;
}

function Field({
    id,
    peopleId,
    blank,
    people,
    value,
    standing = '',
    isFixed,
    none,
    isReadOnly,
    look,
    whyId,
    focusWhenAdded,
    onChange,
}: FieldProps) {
    const { t } = useTexts();
    const nameFully = useFullNames();
    if (blank.options) {
        return (
            <select
                id={id}
                ref={focusWhenAdded}
                aria-label={blank.label}
                aria-invalid={Boolean(whyId)}
                aria-describedby={whyId}
                disabled={isFixed}
                value={value}
                onChange={(event) => onChange(event.target.value)}
                className={look}
            >
                <Options id={id} value={value} none={none} options={blank.options} />
            </select>
        );
    }
    const isMoney = blank.blank === 'amount';
    const isPerson = blank.blank === 'person';
    const isGone = isPerson && isGonePerson(value, people);
    const input = (
        <input
            id={id}
            ref={focusWhenAdded}
            aria-label={blank.label}
            aria-invalid={Boolean(whyId)}
            aria-describedby={[isGone && `${id}-gone`, whyId].filter(Boolean).join(' ') || undefined}
            placeholder={isGone ? undefined : (isPerson ? nameOf(standing, people) : standing) || blank.label}
            inputMode={isMoney ? 'decimal' : undefined}
            list={isPerson ? peopleId : undefined}
            autoComplete="off"
            value={isPerson ? nameOf(value, people) : value}
            readOnly={isReadOnly}
            onChange={(event) => onChange(event.target.value)}
            // The field is empty already, so only the key says that the person empties it.
            onKeyDown={(event) => {
                if (isGone && !isReadOnly && ['Backspace', 'Delete'].includes(event.key)) onChange('');
            }}
            className={look}
        />
    );
    if (!isPerson) return input;
    const namesakes = namesakesOf(value, people);
    return (
        <div className="min-w-0 space-y-2">
            <div className="relative">
                {input}
                {isGone && <GoneMark id={id} value={value} as="text" />}
            </div>
            {namesakes.length > 1 && (
                <select
                    id={`${id}.which`}
                    aria-label={t('Which one?')}
                    value={isId(value, people) ? value : ''}
                    onChange={(event) => onChange(event.target.value || nameOf(value, people))}
                    className={look}
                >
                    <option value="">{t('Which one?')}</option>
                    {namesakes.map((person) => (
                        <option key={person.id} value={person.id}>
                            {nameFully(person)}
                        </option>
                    ))}
                </select>
            )}
        </div>
    );
}
