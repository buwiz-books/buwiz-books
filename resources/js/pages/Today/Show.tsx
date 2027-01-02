import { useEffect, useMemo, useRef, useState } from 'react';
import { Link, router, usePage } from '@inertiajs/react';
import { ChipsBlank, PickBlank, TextBlank } from '@/components/act/Blank';
import { BIG_BUTTON, QUIET_BUTTON, useFocusAfterPress } from '@/components/act/QuestionCard';
import { CARD, SaveCard, type Loaded } from '@/components/act/SaveCard';
import { SavedCard } from '@/components/act/SavedCard';
import {
    emptyEvening,
    isEmptyEvening,
    useFullNames,
    type Evening,
    type Named,
    type NamedPerson,
    type OfferedShop,
} from '@/components/evening/Boxes';
import { DayCard, SavedAlready } from '@/components/evening/DayCard';
import { FixCard } from '@/components/evening/FixCard';
import { emptyFix } from '@/components/evening/fixOf';
import { GoOn, RestCard, RestDay, ShopAndDay, type Unsaved } from '@/components/evening/RestCard';
import { askWords, NOT_READ } from '@/components/evening/askWords';
import { SaidWords, usePlacesOfCost } from '@/components/evening/SaidWords';
import { SavedDay } from '@/components/evening/SavedDay';
import { SayBox } from '@/components/evening/SayBox';
import { SimpleLayout } from '@/layouts/SimpleLayout';
import { isAnyKept, isAsItBegan, useCard, type Card, type Filling } from '@/lib/act';
import { PAGE_WAIT_MS, useNewest, WAIT_MS, type PageAnswer } from '@/lib/askPage';
import { dayInWords } from '@/lib/dayInWords';
import { formatMoney } from '@/lib/money';
import { useTexts } from '@/lib/texts';
import type { ActView, Blanks, CardOfWords, DayShown, Heard, ReadOfWords, Words } from '@/types/act';
import { workspacePath, type SharedProps } from '@/types/books';

interface TodayValues {
    /** The day of the business, by the server. */
    today: string;
    shops: OfferedShop[];
    people: NamedPerson[];
    /** Nothing while the address does not say which of two shops it is. */
    evening: Evening | null;
}

type Ask = (waitMs: number, path?: string) => Promise<PageAnswer<TodayValues>>;

export interface TodayShowProps extends TodayValues {
    canSave: boolean;
    canClose: boolean;
    canSetUpShops: boolean;
    /** Whether a model that passed the exam reads words. Without one there are only the boxes. */
    canSay: boolean;
}

/** Puts a cost that the words named on the card of a cost, and says whether that card was free. */
type TakeCost = (read: CardOfWords, words: Words, of: Blanks) => boolean;

/**
 * Decided: an answer whose day is unknown counts as no answer, so the page keeps everything that it knew and asks again
 * each minute. The price is that the names of its places and people wait for that answer too.
 */
function isWhole({ today, shops, people, evening }: Partial<TodayValues>): boolean {
    const isDayKnown = evening !== undefined && evening?.state !== 'unknown';
    return typeof today === 'string' && Array.isArray(shops) && Array.isArray(people) && isDayKnown;
}

