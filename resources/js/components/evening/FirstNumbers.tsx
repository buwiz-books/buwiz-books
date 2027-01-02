import { useEffect, useRef } from 'react';
import { Plus } from 'lucide-react';
import {
    BOX,
    EDGE,
    EDGE_WRONG,
    Group,
    idOf,
    LABEL,
    TextBlank,
    Why,
    whyOfLines,
    type Card,
} from '@/components/act/Blank';
import { SaveCard, ShownLines, type Loaded } from '@/components/act/SaveCard';
import { SavedCard } from '@/components/act/SavedCard';
import {
    ADD,
    LinesBlank,
    moneyPlaces,
    NEW_LINE,
    People,
    type List,
    type Named,
    type NamedPerson,
    type OfferedShop,
} from '@/components/evening/Boxes';
import { filledBlanks, useCard, type Filling } from '@/lib/act';
import { PAGE_WAIT_MS, WAIT_MS, type PageAnswer } from '@/lib/askPage';
import { dayInWords } from '@/lib/dayInWords';
import { useTexts } from '@/lib/texts';
import type { Blanks, Line, Shown } from '@/types/act';

/** The first numbers of a shop that stand now, as their receipt has them. */
export interface LoadedStart {
    shop: string;
    shop_today: string;
    receipt: string | null;
    blanks: Record<string, string | Array<Record<string, string>>> | null;
}

/** What the card of the first numbers shows and offers. */
export interface FirstValues {
    starts: LoadedStart[];
    shops: OfferedShop[];
    people: NamedPerson[];
}

const LISTS = ['owed_to_us', 'we_owe', 'deposits'] as const satisfies List[];

/**
 * These lines with one for each place of money that the shop has now. A line never moves.
 *
 * Decided: an empty box of a place that is not offered any more is no line for the door, because the door refuses that
 * place. The price is an empty box that stays on the card.
 */
function withPlacesOf(shop: OfferedShop, lines: Line[]): Line[] {
    const offered = moneyPlaces(shop).map(({ id }) => id);
    const isHere = (id: string) => lines.some(({ place }) => place === id);
    return [
        ...lines.map((line) => (line.amount || offered.includes(line.place) ? line : { place: '', amount: '' })),
        ...offered.filter((id) => !isHere(id)).map((place) => ({ place, amount: '' })),
    ];
}

/**
 * The numbers that stand, in the boxes of this shop: one for each place of money, also an empty one.
 *
 * Decided: a place that is not offered any more keeps its box while its number stands, because a save without it would
 * take the number out. The price is that the door refuses it until the person clears it. Cleared, it is an empty line.
 */
function fillingOf({ shop_today: today, receipt, blanks }: LoadedStart, shop: OfferedShop): Filling {
    const linesOf = (name: string) => (blanks?.[name] ?? []) as Line[];
    const saved = linesOf('places');
    const offered = withPlacesOf(shop, []).map(({ place }) => place);
    const known = saved.filter(({ amount }) => amount).map(({ place }) => place);
    return {
        blanks: {
            shop: shop.id,
            first_day: (blanks?.first_day as string | undefined) ?? today,
            places: [...new Set([...offered, ...known])].map((place) => ({
                place,
                amount: saved.find((line) => line.place === place)?.amount ?? '',
            })),
            ...Object.fromEntries(
                LISTS.map((name) => [name, linesOf(name).map((line) => ({ ...NEW_LINE[name], ...line }))]),
            ),
        },
        filledFrom: receipt ?? '',
    };
}

/** Whether nobody wrote a number or a name. The places and the first day are there from the beginning. */
function isEmptyStart(blanks: Blanks): boolean {
    return filledBlanks(blanks).every((name) => /^(shop|first_day|places\.\d+\.place)$/.test(name));
}

