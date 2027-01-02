import type { Card } from '@/components/act/Blank';
import type { NamedPerson, OfferedShop } from '@/components/evening/Boxes';
import { filledBlanks, type Filling } from '@/lib/act';
import type { Blanks, DayNumbers, DayShown, Line } from '@/types/act';

const LISTS = ['paid_out', 'wallet_in', 'not_paid', 'old_debts_paid', 'money_in_no_sale'] as const;
type List = (typeof LISTS)[number];
const isList = (name: string): name is List => LISTS.some((list) => list === name);
/** The blanks that are a choice. An empty place is the drawer of the day, when it counted one. */
const PLACES = ['from', 'place'];
const CHOICES = [...PLACES, 'why'];

/** A fix that changes nothing yet. `under` is the saved day that its boxes show. */
export function emptyFix({ shop, day }: { shop: string; day: string }, under?: DayShown): Filling {
    return { blanks: { shop, day }, filledFrom: '', under };
}

/**
 * The shop as it was on the saved day, with the places and the people of that day also when they are not offered now.
 *
 * Decided: "The drawer" is the drawer that the day counted, because the door fixes the day with that one. The price is
 * that a drawer which the shop got later stands there by its name.
 */
export function asOnTheDay(shop: OfferedShop, people: NamedPerson[], numbers: DayNumbers, drawerId: string | null) {
    const { costs, wallet_in, not_paid, old_debts_paid, money_in_no_sale } = numbers;
    const lines = [...not_paid, ...old_debts_paid, ...money_in_no_sale];
    const withAll = <One extends { id: string; name: string }>(
        offered: One[],
        ofTheDay: Array<{ id: string | null; name: string } | null | undefined>,
        more: Omit<One, 'id' | 'name'>,
    ) => {
        const all = [...offered];
        for (const one of ofTheDay) {
            const { id, name } = one ?? {};
            if (id && name && !all.some((other) => other.id === id)) all.push({ ...more, id, name } as One);
        }
        return all;
    };
    const places = [...costs, ...wallet_in, ...lines].map(({ place }) => place);
    // The empty choice "The drawer" is the one of the day.
    const isPlace = (place?: { id: string | null } | null) => place?.id !== drawerId;
    return {
        shop: {
            ...shop,
            has_drawer: numbers.drawer_now !== null,
            has_box: shop.has_box || (numbers.to_box ?? '0') !== '0',
            places: withAll(shop.places.filter(isPlace), places.filter(isPlace), {
                takes_money: true,
                is_wallet: false,
            }),
        },
        people: withAll(
            people,
            [...costs, ...lines].map(({ person }) => person),
            {},
        ),
    };
}

/** The saved numbers as the boxes of a closing have them. Everything that stays is an empty box there too. */
export function savedBoxes(numbers: DayNumbers, drawerId: string | null): Blanks {
    const { drawer_now: drawer, stays_for_tomorrow: stays, i_took: took } = numbers;
    const placeOf = (place?: { id: string | null } | null) => (place?.id === drawerId ? '' : (place?.id ?? ''));
    const lineOf = ({ line, person, amount, place }: DayNumbers['not_paid'][number]) => ({
        line: line ?? '',
        person: person?.id ?? '',
        amount,
        place: placeOf(place),
    });
    return {
        drawer_now: drawer ?? '',
        i_took: took === '0' ? '' : took,
        stays_for_tomorrow: stays === drawer ? '' : (stays ?? ''),
        said_total: numbers.said_total ?? '',
        paid_out: numbers.costs.map(({ line, what, amount, person, place }) => ({
            line: line ?? '',
            what,
            amount,
            person: person?.id ?? '',
            from: placeOf(place),
        })),
        wallet_in: numbers.wallet_in.map(({ place, amount }) => ({ place: place.id ?? '', amount })),
        not_paid: numbers.not_paid.map(lineOf),
        old_debts_paid: numbers.old_debts_paid.map(lineOf),
        money_in_no_sale: numbers.money_in_no_sale.map((line) => ({ ...lineOf(line), why: line.why ?? '' })),
    };
}

/**
 * The card of a fix for the boxes of a closing: they show the saved numbers, and the card holds only what the person
 * changed, as `day.fix` takes it.
 *
 * Decided: a saved line that did not change is an empty line of the card, because the door counts it and reads nothing in
 * it, so a sentence about a line finds its place. The price is a few empty lines in the request.
 *
 * Decided: a choice shows exactly what is sent. So "The drawer" goes with the ID of the drawer of the day, and an empty
 * choice without one goes back to the saved one. The price is that a choice can not be emptied.
 */
export function overSaved({ view, act }: Card, saved: Blanks, drawerId: string | null): Card {
    const asShown = (line: Line = {}): Line =>
        Object.fromEntries(
            Object.entries(line).map(([blank, value]) => [
                blank,
                PLACES.includes(blank) && value === drawerId ? '' : value,
            ]),
        );
    const linesOf = (name: List, blanks: Blanks) => (blanks[name] ?? []) as Line[];
    const shown = { ...saved, ...view.blanks };
    for (const name of LISTS) {
        const [savedLines, changes] = [linesOf(name, saved), linesOf(name, view.blanks)];
        shown[name] = [
            ...savedLines.map((line, at) => ({ ...line, ...asShown(changes.at(at)) })),
            ...changes.slice(savedLines.length),
        ];
    }
    return {
        view: { ...view, blanks: shown },
        act: {
            hasBox: (name) => {
                const [list, at, blank] = name.split('.');
                const value = blank ? linesOf(list as List, saved).at(Number(at))?.[blank] : saved[name];
                return act.hasBox(name) || Boolean(value);
            },
            change: (boxes) =>
                act.change(
                    Object.fromEntries(
                        Object.entries(boxes).map(([name, value]) => [
                            name,
                            isList(name)
                                ? changedLines(name, linesOf(name, saved), value as Line[], drawerId)
                                : value === saved[name]
                                  ? undefined
                                  : value,
                        ]),
                    ),
                ),
        },
    };
}

/** What is different in the lines of a list, first the saved ones in their order and then the new ones. */
function changedLines(name: List, saved: Line[], shown: Line[], drawerId: string | null): Line[] {
    // The box of a wallet that is empty is no line, and its saved number stands.
    const ofSaved = (line: Line, at: number) =>
        name === 'wallet_in' ? shown.find(({ place }) => place === line.place) : shown[at];
    const found = saved.map(ofSaved);
    const changes = saved.map((line, at) => {
        const now = found[at] ?? { ...line, amount: '' };
        const different = Object.entries(now).filter(([blank, value]) => value !== line[blank]);
        const change = Object.fromEntries(
            different.flatMap(([blank, value]) => {
                if (value !== '' || !CHOICES.includes(blank)) return [[blank, value]];
                // An empty blank would leave the saved choice.
                return PLACES.includes(blank) && drawerId ? [[blank, drawerId]] : [];
            }),
        );
        if (filledBlanks(change).length === 0) return change;
        return name === 'wallet_in' ? { place: line.place, ...change } : { line: line.line, ...change };
    });
    const all = [...changes, ...shown.filter((line) => !found.includes(line))];
    return all.some((line) => Object.keys(line).length > 0) ? all : [];
}