export default function TodayShow({ canSave, canClose, canSetUpShops, canSay, ...given }: TodayShowProps) {
    const { url, props } = usePage<SharedProps>();
    const asked = url.split('#')[0].split('?')[1] ?? '';
    /** The shop and the day on the card of the evening, which every request of the page names. */
    const [shown, setShown] = useState<Pick<Evening, 'shop' | 'day'> | null>(given.evening);
    const path = shown ? pathOf(shown.shop, shown.day) : `/today${asked && `?${asked}`}`;
    const { newest, turn, answered, ask } = useNewest<TodayValues>(path, given, isWhole);
    const { shops, people, evening } = newest;
    /**
     * Decided: an answer without an evening for the shown day leaves the card where it is, because its numbers are the
     * person's and the door says what is wrong with the day. The price is a card that can only be left.
     */
    const held = useRef(evening);
    if (evening) held.current = evening;
    const shownEvening = evening ?? (shown && held.current);
    const { workspace } = props;
    const costs = useRef<TakeCost>(() => false);
    useEffect(() => {
        if (evening) {
            if (evening.shop !== shown?.shop) setShown(evening);
        } else if (shown && !shops.some(({ id }) => id === shown.shop)) setShown(null);
    }, [evening]);
    // An address whose day the door does not take any more still shows the card that is kept for it.
    useEffect(() => {
        const names = new URLSearchParams(asked);
        const [shop, day] = [names.get('shop'), names.get('day')];
        if (given.evening || !shop || !day || !shops.some(({ id }) => id === shop)) return;
        const isKept = (action: string) =>
            isAnyKept(props.auth.user?.id, workspace?.slug ?? '', action, `${shop}@${day}`);
        const isFix = isKept('day.fix');
        if (!isFix && !isKept('day.close') && !isKept('day.rest')) return;
        const shop_today = given.today;
        // Under a fix is a saved day, and nobody said yet whether it still is.
        const state = isFix ? 'unknown' : 'open';
        held.current = { shop, day, state, one_invoice: null, receipt_id: null, shop_today };
        setShown({ shop, day });
    }, []);
    const shownDay = shown && shown.shop === shownEvening?.shop ? shown.day : shownEvening?.day;
    const shopOfEvening = shops.find(({ id }) => id === shownEvening?.shop);
    const { t } = useTexts();
    const shopPage = workspacePath(workspace?.slug ?? '', '/shop');

    return (
        <SimpleLayout title={t('Today')}>
            {shops.length > 1 && (
                <nav aria-label={t('Which shop?')} className="flex flex-wrap gap-2">
                    {shops.map(({ id, name }) => (
                        <Link
                            key={id}
                            href={workspacePath(workspace?.slug ?? '', `/today?shop=${id}`)}
                            aria-current={id === shownEvening?.shop ? 'page' : undefined}
                            className="inline-flex min-h-11 items-center rounded-xl border border-slate-300 bg-white px-4 text-base font-medium text-slate-800 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-app-action-primary)] aria-[current=page]:border-[var(--color-app-action-primary)] aria-[current=page]:bg-[var(--color-app-action-primary)] aria-[current=page]:text-white dark:border-slate-700 dark:bg-slate-950 dark:text-slate-100"
                        >
                            {name}
                        </Link>
                    ))}
                </nav>
            )}
            {shownEvening && shopOfEvening && (
                <EveningOfShop
                    key={shownEvening.shop}
                    evening={shownEvening}
                    turn={turn}
                    refused={evening ? undefined : answered}
                    // Without an evening only the day of the cards is new.
                    shopToday={
                        evening || (shops.length > 1 && shownEvening.shop_today !== shownDay)
                            ? shownEvening.shop_today
                            : newest.today
                    }
                    shownDay={shownDay ?? shownEvening.day}
                    onShow={(day) => setShown({ shop: shownEvening.shop, day })}
                    dayAsked={new URLSearchParams(asked).get('day')}
                    shop={shopOfEvening}
                    people={people}
                    canClose={canClose}
                    canEveryWeek={canSetUpShops}
                    canSay={canSay}
                    takeCost={(...cost) => costs.current(...cost)}
                    ask={ask}
                />
            )}
            {canSave && shops.length > 0 && <AddCost {...newest} isAlone={!shownEvening} ask={ask} take={costs} />}
            {!canSave && <p className="text-base">{t('You can look here. The owner adds the costs.')}</p>}
            {shops.length === 0 &&
                (canSetUpShops ? (
                    <Link href={shopPage} className={`${BIG_BUTTON} max-w-xl`}>
                        {t('Set up your shop')}
                    </Link>
                ) : (
                    canSave && <p className="text-base">{t('The owner sets up the shop first.')}</p>
                ))}
            {shops.length > 0 && (
                <Link
                    href={shopPage}
                    className="inline-flex min-h-11 items-center text-base font-semibold text-slate-700 underline underline-offset-4 dark:text-slate-300"
                >
                    {t('Shops')}
                </Link>
            )}
        </SimpleLayout>
    );
}

/**
 * The evening of one shop, by the table "What the evening card shows" in section 9 of
 * `docs/plans/blueprint/steps/step-1.md`.
 *
 * Decided: each shop keeps an evening of its own, and the address of another day too, because a count for one drawer must
 * never land in another. The price is that a locked evening shows only on the address of its shop.
 *
 * Decided: the card shows one day and every button is about that day. An open evening without a number follows the day of
 * the shop, like every untouched card, and every other one leaves its day only with "Go on to …", because what was typed
 * or saved belongs to that day. The price is one tap on a page that stayed open. The table "What the page does when the day changes" has each state.
 */