/** What the shop has on its first day: the money in each place, who owes it, what it owes, and deposits. */
export function FirstNumbers({
    start,
    shop,
    people,
    ask,
}: {
    start: LoadedStart;
    shop: OfferedShop;
    people: NamedPerson[];
    /** Asks for what stands now. */
    ask: (waitMs: number) => Promise<PageAnswer<{ first: FirstValues }>>;
}) {
    const { t, locale } = useTexts();
    // Who does not choose a shop has the card of each shop on the page.
    const card = { ...useCard('start.numbers', fillingOf(start, shop), shop.id, isEmptyStart), of: shop.id };
    const added = useRef('');
    const { blanks, busy, isLocked, says } = card.view;
    useEffect(() => card.act.renew(fillingOf(start, shop)), [start, shop]);
    // A card in work keeps what was typed and gets a box for each new place.
    const isFree = !busy && !isLocked && says?.kind !== 'saved';
    useEffect(() => {
        const lines = card.act.view.blanks.places as Line[];
        const places = withPlacesOf(shop, lines);
        const isSame = JSON.stringify(places) === JSON.stringify(lines);
        if (isFree && !card.act.isUntouched && !isSame) card.act.change({ places });
    }, [shop, isFree, blanks.places]);

    // The card of this shop can go and come back, and then it shows what the page knows.
    const saved = says?.kind === 'saved' ? says : undefined;
    useEffect(() => {
        if (saved) void ask(saved.isPressed ? WAIT_MS : PAGE_WAIT_MS);
    }, [saved?.receipt]);

    const loadAgain = async (onLoaded: (filling: Filling) => void): Promise<Loaded> => {
        const answer = await ask(WAIT_MS);
        if (answer.kind !== 'values') return answer.kind;
        const { starts, shops } = answer.values.first;
        const now = starts.find((other) => other.shop === shop.id);
        const shopNow = shops.find(({ id }) => id === shop.id);
        if (!now || !shopNow) return 'none';
        onLoaded(fillingOf(now, shopNow));
        return 'loaded';
    };

    if (saved) {
        return (
            <SavedCard
                saved={saved}
                title={t('First numbers')}
                detail={`${shop.name} · ${dayInWords(String(saved.receipt.blanks.first_day), locale)}`}
                hasUndo
                // What was typed is saved nowhere then, so it stays for the next card.
                onUndone={() => {
                    card.act.takeBack();
                    void ask(WAIT_MS);
                }}
                nextLabel={t('Change these numbers')}
                // Typed numbers go on from nothing, because their save was taken back. So the card sees what stands by now.
                onNext={() => loadAgain((now) => card.act.next(now))}
            />
        );
    }

    const add = (name: (typeof LISTS)[number]) => {
        if (busy) return;
        const lines = blanks[name] as Line[];
        added.current = `${name}.${lines.length}`;
        card.act.change({ [name]: [...lines, NEW_LINE[name]] });
    };
    const who = { blank: 'person', label: t('Who?') };
    const lists = [
        { name: 'owed_to_us', label: t('Who owes you?'), more: [] },
        { name: 'we_owe', label: t('What do you owe?'), more: [{ blank: 'what', label: t('What for?') }] },
        { name: 'deposits', label: t('Deposits that you hold'), more: [] },
    ] as const;
    const isHere = (name: List) => (blanks[name] as Line[]).length > 0;
    return (
        <SaveCard
            card={card}
            title={t('First numbers')}
            empty={fillingOf(start, shop)}
            onLoadAgain={() => loadAgain((now) => card.act.load(now))}
            whenChanged={t('These numbers were changed. Load them again.')}
            drawShown={(shown) => <StartSum shown={shown} />}
        >
            <div>
                <p className="text-xl font-bold">{t('First numbers')}</p>
                <p className="text-base text-slate-600 wrap-anywhere dark:text-slate-400">{shop.name}</p>
            </div>
            <People id={idOf(card, 'people')} people={people} />
            <TextBlank card={card} name="first_day" label={t('First day')} kind="day" />
            <Places card={card} places={shop.places} />
            {lists.map(
                ({ name, label, more }) =>
                    isHere(name) && (
                        <LinesBlank
                            key={name}
                            card={card}
                            people={people}
                            name={name}
                            label={label}
                            first={who}
                            more={[...more]}
                            hasDrawer={shop.has_drawer}
                            added={added}
                            saved={{}}
                            onAdd={() => add(name)}
                        />
                    ),
            )}
            <div className="flex flex-wrap gap-2">
                {lists.map(
                    ({ name, label }) =>
                        !isHere(name) && (
                            <button key={name} type="button" onClick={() => add(name)} className={ADD}>
                                <Plus aria-hidden className="size-4" />
                                {label}
                            </button>
                        ),
                )}
            </div>
        </SaveCard>
    );
}

function Places({ card, places }: { card: Card; places: Named[] }) {
    const { t } = useTexts();
    const lines = card.view.blanks.places as Line[];
    const { whole, at } = whyOfLines(card, 'places');
    return (
        <Group id={idOf(card, 'places')} label={t('What is in each place?')} why={whole}>
            <div className="grid w-full grid-cols-2 items-end gap-3 has-[[role=alert]]:items-start">
                {lines.map((line, position) => {
                    const id = idOf(card, `places.${position}.amount`);
                    const why = at(position);
                    return (
                        <div key={position}>
                            <label htmlFor={id} className={`${LABEL} wrap-anywhere`}>
                                {places.find((place) => place.id === line.place)?.name ?? t('Not offered any more')}
                            </label>
                            <input
                                id={id}
                                inputMode="decimal"
                                autoComplete="off"
                                value={line.amount}
                                readOnly={card.view.busy}
                                onChange={(event) => {
                                    const changed = { ...line, amount: event.target.value };
                                    card.act.change({
                                        places: lines.map((other) => (other === line ? changed : other)),
                                    });
                                }}
                                aria-invalid={Boolean(why ?? whole)}
                                aria-describedby={why ? `${id}-why` : undefined}
                                className={`${BOX} ${(why ?? whole) ? EDGE_WRONG : EDGE} text-base`}
                            />
                            <Why id={id} why={why} />
                        </div>
                    );
                })}
            </div>
        </Group>
    );
}

/** The entry of the first numbers, and what nobody knows yet. An empty amount is never a 0. */
function StartSum({ shown }: { shown: Shown }) {
    const { t } = useTexts();
    const unknown = shown.not_known_yet ?? [];
    return (
        <div className="space-y-3">
            <ShownLines shown={shown} />
            {unknown.length > 0 && (
                <p className="text-base wrap-anywhere">
                    {t('Not known yet:')} {unknown.join(', ')}
                </p>
            )}
        </div>
    );
}
