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
import { useCard, type Filling } from '@/lib/act';
import { PAGE_WAIT_MS, useNewest, type PageAnswer } from '@/lib/askPage';
import { dayInWords } from '@/lib/dayInWords';
import { formatMoney } from '@/lib/money';
import { useTexts } from '@/lib/texts';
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
            {canSave && shops.length > 0 && <AddCost {...newest} day={shownDay ?? newest.today} ask={ask} />}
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
    const [isResting, setIsResting] = useState(false);
    /** The version of the day over which the person opened the boxes. Another version shows itself. */
    const [opened, setOpened] = useState<{ day: string; version: string } | null>(null);
    /** The day with an Undo on this page. Its card stays, whatever the page knows of it. */
    const [undone, setUndone] = useState('');
    const [isFollowing, setIsFollowing] = useState(false);
    const focus = useFocusAfterPress();

    const closing = card.view.says?.kind === 'saved' ? card.view.says : null;
    const resting = rest.view.says?.kind === 'saved' ? rest.view.says : null;
    const isRestSaved = resting?.receipt.action === 'day.rest';
    const savedDay = closing ?? (isRestSaved ? null : resting);
    const isEmpty = !card.view.isLocked && isEmptyEvening(card.view.blanks);

    // A card that was kept or saved says itself which day it is.
    const receipt = (closing ?? resting)?.receipt;
    const ownDay = !rest.act.isUntouched ? rest.view.blanks.day : !isEmpty ? card.view.blanks.day : shownDay;
    const day = (receipt ? receipt.blanks.day : ownDay) as string;

    // What the page knows of the shown day is only what it was told about that day.
    const told = useRef({ evening, turn });
    if (evening.day === day) told.current = { evening, turn };
    const known = told.current.evening.day === day ? told.current.evening : undefined;
    const version = known ? `${known.state} ${known.receipt_id ?? ''}` : '';
    const { heard } = card.view;
    const doorSays = heard?.day === day && (!known || heard.turn > told.current.turn) ? heard : undefined;
    const isSaved = doorSays ? doorSays.isSaved : known?.state === 'saved';

    const isHeld = [card, rest].some(({ view }) => view.busy || view.isLocked);
    const isUnused =
        known?.state === 'open' &&
        !isSaved &&
        isEmpty &&
        !isHeld &&
        !receipt &&
        !isResting &&
        rest.act.isUntouched &&
        opened?.day !== day &&
        undone !== day &&
        !dayAsked;
    const isStillUnused = useRef(isUnused);
    isStillUnused.current = isUnused;

    const askDay = (asked: string) => ask(PAGE_WAIT_MS, pathOf(shop.id, asked));
    /** The evening of the day that the shop has now. */
    const askShopToday = async (): Promise<Loaded> => {
        const answer = await askDay(shopToday);
        if (answer.kind !== 'values') return answer.kind;
        const { evening: got } = answer.values;
        return got?.shop === shop.id && got.day === shopToday ? 'loaded' : 'none';
    };

    useEffect(() => {
        if (day !== shownDay) onShow(day);
    }, [day]);
    // Only when the page brings an answer, so that the day stays while the person clears a number to type it again.
    useEffect(() => {
        if (!isUnused || evening.day !== day || shopToday === day) return;
        setIsFollowing(true);
        void askShopToday().then((loaded) => {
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
    useEffect(() => {
        if (!savedDay) return;
        if (savedDay.isPressed) focus.pressed();
        void askDay(day);
    }, [savedDay]);
    // The door knows something newer about the day than the page.
    useEffect(() => {
        if (doorSays && !savedDay && doorSays.isSaved !== (known?.state === 'saved')) void askDay(day);
    }, [heard]);
    // The page knows something newer than the sum on the card.
    const looked = useRef({ day, version });
    useEffect(() => {
        const before = looked.current;
        looked.current = { day, version };
        const isNew = before.day === day && before.version !== version && (before.version !== '' || isSaved);
        if (!isNew || isEmpty || savedDay || (known?.state === 'saved' && heard?.day === day && heard.isSaved)) return;
        card.act.look();
    }, [day, version]);

    const leaveRest = (to: string) => {
        setIsResting(false);
        if (!rest.act.isUntouched) rest.act.load(emptyRest(onDay(to)));
    };
    const openBoxes = () => {
        setUndone('');
        setOpened({ day, version });
        leaveRest(day);
    };
    const goOn = async (): Promise<Loaded> => {
        if (dayAsked) {
            // The address names the day, so the day of the shop has another address.
            if (!card.act.isUntouched) card.act.load(empty);
            leaveRest(day);
            router.visit(workspacePath(workspace?.slug ?? '', `/today?shop=${shop.id}`));
            return 'loaded';
        }
        const loaded = await askShopToday();
        if (loaded !== 'loaded' || [card, rest].some(({ act }) => act.view.busy || act.view.isLocked)) return loaded;
        setUndone('');
        setOpened(null);
        if (!card.act.isUntouched) card.act.load(emptyEvening(onDay(shopToday), shop));
        leaveRest(shopToday);
        focus.pressed();
        onShow(shopToday);
        return 'loaded';
    };
    const next =
        shopToday === day || isHeld || isFollowing
            ? undefined
            : { day: shopToday, unsaved: isEmpty ? undefined : day, go: goOn };

    const isOpened = !isEmpty || (!doorSays && opened?.day === day && opened.version === version);
    if (savedDay || undone === day || (isSaved && !isOpened)) {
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
                onUndone={() => {
                    setUndone(day);
                    return askDay(day);
                }}
                onOpen={() => {
                    card.act.next(empty, undefined, true);
                    openBoxes();
                    void askDay(day);
                }}
                onChanged={(state) => {
                    // The boxes of a day that was taken back on another phone have what was saved here.
                    if (state === 'open') card.act.next(empty, undefined, true);
                    else if (!card.act.isUntouched) card.act.load(empty);
                    openBoxes();
                    if (state === 'rest') setOpened(null);
                    void askDay(day);
                }}
            />
        );
    }
    if (isRestSaved || (known?.state === 'rest' && !isOpened)) {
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
    if (isResting || !rest.act.isUntouched) {
        return (
            <RestCard
                card={rest}
                empty={emptyRest(onDay(day))}
                canEveryWeek={canEveryWeek}
                onBack={() => leaveRest(day)}
                next={next}
            />
        );
    }
    return (
        <div className="max-w-xl space-y-3">
            {/* Above the boxes, so that nobody counts for the day before. */}
            <GoOn next={next} />
            {isSaved && !isEmpty && !isHeld && (
                <SavedAlready
                    day={day}
                    onLoad={() => {
                        setOpened(null);
                        card.act.load(empty);
                        onShow(day);
                        focus.pressed();
                        void askDay(day);
                    }}
                />
            )}
            <DayCard card={card} shop={shop} people={people} empty={empty} here={focus.here} />
            {isEmpty && (
                <button
                    type="button"
                    onClick={() => {
                        setIsResting(true);
                        rest.act.load(emptyRest(onDay(day)));
                    }}
                    className={QUIET_BUTTON}
                >
                    {t('We were closed')}
                </button>
            )}
        </div>
    );
}

/** The address that asks for one day of one shop. */
function pathOf(shop: string, day: string): string {
    return `/today?${new URLSearchParams({ shop, day }).toString()}`;
}

function emptyRest({ shop, day }: Pick<Evening, 'shop' | 'day'>): Filling {
    return { blanks: { shop, day, how_often: 'once' }, filledFrom: '' };
}

function emptyCost(shops: OfferedShop[], day: string): Filling {
    const onlyShop = shops.length === 1 ? shops[0] : undefined;
    return {
        blanks: {
            amount: '',
            what: '',
            shop: onlyShop?.id ?? '',
            paid_from: onlyShop?.drawer_id ?? '',
            who_got_it: '',
            day,
        },
        filledFrom: '',
    };
}

/**
 * Decided: under an evening a cost begins with the day of that evening, because the person is looking at that day. The
 * price is that a cost of the new day needs another day on the card while the page still shows the day before.
 */
function AddCost({ ask, day, ...newest }: TodayValues & { day: string; ask: Ask }) {
    const { shops, people } = newest;
    const { workspace } = usePage<SharedProps>().props;
    const { t, locale } = useTexts();
    const onlyShop = shops.length === 1 ? shops[0] : undefined;
    const card = useCard('cost.save', emptyCost(shops, day));
    const fullName = useFullNames();
    useEffect(() => card.act.renew(emptyCost(shops, day)), [day, shops, people]);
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
                    const now = answer.kind === 'values' ? answer.values : newest;
                    card.act.next(emptyCost(now.shops, now.evening?.day ?? now.today));
                    return 'loaded';
                }}
            />
        );
    }

    const places = placesOf(shops, blanks.shop);
    // A blank that holds a value always has its field, or nobody could clear it.
    return (
        <SaveCard card={card} title={t('Add a cost')} empty={emptyCost(shops, day)}>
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