function EveningOfShop({
    evening,
    turn,
    refused,
    shopToday,
    shownDay,
    onShow,
    dayAsked,
    shop,
    people,
    canClose,
    canEveryWeek,
    canSay,
    takeCost,
    ask,
}: {
    /** The newest that the page has, of whatever day it asked for last. */
    evening: Evening;
    turn: number;
    /** The address whose answer had no evening, when that is the newest answer. */
    refused?: string;
    /** The day that the shop has now. */
    shopToday: string;
    shownDay: string;
    onShow: (day: string) => void;
    dayAsked: string | null;
    shop: OfferedShop;
    people: NamedPerson[];
    canClose: boolean;
    canEveryWeek: boolean;
    canSay: boolean;
    takeCost: TakeCost;
    ask: Ask;
}) {
    const { t } = useTexts();
    const { url, props } = usePage<SharedProps>();
    const { workspace } = props;
    const of = dayAsked ? `${shop.id}@${dayAsked}` : shop.id;
    const onDay = (day: string) => ({ shop: shop.id, day });
    const card = useCard('day.close', emptyEvening(onDay(shownDay), shop), of, isEmptyEvening);
    const rest = useCard('day.rest', emptyRest(onDay(shownDay)), of, isEmptyEvening);
    const fix = useCard('day.fix', emptyFix(onDay(shownDay)), of, isEmptyEvening);
    /** The card that the person opened by a press, and over which version of the day. Another version shows itself. */
    const [opened, setOpened] = useState<Opened | null>(null);
    /**
     * The button "Fix the day" of a cost leads to an address with this mark.
     *
     * Decided: the first fix that the page shows uses it up, also one that was kept, because a fix that is saved or left
     * is over. The price is one more tap for a second fix.
     */
    const [isFixAsked, setIsFixAsked] = useState(false);
    /** The day with an Undo on this page. Its card stays, whatever the page knows of it. */
    const [undone, setUndone] = useState('');
    /**
     * What the door said of the day on the card of the saved day: that it is saved, or what made room for the boxes.
     *
     * Decided: it counts like every answer of the door, because the page that asks again can get no answer. The price is
     * one more thing that the page remembers.
     */
    const [readOfDay, setReadOfDay] = useState<Heard>();
    const [isFollowing, setIsFollowing] = useState(false);
    const focus = useFocusAfterPress();

    const closing: CardOfEvening = {
        ...card,
        action: 'day.close',
        isEmpty: !card.view.isLocked && !card.act.holdsAnything,
        emptyOn: (day) => emptyEvening(onDay(day), shop),
    };
    const resting: CardOfEvening = {
        ...rest,
        action: 'day.rest',
        isEmpty: !rest.view.isLocked && !rest.act.holdsAnything,
        emptyOn: (day) => emptyRest(onDay(day)),
    };
    const fixing: CardOfEvening = {
        ...fix,
        action: 'day.fix',
        // It ends with every receipt, and the day shows what stands.
        isEmpty: !fix.view.isLocked && (fix.view.says?.kind === 'saved' || !fix.act.holdsAnything),
        emptyOn: (day) => emptyFix(onDay(day)),
    };
    const cards = [fixing, closing, resting];
    // An empty "We were closed", or a fix that changes nothing, is there only on the day on which the person opened it.
    const isOpenedHere = (action: CardOfEvening['action']) => opened?.action === action && opened.day === shownDay;
    const isRestInUse = !resting.isEmpty || isOpenedHere('day.rest');
    const isFixInUse = canClose && fix.view.says?.kind !== 'saved' && (!fixing.isEmpty || isOpenedHere('day.fix'));
    const work =
        cards.find(isHeldBy) ??
        (isFixInUse ? fixing : undefined) ??
        cards.find(({ view }) => view.says?.kind === 'saved') ??
        (isRestInUse ? resting : closing);
    const isHeld = isHeldBy(work);
    const saved = work.view.says?.kind === 'saved' ? work.view.says : null;
    const isRestSaved = saved?.receipt.action === 'day.rest';

    // Only a card that holds something keeps a day.
    const day = (saved ? saved.receipt.blanks.day : work.isEmpty ? shownDay : work.view.blanks.day) as string;

    // What the page knows of the shown day is only what it was told about that day.
    const isRefusedNow = refused === pathOf(shop.id, day);
    const told = useRef({ evening, turn });
    if (!refused && evening.day === day) told.current = { evening, turn };
    const isToldOfDay = told.current.evening.day === day;
    const isUnknown = isToldOfDay && told.current.evening.state === 'unknown';
    const known = isToldOfDay && !isUnknown ? told.current.evening : undefined;
    const heard = [...cards.map(({ view }) => view.heard), readOfDay]
        .flatMap((heard) => (heard?.day === day && (!known || heard.turn > told.current.turn) ? [heard] : []))
        .sort((one, other) => one.turn - other.turn);
    const doorSays = heard.at(-1);
    // In their order, because an answer without a save leaves the rest day of the answer before.
    const state = heard.reduce((before, { state, receipt }) => state ?? stateBy(receipt, before), known?.state);
    const receiptId = doorSays ? doorSays.receipt?.id : known?.receipt_id;
    // The saved day reads itself again when this is another save than it shows, or none.
    const newest = useMemo((): Evening | undefined => {
        const receipt_id = (state === 'saved' && receiptId) || null;
        if (!known || !state || (state === known.state && receipt_id === (known.receipt_id ?? null))) return known;
        return { ...known, state, receipt_id, one_invoice: null };
    }, [known, state, receiptId]);
    const version = state === 'saved' ? versionOf(receiptId) : (state ?? '');

    const isUnused =
        state === 'open' &&
        work.isEmpty &&
        !isHeld &&
        !saved &&
        (opened?.day !== day || opened.action !== 'day.close' || opened.isKept) &&
        undone !== day &&
        !dayAsked;
    const isStillUnused = useRef(isUnused);
    isStillUnused.current = isUnused;

    /** A press waits `WAIT_MS`. What the page asks by itself waits `PAGE_WAIT_MS`. */
    const askDay = (asked: string, waitMs: number) => ask(waitMs, pathOf(shop.id, asked));
    /** Asks for that day. `isExpected` says whether its evening is what the person goes to. */
    const arriveAt = async (
        asked: string,
        waitMs: number,
        isExpected: (evening: Evening) => boolean,
    ): Promise<Arrived> => {
        const answer = await askDay(asked, waitMs);
        if (answer.kind !== 'values') return answer.kind;
        const { evening: got } = answer.values;
        if (got?.shop !== shop.id || got.day !== asked) return 'none';
        return isExpected(got) ? 'loaded' : 'another';
    };
    const isDayOfShop = (got: Evening) => got.day === got.shop_today;
    /**
     * Every way of leaving what is on the cards for something that the server has.
     *
     * Decided: a card is emptied only when what replaces it is there, because a person without a network would else lose
     * both. The price is that they wait for the answer. What is typed while they wait stays too.
     *
     * Decided: only what the press leads to has arrived. When the answer is another one, the card stays and shows what the
     * answer changed. The price is one more press.
     */
    const undos = useRef(0);
    const leave = async (arrive: () => Promise<Arrived>, empty: () => void): Promise<Loaded> => {
        const left = cards.map(({ act }) => ({
            blanks: act.view.blanks,
            words: act.view.words,
            isSaved: act.isSaved,
        }));
        const undosBefore = undos.current;
        const loaded = await arrive();
        const isAsLeft = cards.every(
            ({ act }, at) =>
                !isHeldBy(act) &&
                // A save that was taken back on another phone is not saved any more, and nobody asked about it.
                (!act.holdsAnything ||
                    (act.view.blanks === left[at].blanks &&
                        act.view.words === left[at].words &&
                        act.isSaved === left[at].isSaved)),
        );
        // An Undo that was pressed meanwhile brings the numbers back.
        if (loaded === 'loaded' && isAsLeft && undos.current === undosBefore) empty();
        return loaded === 'another' ? 'loaded' : loaded;
    };

    useEffect(() => {
        if (day !== shownDay) onShow(day);
    }, [day]);
    // Only when the page brings an answer, so that the day stays while the person clears a number to type it again.
    useEffect(() => {
        if (!isUnused || shopToday === day || (refused ? !isRefusedNow : evening.day !== day)) return;
        setIsFollowing(true);
        void arriveAt(shopToday, PAGE_WAIT_MS, isDayOfShop).then((loaded) => {
            setIsFollowing(false);
            if (loaded === 'loaded' && isStillUnused.current) onShow(shopToday);
        });
    }, [turn]);
    // The door takes this day no more, so the card says what the door says.
    useEffect(() => {
        if (isRefusedNow && !work.isEmpty && !saved) work.act.look(true);
    }, [turn]);

    const empty = emptyEvening(onDay(day), shop);
    useEffect(() => {
        card.act.renew(empty);
        rest.act.renew(emptyRest(onDay(day)));
        fix.act.renew(emptyFix(onDay(day)));
        // Nothing is on it, so it is no reason to stay on its day.
        // A kept card came after this drawing, so the card itself is asked.
        for (const { act, emptyOn } of cards) {
            const { blanks, says } = act.view;
            if (!act.holdsAnything && says?.kind !== 'saved' && blanks.day !== day) act.clear(emptyOn(day));
        }
    }, [evening, shop, day, card.view.blanks.day, rest.view.blanks.day, fix.view.blanks.day]);
    // A kept card stays while the person changes its choice, and with the answer to its save. On a rest day it gives way
    // as soon as nothing is on it, because the door refuses it there.
    useEffect(() => {
        const over = state === 'rest' ? '' : version;
        if (!resting.isEmpty)
            setOpened((now) => (now?.action === 'day.rest' ? now : { action: 'day.rest', day, version: over }));
    }, [resting.isEmpty]);
    // Numbers that were typed before the page had the box for the words are in the boxes.
    const isTypedBefore = canSay && !closing.isEmpty && !card.view.words && !card.view.isByHand && !isHeldBy(card);
    useEffect(() => {
        if (isTypedBefore) card.act.takeBoxes(true);
    }, [isTypedBefore]);
    // Boxes over a day that is saved, or a rest day, stay while the person clears what is in them.
    const isClosingOver = state !== 'open' && closing.view.says?.kind !== 'saved';
    useEffect(() => {
        if (closing.isEmpty || !isClosingOver) return;
        setOpened((now) => {
            if (!now) return { action: 'day.close', day, version, isKept: true };
            return now.action === 'day.close' ? { ...now, day, version } : now;
        });
    }, [closing.isEmpty, isClosingOver, day, version]);
    // A kept fix stays in the same way while the person clears what they typed.
    const openedOver = versionOf(fix.view.under?.receipt_id);
    useEffect(() => {
        if (!fixing.isEmpty)
            setOpened((now) => (now?.action === 'day.fix' ? now : { action: 'day.fix', day, version: openedOver }));
    }, [fixing.isEmpty]);
    // A fix that changes nothing gives way to another version of its day when it comes, and not under a finger that clears
    // the last number.
    useEffect(() => {
        if (opened?.action !== 'day.fix' || !fixing.isEmpty || isHeldBy(fix)) return;
        if (version !== '' && opened.version !== version) setOpened(null);
    }, [fix.view.busy, fix.view.isLocked, version]);
    /**
     * Decided: the mark leaves the page that the history keeps too, and not only the address, because Back and Forward
     * show that page. The price is one more drawing. The address is read, because a page that the browser loads has no mark.
     */
    useEffect(() => {
        if (window.location.hash !== '#fix') return;
        setIsFixAsked(true);
        router.replace({ url: url.split('#')[0], preserveState: true, preserveScroll: true });
    }, []);
    // Only a saved day can be fixed.
    const isMarkUsed = work.action === 'day.fix' || state === 'open' || state === 'rest';
    useEffect(() => {
        if (isMarkUsed) setIsFixAsked(false);
    }, [isMarkUsed]);
    // After each save the page asks about its day, so that the next press is over the version after it.
    for (const { view } of cards) {
        const saved = view.says?.kind === 'saved' ? view.says : null;
        useEffect(() => {
            if (!saved) return;
            if (saved.isPressed) focus.pressed();
            void askDay(saved.receipt.blanks.day as string, saved.isPressed ? WAIT_MS : PAGE_WAIT_MS);
        }, [saved?.receipt]);
    }
    // The page knows something newer than the answer on the card.
    const looked = useRef({ day, version });
    useEffect(() => {
        const before = looked.current;
        looked.current = { day, version };
        const isNew = before.day === day && before.version !== version && (before.version !== '' || state === 'saved');
        // An empty rest card gives way. Empty boxes only forget the sum of a press.
        if (isNew && !doorSays && !saved && !(work.action === 'day.rest' && work.isEmpty)) work.act.look();
    }, [day, version]);
    // A rest day that was saved here and is none any more.
    useEffect(() => {
        if (isRestSaved && state !== 'rest') leaveRest(day);
    }, [isRestSaved, state]);

    const leaveRest = (to: string) => {
        setOpened((now) => (now?.action === 'day.rest' ? null : now));
        if (!rest.act.isUntouched) rest.act.clear(emptyRest(onDay(to)));
    };
    const leaveFix = (to: string) => {
        setOpened((now) => (now?.action === 'day.fix' ? null : now));
        if (!fix.act.isUntouched) fix.act.clear(emptyFix(onDay(to)));
    };
    const openFix = (saved: DayShown) => {
        setOpened({ action: 'day.fix', day, version: versionOf(saved.receipt_id) });
        fix.act.load(emptyFix(onDay(day), saved));
    };
    const openBoxes = (over = version) => {
        setUndone('');
        leaveRest(day);
        leaveFix(day);
        setOpened({ action: 'day.close', day, version: over });
    };
    const openRest = () => {
        setOpened({ action: 'day.rest', day, version });
        rest.act.load(emptyRest(onDay(day)));
    };
    /**
     * Decided: on a rest day "We were closed" only takes back "We were open", because the door refuses a second rest day.
     * The price is that the open days of the shop are not changed from there.
     */
    const closeBoxes = () => {
        setOpened(null);
        card.act.clear(empty);
        focus.pressed();
    };
    const goOn = () =>
        dayAsked
            ? // The address names the day, so the day of the shop has another address.
              leave(
                  () => arriveByVisit(workspacePath(workspace?.slug ?? '', `/today?shop=${shop.id}`), shop.id),
                  () => cards.forEach(({ act }) => act.forget()),
              )
            : leave(
                  () => arriveAt(shopToday, WAIT_MS, isDayOfShop),
                  () => {
                      setUndone('');
                      setOpened(null);
                      if (!card.act.isUntouched) card.act.load(emptyEvening(onDay(shopToday), shop));
                      leaveRest(shopToday);
                      leaveFix(shopToday);
                      focus.pressed();
                      onShow(shopToday);
                  },
              );
    /** The words, with what was read in them, fill the card of the day on which they were said. */
    const fillFrom = (words: Words, read: ReadOfWords, blanks: Blanks = {}) => {
        const { day } = card.act.view.blanks;
        const boxes = emptyEvening(onDay(day as string), shop).blanks;
        card.act.load({ blanks: { ...boxes, ...blanks }, filledFrom: '', words: { ...words, read } });
        focus.pressed();
    };
    const send = () =>
        card.act.read(
            (words, blanks) =>
                askWords(workspacePath(workspace?.slug ?? '', '/words'), props.auth.user?.id, words, blanks),
            (read, words, blanks) => {
                if (read.action === 'day.close') {
                    fillFrom(words, read.read, read.blanks);
                    return null;
                }
                if (!takeCost(read, words, blanks))
                    return { kind: 'stopped', why: 'Save the cost below first. Then press again.' };
                card.act.load(emptyEvening(onDay(blanks.day as string), shop));
                return null;
            },
        );
    const fillByHand = () => {
        const { words } = card.view;
        card.act.stopReading();
        card.act.takeBoxes(true);
        if (words) fillFrom(words, NOT_READ);
        else focus.pressed();
    };
    /** The words go back into their box, as a new turn, and nothing stays of the card. */
    const sayAgain = () => {
        const { words, blanks } = card.view;
        if (!words) return;
        card.act.takeBoxes(false);
        card.act.load(emptyEvening(onDay(blanks.day as string), shop));
        card.act.say(words.text);
        focus.pressed();
    };
    /** What a press that empties these cards asks about first. Numbers come before a choice. */
    const unsavedOn = (cards: CardOfEvening[]): Unsaved | undefined => {
        const card = cards.find(holdsUnsaved);
        return (
            card && {
                day: card.view.blanks.day as string,
                isChoice: card.action === 'day.rest',
                isKept: card.act.isKept,
            }
        );
    };
    // "Go on" empties all cards, also the ones behind, and "Load again" only the one in front.
    const unsavedOnCard = unsavedOn([work]);
    const next =
        shopToday === day || isHeld || isFollowing
            ? undefined
            : { day: shopToday, unsaved: unsavedOn(cards), go: goOn };

    const drawFix = ({ under }: Pick<ActView, 'under'>) => {
        const isGone = state === 'open' || state === 'rest';
        const underFix = isHeld ? 'same' : isGone ? 'gone' : version && version !== openedOver ? 'changed' : 'same';
        const back = () => {
            leaveFix(day);
            focus.pressed();
        };
        const go = async (): Promise<Loaded> => {
            if (unsavedOnCard) {
                // What the page knows of the day by now is what the press leads to.
                const isExpected = ({ state }: Evening) => (state !== 'saved') === isGone;
                return leave(() => arriveAt(day, WAIT_MS, isExpected), back);
            }
            back();
            return 'loaded';
        };
        return (
            <div className="max-w-xl space-y-3">
                <GoOn next={next} />
                {under?.numbers && (
                    <FixCard
                        card={fix}
                        shop={shop}
                        people={people}
                        numbers={under.numbers}
                        drawerId={under.drawer_id ?? null}
                        empty={emptyFix(onDay(day), under)}
                        under={underFix}
                        leave={isHeld ? undefined : { unsaved: unsavedOnCard, go }}
                        here={focus.here}
                    />
                )}
            </div>
        );
    };
    const drawWork = () => {
        if (work.action === 'day.fix' && !saved) return drawFix(fix.view);
        // A saved day takes neither card, so the one way on is "Load again".
        const isRefused = state === 'saved' && !isHeld;
        const note = isRefused && (
            <SavedAlready
                day={day}
                unsaved={unsavedOnCard}
                onLoad={() =>
                    leave(
                        () => arriveAt(day, WAIT_MS, ({ state }) => state === 'saved'),
                        () => {
                            setOpened(null);
                            work.act.load(work.emptyOn(day));
                            onShow(day);
                            focus.pressed();
                        },
                    )
                }
            />
        );
        if (work.action === 'day.rest' && !saved) {
            return (
                <div className="max-w-xl space-y-3">
                    {note}
                    <RestCard
                        card={rest}
                        empty={emptyRest(onDay(day))}
                        isRefused={isRefused}
                        canEveryWeek={canEveryWeek}
                        onBack={() => (state === 'rest' ? openBoxes() : leaveRest(day))}
                        next={next}
                    />
                </div>
            );
        }
        const { words, isByHand } = card.view;
        const isSaying = words ? !words.read : canSay && !isByHand && closing.isEmpty;
        return (
            <div className="max-w-xl space-y-3">
                {/* Above the boxes, so that nobody counts for the day before. */}
                <GoOn next={next} />
                {note}
                {isSaying ? (
                    <SayBox
                        card={card}
                        shopName={shop.name}
                        isRefused={isRefused}
                        here={focus.here}
                        onSend={() => void send()}
                        onByHand={fillByHand}
                    />
                ) : (
                    <DayCard
                        card={card}
                        shop={shop}
                        people={people}
                        empty={empty}
                        isRefused={isRefused}
                        here={focus.here}
                        onAgain={sayAgain}
                        unsaved={isEmptyEvening(card.view.blanks) ? undefined : unsavedOnCard}
                    />
                )}
                {canSay && closing.isEmpty && isByHand && (
                    <button
                        type="button"
                        onClick={() => {
                            card.act.takeBoxes(false);
                            focus.pressed();
                        }}
                        className={QUIET_BUTTON}
                    >
                        {t('Say it')}
                    </button>
                )}
                {closing.isEmpty && (
                    <button type="button" onClick={state === 'rest' ? closeBoxes : openRest} className={QUIET_BUTTON}>
                        {t('We were closed')}
                    </button>
                )}
            </div>
        );
    };
    // Before every word about the day, because nobody knows yet what the request saved.
    if (isHeld || (work.action === 'day.fix' && !saved)) return drawWork();

    const isOpened = !saved && (!work.isEmpty || (opened?.day === day && opened.version === version));
    const savedDay = isRestSaved ? null : saved;
    // A page that began without the state of the day lets the door say it.
    const isUnread = isUnknown && !doorSays;
    if (savedDay || undone === day || ((state === 'saved' || isUnread) && !isOpened)) {
        return (
            <SavedDay
                key={day}
                shop={shop.id}
                day={day}
                known={newest}
                knownTurn={doorSays ? doorSays.turn : told.current.turn}
                pageTurn={told.current.turn}
                shopName={shop.name}
                why={savedDay?.why}
                canUndo={canClose}
                next={next}
                isToday={day === shopToday}
                isFixAsked={isFixAsked}
                onFix={openFix}
                focus={focus}
                onUndoing={() => {
                    undos.current++;
                    setUndone(day);
                }}
                onUndone={(receipt) => {
                    setUndone(day);
                    // The Undo of a fix leaves the save of the closing as it is.
                    for (const { act, view } of cards)
                        if (view.says?.kind === 'saved' && view.says.receipt.id === receipt) act.takeBack();
                    return askDay(day, WAIT_MS);
                }}
                onRead={setReadOfDay}
                onNotSaved={(state) => {
                    if (state === 'open') card.act.takeBack();
                }}
                onOpen={(heard) => {
                    setReadOfDay(heard);
                    card.act.next(empty);
                    openBoxes(heard?.state);
                    void askDay(day, WAIT_MS);
                }}
                onChanged={(state, heard) => {
                    setReadOfDay(heard);
                    // The boxes of a day that was taken back on another phone have what was saved here.
                    // Under a rest day they stay only when nobody saved them.
                    if (state === 'open' || !card.act.isSaved) card.act.next(empty);
                    else if (!card.act.isUntouched) card.act.load(empty);
                    openBoxes();
                    if (state === 'rest') setOpened(null);
                }}
            />
        );
    }
    if (state === 'rest' && !isOpened) {
        return (
            <RestDay
                shopName={shop.name}
                day={day}
                here={focus.here}
                onOpen={canClose ? () => openBoxes() : undefined}
                next={next}
            />
        );
    }
    if (!canClose) {
        return (
            <section className={CARD} aria-label={t('Today')}>
                <ShopAndDay name={shop.name} day={day} here={focus.here} />
                <p className="text-2xl font-bold">{t('Not closed yet')}</p>
                <GoOn next={next} />
            </section>
        );
    }
    return drawWork();
}

