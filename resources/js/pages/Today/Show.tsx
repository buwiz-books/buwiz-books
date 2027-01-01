import { useEffect, useRef, useState } from 'react';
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
import { GoOn, RestCard, RestDay, ShopAndDay } from '@/components/evening/RestCard';
import { SavedDay } from '@/components/evening/SavedDay';
import { SimpleLayout } from '@/layouts/SimpleLayout';
import { useCard, type Card, type Filling } from '@/lib/act';
import { PAGE_WAIT_MS, useNewest, WAIT_MS, type PageAnswer } from '@/lib/askPage';
import { dayInWords } from '@/lib/dayInWords';
import { formatMoney } from '@/lib/money';
import { useTexts } from '@/lib/texts';
import type { ActView, Receipt } from '@/types/act';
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
}

function isWhole({ today, shops, people, evening }: Partial<TodayValues>): boolean {
    return typeof today === 'string' && Array.isArray(shops) && Array.isArray(people) && evening !== undefined;
}

export default function TodayShow({ canSave, canClose, canSetUpShops, ...given }: TodayShowProps) {
    const { url } = usePage();
    const asked = url.split('#')[0].split('?')[1] ?? '';
    /** The shop and the day on the card of the evening, which every request of the page names. */
    const [shown, setShown] = useState<Pick<Evening, 'shop' | 'day'> | null>(given.evening);
    const path = shown ? pathOf(shown.shop, shown.day) : `/today${asked && `?${asked}`}`;
    const { newest, turn, ask } = useNewest<TodayValues>(path, given, isWhole);
    const { shops, people, evening } = newest;
    useEffect(() => {
        if (evening?.shop !== shown?.shop) setShown(evening);
    }, [evening]);
    const shownDay = shown && shown.shop === evening?.shop ? shown.day : evening?.day;
    const shopOfEvening = shops.find(({ id }) => id === evening?.shop);
    const { workspace } = usePage<SharedProps>().props;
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
                            aria-current={id === evening?.shop ? 'page' : undefined}
                            className="inline-flex min-h-11 items-center rounded-xl border border-slate-300 bg-white px-4 text-base font-medium text-slate-800 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-app-action-primary)] aria-[current=page]:border-[var(--color-app-action-primary)] aria-[current=page]:bg-[var(--color-app-action-primary)] aria-[current=page]:text-white dark:border-slate-700 dark:bg-slate-950 dark:text-slate-100"
                        >
                            {name}
                        </Link>
                    ))}
                </nav>
            )}
            {evening && shopOfEvening && (
                <EveningOfShop
                    key={evening.shop}
                    evening={evening}
                    turn={turn}
                    shownDay={shownDay ?? evening.day}
                    onShow={(day) => setShown({ shop: evening.shop, day })}
                    dayAsked={new URLSearchParams(asked).get('day')}
                    shop={shopOfEvening}
                    people={people}
                    canClose={canClose}
                    canEveryWeek={canSetUpShops}
                    ask={ask}
                />
            )}
            {canSave && shops.length > 0 && <AddCost {...newest} ask={ask} />}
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
    shownDay,
    onShow,
    dayAsked,
    shop,
    people,
    canClose,
    canEveryWeek,
    ask,
}: {
    /** The newest that the page has, of whatever day it asked for last. */
    evening: Evening;
    turn: number;
    shownDay: string;
    onShow: (day: string) => void;
    dayAsked: string | null;
    shop: OfferedShop;
    people: NamedPerson[];
    canClose: boolean;
    canEveryWeek: boolean;
    ask: Ask;
}) {
    const { t } = useTexts();
    const { workspace } = usePage<SharedProps>().props;
    const shopToday = evening.shop_today;
    const of = dayAsked ? `${shop.id}@${dayAsked}` : shop.id;
    const onDay = (day: string) => ({ shop: shop.id, day });
    const card = useCard('day.close', emptyEvening(onDay(shownDay), shop), of);
    const rest = useCard('day.rest', emptyRest(onDay(shownDay)), of);
    /** The card that the person opened by a press, and over which version of the day. Another version shows itself. */
    const [opened, setOpened] = useState<{ isRest: boolean; day: string; version: string } | null>(null);
    /** The day with an Undo on this page. Its card stays, whatever the page knows of it. */
    const [undone, setUndone] = useState('');
    const [isFollowing, setIsFollowing] = useState(false);
    const focus = useFocusAfterPress();

    const closing: CardOfEvening = {
        ...card,
        isRest: false,
        isEmpty: !card.view.isLocked && isEmptyEvening(card.view.blanks),
        emptyOn: (day) => emptyEvening(onDay(day), shop),
    };
    const resting: CardOfEvening = {
        ...rest,
        isRest: true,
        isEmpty: !rest.view.isLocked && rest.view.blanks.how_often === 'once',
        emptyOn: (day) => emptyRest(onDay(day)),
    };
    const both = [closing, resting];
    const isRestInUse = !rest.act.isUntouched || opened?.isRest === true;
    const work =
        both.find(isHeldBy) ??
        both.find(({ view }) => view.says?.kind === 'saved') ??
        (isRestInUse ? resting : closing);
    const isHeld = isHeldBy(work);
    const saved = work.view.says?.kind === 'saved' ? work.view.says : null;
    const isRestSaved = saved?.receipt.action === 'day.rest';

    // A card that was kept or saved says itself which day it is.
    const hasOwnDay = work.isRest ? !work.act.isUntouched : !work.isEmpty;
    const day = (saved ? saved.receipt.blanks.day : hasOwnDay ? work.view.blanks.day : shownDay) as string;

    // What the page knows of the shown day is only what it was told about that day.
    const told = useRef({ evening, turn });
    if (evening.day === day) told.current = { evening, turn };
    const known = told.current.evening.day === day ? told.current.evening : undefined;
    const heard = both
        .flatMap(({ view }) => (view.heard?.day === day ? [view.heard] : []))
        .sort((one, other) => other.turn - one.turn)
        .at(0);
    const doorSays = heard && (!known || heard.turn > told.current.turn) ? heard : undefined;
    const state = doorSays ? stateBy(doorSays.receipt, known?.state) : known?.state;
    const receiptId = doorSays ? doorSays.receipt?.id : known?.receipt_id;
    const version = state === 'saved' ? `saved ${receiptId}` : (state ?? '');

    const isUnused =
        state === 'open' &&
        work === closing &&
        work.isEmpty &&
        !isHeld &&
        !saved &&
        opened?.day !== day &&
        undone !== day &&
        !dayAsked;
    const isStillUnused = useRef(isUnused);
    isStillUnused.current = isUnused;

    /** A press waits `WAIT_MS`. What the page asks by itself waits `PAGE_WAIT_MS`. */
    const askDay = (asked: string, waitMs: number) => ask(waitMs, pathOf(shop.id, asked));
    /** Whether the page has the evening of that day now. */
    const arriveAt = async (asked: string, waitMs: number): Promise<Loaded> => {
        const answer = await askDay(asked, waitMs);
        if (answer.kind !== 'values') return answer.kind;
        const { evening: got } = answer.values;
        return got?.shop === shop.id && got.day === asked ? 'loaded' : 'none';
    };
    /**
     * Every way of leaving what is on the cards for something that the server has.
     *
     * Decided: a card is emptied only when what replaces it is there, because a person without a network would else lose
     * both. The price is that they wait for the answer. What is typed while they wait stays too.
     */
    const leave = async (arrive: () => Promise<Loaded>, empty: () => void): Promise<Loaded> => {
        const left = both.map(({ act }) => act.view.blanks);
        const loaded = await arrive();
        const isAsLeft = both.every(
            ({ act }, at) => !isHeldBy(act) && (act.isUntouched || act.view.blanks === left[at]),
        );
        if (loaded === 'loaded' && isAsLeft) empty();
        return loaded;
    };

    useEffect(() => {
        if (day !== shownDay) onShow(day);
    }, [day]);
    // Only when the page brings an answer, so that the day stays while the person clears a number to type it again.
    useEffect(() => {
        if (!isUnused || evening.day !== day || shopToday === day) return;
        setIsFollowing(true);
        void arriveAt(shopToday, PAGE_WAIT_MS).then((loaded) => {
            setIsFollowing(false);
            if (loaded === 'loaded' && isStillUnused.current) onShow(shopToday);
        });
    }, [evening]);

    const empty = emptyEvening(onDay(day), shop);
    useEffect(() => {
        card.act.renew(empty);
        rest.act.renew(emptyRest(onDay(day)));
        // Nothing is typed on it, so it is no reason to stay on its day.
        // A kept card came after this drawing, so the card itself is asked.
        const { blanks, says } = card.act.view;
        if (isEmptyEvening(blanks) && says?.kind !== 'saved' && blanks.day !== day) card.act.load(empty);
    }, [evening, shop, day, card.view.blanks.day]);
    // After each save the page asks about its day, so that the next press is over the version after it.
    useEffect(() => {
        if (!saved) return;
        if (saved.isPressed) focus.pressed();
        void askDay(day, saved.isPressed ? WAIT_MS : PAGE_WAIT_MS);
    }, [saved?.receipt]);
    // The door knows something newer about the day than the page.
    useEffect(() => {
        if (doorSays && !saved && state !== known?.state) void askDay(day, PAGE_WAIT_MS);
    }, [heard]);
    // The page knows something newer than the answer on the card.
    const looked = useRef({ day, version });
    useEffect(() => {
        const before = looked.current;
        looked.current = { day, version };
        const isNew = before.day === day && before.version !== version && (before.version !== '' || state === 'saved');
        if (isNew && !doorSays && !work.isEmpty && !saved) work.act.look();
    }, [day, version]);
    // A rest day that was saved here and is none any more.
    useEffect(() => {
        if (isRestSaved && state !== 'rest') leaveRest(day);
    }, [isRestSaved, state]);

    const leaveRest = (to: string) => {
        setOpened((now) => (now?.isRest ? null : now));
        if (!rest.act.isUntouched) rest.act.load(emptyRest(onDay(to)));
    };
    const openBoxes = () => {
        setUndone('');
        leaveRest(day);
        setOpened({ isRest: false, day, version });
    };
    const goOn = () =>
        dayAsked
            ? // The address names the day, so the day of the shop has another address.
              leave(
                  () => arriveByVisit(workspacePath(workspace?.slug ?? '', `/today?shop=${shop.id}`)),
                  () => both.forEach(({ act }) => act.forget()),
              )
            : leave(
                  () => arriveAt(shopToday, WAIT_MS),
                  () => {
                      setUndone('');
                      setOpened(null);
                      if (!card.act.isUntouched) card.act.load(emptyEvening(onDay(shopToday), shop));
                      leaveRest(shopToday);
                      focus.pressed();
                      onShow(shopToday);
                  },
              );
    const unsavedOnCard = holdsUnsaved(work) ? { day, isChoice: work.isRest, isKept: work.act.isKept } : undefined;
    const next =
        shopToday === day || isHeld || isFollowing ? undefined : { day: shopToday, unsaved: unsavedOnCard, go: goOn };

    const drawWork = () => {
        const note = state === 'saved' && !isHeld && unsavedOnCard && (
            <SavedAlready
                unsaved={unsavedOnCard}
                onLoad={() =>
                    leave(
                        () => arriveAt(day, WAIT_MS),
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
        if (work.isRest && !saved) {
            return (
                <div className="max-w-xl space-y-3">
                    {note}
                    <RestCard
                        card={rest}
                        empty={emptyRest(onDay(day))}
                        canEveryWeek={canEveryWeek}
                        onBack={() => (state === 'rest' ? openBoxes() : leaveRest(day))}
                        next={next}
                    />
                </div>
            );
        }
        return (
            <div className="max-w-xl space-y-3">
                {/* Above the boxes, so that nobody counts for the day before. */}
                <GoOn next={next} />
                {note}
                <DayCard card={card} shop={shop} people={people} empty={empty} here={focus.here} />
                {closing.isEmpty && (
                    <button
                        type="button"
                        onClick={() => {
                            setOpened({ isRest: true, day, version });
                            rest.act.load(emptyRest(onDay(day)));
                        }}
                        className={QUIET_BUTTON}
                    >
                        {t('We were closed')}
                    </button>
                )}
            </div>
        );
    };
    // Before every word about the day, because nobody knows yet what the request saved.
    if (isHeld) return drawWork();

    const isOpened = !saved && (!work.isEmpty || (opened?.day === day && opened.version === version));
    const savedDay = isRestSaved ? null : saved;
    if (savedDay || undone === day || (state === 'saved' && !isOpened)) {
        return (
            <SavedDay
                key={day}
                shop={shop.id}
                day={day}
                known={known}
                shopName={shop.name}
                why={savedDay?.why}
                canUndo={canClose}
                next={next}
                isToday={day === shopToday}
                focus={focus}
                onUndoing={() => setUndone(day)}
                onUndone={(receipt) => {
                    setUndone(day);
                    // The Undo of a fix leaves the save of the card as it is.
                    if (receipt && receipt === saved?.receipt.id) work.act.takeBack();
                    return askDay(day, WAIT_MS);
                }}
                onNotSaved={() => card.act.takeBack()}
                onOpen={() => {
                    card.act.next(empty);
                    openBoxes();
                    void askDay(day, WAIT_MS);
                }}
                onChanged={(state) => {
                    // The boxes of a day that was taken back on another phone have what was saved here.
                    if (state === 'open') card.act.next(empty);
                    else if (!card.act.isUntouched) card.act.load(empty);
                    openBoxes();
                    if (state === 'rest') setOpened(null);
                    void askDay(day, PAGE_WAIT_MS);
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
                onOpen={canClose ? openBoxes : undefined}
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

/** One of the two cards of an evening: its closing, or "We were closed". */
interface CardOfEvening extends Card {
    isRest: boolean;
    /** Nothing on it that the person would miss. */
    isEmpty: boolean;
    emptyOn: (day: string) => Filling;
}

/** A request is out, or has no answer. */
const isHeldBy = ({ view }: { view: ActView }) => view.busy || view.isLocked;

/**
 * Whether the card holds something that is not saved. Every question before a card is left comes from here.
 *
 * Decided: the last answer of the door for exactly this content decides, because what the page reads later can fail.
 * The price is that a save which was taken back on another phone counts as saved until the page has read the day.
 */
const holdsUnsaved = ({ isEmpty, act }: CardOfEvening) => !isEmpty && !act.isSaved;

/** Goes to another address of this page, and says whether that page came. A failure leaves everything as it is. */
function arriveByVisit(url: string): Promise<Loaded> {
    return new Promise((say) =>
        router.visit(url, {
            // The sign-in page is no evening.
            onSuccess: ({ component }) => say(component === 'Today/Show' ? 'loaded' : 'none'),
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
function stateBy(receipt: Receipt | null, before: Evening['state'] | undefined): Evening['state'] | undefined {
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

function AddCost({ ask, ...newest }: TodayValues & { ask: Ask }) {
    const { today, shops, people } = newest;
    const { workspace } = usePage<SharedProps>().props;
    const { t, locale } = useTexts();
    const onlyShop = shops.length === 1 ? shops[0] : undefined;
    const card = useCard('cost.save', emptyCost(newest));
    const fullName = useFullNames();
    useEffect(() => card.act.renew(emptyCost(newest)), [today, shops, people]);
    const { blanks, says } = card.view;
    // Under an evening it is one button, and opens by itself when it holds something.
    const [isOpen, setIsOpen] = useState(newest.evening === null);
    if (!isOpen && card.act.isUntouched) {
        return (
            <button type="button" onClick={() => setIsOpen(true)} className={`${QUIET_BUTTON} max-w-xl`}>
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
                nextLabel={t('Add a cost')}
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