/** One of the cards of an evening: its closing, a fix of the saved day, or "We were closed". */
interface CardOfEvening extends Card {
    action: 'day.close' | 'day.fix' | 'day.rest';
    /** Nothing on it that the person would miss. */
    isEmpty: boolean;
    emptyOn: (day: string) => Filling;
}

interface Opened {
    action: CardOfEvening['action'];
    day: string;
    version: string;
    /** No press opened it: it was kept with something on it. */
    isKept?: boolean;
}

/** A saved day is another version after each save of it. */
const versionOf = (receiptId: string | null | undefined) => `saved ${receiptId}`;

/** A request is out, or has no answer. */
const isHeldBy = ({ view }: { view: ActView }) => view.busy || view.isLocked;

/**
 * Whether the card holds something that is not saved. Every question before a card is left comes from here.
 *
 * Decided: the last answer of the door for exactly this content decides, because what the page reads later can fail.
 * The price is that a save which was taken back on another phone counts as saved until the page has read the day.
 */
const holdsUnsaved = ({ isEmpty, act }: CardOfEvening) => !isEmpty && !act.isSaved;

/** `another`: the answer came, and it is not what the press leads to. */
type Arrived = Loaded | 'another';

/** Goes to another address of this page, and says whether that page came. A failure leaves everything as it is. */
function arriveByVisit(url: string, shop: string): Promise<Arrived> {
    return new Promise((say) =>
        router.visit(url, {
            // The sign-in page is no evening.
            onSuccess: ({ component, props }) => {
                const { evening } = props as Partial<TodayValues>;
                const isThere = component === 'Today/Show' && evening?.shop === shop && evening.state !== 'unknown';
                say(isThere ? 'loaded' : 'none');
            },
            onHttpException: ({ status }) => {
                say(status === 401 ? 'signed_out' : 'none');
                return false;
            },
            onNetworkError: () => {
                say('none');
                return false;
            },
            onFinish: () => say('none'),
        }),
    );
}

/** The state of a day by the save that stands, which the door names. Without one a rest day can still be closed. */
function stateBy(receipt: Heard['receipt'], before: Evening['state'] | undefined): Evening['state'] | undefined {
    if (receipt) return receipt.action === 'day.rest' ? 'rest' : 'saved';
    return before === 'saved' ? 'open' : before;
}

/** The address that asks for one day of one shop. */
function pathOf(shop: string, day: string): string {
    return `/today?${new URLSearchParams({ shop, day }).toString()}`;
}

function emptyRest({ shop, day }: Pick<Evening, 'shop' | 'day'>): Filling {
    return { blanks: { shop, day, how_often: 'once' }, filledFrom: '' };
}

function emptyCost({ today, shops }: TodayValues): Filling {
    const onlyShop = shops.length === 1 ? shops[0] : undefined;
    return {
        blanks: {
            amount: '',
            what: '',
            shop: onlyShop?.id ?? '',
            paid_from: onlyShop?.drawer_id ?? '',
            who_got_it: '',
            day: today,
        },
        filledFrom: '',
    };
}

function AddCost({
    ask,
    isAlone,
    take,
    ...newest
}: TodayValues & { isAlone: boolean; ask: Ask; take: { current: TakeCost } }) {
    const { today, shops, people } = newest;
    const { workspace } = usePage<SharedProps>().props;
    const { t, locale } = useTexts();
    const onlyShop = shops.length === 1 ? shops[0] : undefined;
    const card = useCard('cost.save', emptyCost(newest), undefined, isAsItBegan);
    const fullName = useFullNames();
    useEffect(() => card.act.renew(emptyCost(newest)), [today, shops, people]);
    const { blanks, says, words } = card.view;
    const shopOfCost = shops.find(({ id }) => id === blanks.shop);
    const nextCost = { ...emptyCost(newest).blanks, shop: blanks.shop, day: blanks.day };
    const placesInWords = usePlacesOfCost(blanks, shopOfCost, people, {
        ...nextCost,
        paid_from: shopOfCost?.drawer_id ?? '',
    });
    /** As for "Add a cost", another card would hide the answer to an Undo. */
    const isUndoing = useRef(false);
    take.current = (read, words, { shop, day }) => {
        const { act } = card;
        if (act.view.busy || act.view.isLocked || isUndoing.current || (act.isSaved ? act.hasNext : act.holdsAnything))
            return false;
        const filled = { ...emptyCost(newest).blanks, ...read.blanks, shop, day };
        act.load({ blanks: filled, filledFrom: '', words: { ...words, read: read.read } });
        return true;
    };
    // A cost opens a rest day, and its Undo can close it again, so the evening is asked for after both.
    const receipt = says?.kind === 'saved' ? says : undefined;
    useEffect(() => {
        if (receipt) void ask(receipt.isPressed ? WAIT_MS : PAGE_WAIT_MS);
    }, [receipt?.receipt]);
    // Under an evening it is one button until the card is in work.
    if (!isAlone && !card.act.isInWork) {
        return (
            <button type="button" onClick={() => card.act.begin()} className={`${QUIET_BUTTON} max-w-xl`}>
                {t('Add a cost')}
            </button>
        );
    }

    if (says?.kind === 'saved') {
        const saved = says.receipt.blanks;
        const shop = shops.find(({ id }) => id === saved.shop);
        const place = shop?.places.find(({ id }) => id === saved.paid_from);
        return (
            <SavedCard
                saved={says}
                title={formatMoney(String(saved.amount), workspace?.functional_currency, { everyDigit: true })}
                detail={[saved.what, shops.length > 1 && shop?.name, place?.name, dayInWords(String(saved.day), locale)]
                    .filter(Boolean)
                    .join(' · ')}
                hasUndo
                onUndone={() => void ask(WAIT_MS)}
                onWaiting={(isWaiting) => (isUndoing.current = isWaiting)}
                nextLabel={card.act.hasNext ? t('The next cost') : t('Add a cost')}
                onNext={async () => {
                    const answer = await ask(PAGE_WAIT_MS);
                    // After every failure the next card goes on with what the page has.
                    card.act.next(emptyCost(answer.kind === 'values' ? answer.values : newest));
                    return 'loaded';
                }}
            />
        );
    }

    const places = placesOf(shops, blanks.shop);
    // A blank that holds a value always has its field, or nobody could clear it.
    return (
        <SaveCard card={card} title={t('Add a cost')} empty={emptyCost(newest)}>
            {words && <SaidWords card={card} words={words} places={placesInWords} />}
            <TextBlank card={card} name="amount" label={t('How much?')} kind="money" isBig />
            <TextBlank card={card} name="what" label={t('What for?')} kind="words" />
            {blanks.shop !== onlyShop?.id && (
                <ChipsBlank
                    card={card}
                    name="shop"
                    label={t('Which shop?')}
                    options={shops}
                    alsoChange={(id) => ({ paid_from: shops.find((shop) => shop.id === id)?.drawer_id ?? '' })}
                />
            )}
            {(places || blanks.paid_from !== '') && (
                <ChipsBlank card={card} name="paid_from" label={t('Paid from')} options={places ?? []} />
            )}
            <div className="grid gap-5 sm:grid-cols-2">
                <TextBlank card={card} name="day" label={t('Day')} kind="day" />
                {(people.length > 0 || card.act.hasBox('who_got_it')) && (
                    <PickBlank
                        card={card}
                        name="who_got_it"
                        label={t('Who got it?')}
                        options={people.map((person) => ({ id: person.id, name: fullName(person) }))}
                        none={t('Nobody named')}
                    />
                )}
            </div>
        </SaveCard>
    );
}

function placesOf(shops: OfferedShop[], shopId: unknown): Named[] | undefined {
    return shops.find(({ id }) => id === shopId)?.places;
}
