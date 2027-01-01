import { useEffect, useState } from 'react';
import { Link, usePage } from '@inertiajs/react';
import { ChipsBlank, PickBlank, TextBlank } from '@/components/act/Blank';
import { BIG_BUTTON, QUIET_BUTTON } from '@/components/act/QuestionCard';
import { CARD, SaveCard } from '@/components/act/SaveCard';
import { SavedCard } from '@/components/act/SavedCard';
import { emptyEvening, isEmptyEvening, type Evening, type Named, type OfferedShop } from '@/components/evening/Boxes';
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
    people: Named[];
    /** Nothing while the address does not say which of two shops it is. */
    evening: Evening | null;
}

type Ask = (waitMs: number) => Promise<PageAnswer<TodayValues>>;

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
    const { newest, ask } = useNewest<TodayValues>(`/today${asked && `?${asked}`}`, given, isWhole);
    const { shops, people, evening } = newest;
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
    dayAsked,
    shop,
    people,
    canClose,
    canEveryWeek,
    ask,
}: {
    evening: Evening;
    dayAsked: string | null;
    shop: OfferedShop;
    people: Named[];
    canClose: boolean;
    canEveryWeek: boolean;
    ask: Ask;
}) {
    const { t } = useTexts();
    const of = dayAsked ? `${shop.id}@${dayAsked}` : shop.id;
    /** The day that the card shows, with the newest that the page knows of it. */
    const [known, setKnown] = useState(evening);
    const card = useCard('day.close', emptyEvening(known, shop), of);
    const rest = useCard('day.rest', emptyRest(known), of);
    const [isResting, setIsResting] = useState(false);
    /** The version of the day over which the person opened the boxes. Another version shows itself. */
    const [opened, setOpened] = useState<Pick<Evening, 'day' | 'state' | 'receipt_id'> | null>(null);
    /** The day with an Undo on this page. Its card stays, whatever the page knows of it. */
    const [undone, setUndone] = useState('');

    const closing = card.view.says?.kind === 'saved' ? card.view.says : null;
    const resting = rest.view.says?.kind === 'saved' ? rest.view.says : null;
    const isRestSaved = resting?.receipt.action === 'day.rest';
    const savedDay = closing ?? (isRestSaved ? null : resting);
    const isEmpty = !card.view.isLocked && isEmptyEvening(card.view.blanks);

    // A card that was kept or saved says itself which day it is.
    const receipt = (closing ?? resting)?.receipt;
    const ownDay = !rest.act.isUntouched ? rest.view.blanks.day : !isEmpty ? card.view.blanks.day : known.day;
    const day = (receipt ? receipt.blanks.day : ownDay) as string;
    const shown: Evening = [evening, known].find((one) => one.day === day) ?? {
        ...evening,
        day,
        state: 'open',
        one_invoice: null,
        receipt_id: null,
    };
    const isHeld = [card, rest].some(({ view }) => view.busy || view.isLocked);
    const isUnused = shown.state === 'open' && isEmpty && !isHeld && !receipt && !isResting && rest.act.isUntouched;
    // Only when the page brings a day, so that the day stays while the person clears a number to type it again.
    useEffect(() => setKnown(isUnused && opened?.day !== day && undone !== day ? evening : shown), [evening, day]);

    const empty = emptyEvening(shown, shop);
    useEffect(() => {
        card.act.renew(empty);
        rest.act.renew(emptyRest(shown));
        // Nothing is typed on it, so it is no reason to stay on its day.
        // A kept card came after this drawing, so the card itself is asked.
        const { blanks, says } = card.act.view;
        if (isEmptyEvening(blanks) && says?.kind !== 'saved' && blanks.day !== day) card.act.load(empty);
    }, [evening, shop, day, card.view.blanks.day]);
    useEffect(() => {
        if (savedDay) void ask(PAGE_WAIT_MS);
    }, [savedDay]);

    const leaveRest = (to: Evening) => {
        setIsResting(false);
        if (!rest.act.isUntouched) rest.act.load(emptyRest(to));
    };
    const openBoxes = (state = shown.state) => {
        setUndone('');
        setOpened({ ...shown, state });
        leaveRest(shown);
    };
    const next =
        evening.day === day || isHeld
            ? undefined
            : {
                  day: evening.day,
                  unsaved: isEmpty ? undefined : day,
                  go: () => {
                      setKnown(evening);
                      setUndone('');
                      setOpened(null);
                      if (!card.act.isUntouched) card.act.load(emptyEvening(evening, shop));
                      leaveRest(evening);
                  },
              };

    const isOpened =
        !isEmpty || (opened?.day === day && opened.state === shown.state && opened.receipt_id === shown.receipt_id);
    const isSavedAlready = !isEmpty && !isHeld && (shown.state === 'saved' || card.view.isSavedAlready === true);
    useEffect(() => {
        if (card.view.isSavedAlready) void ask(PAGE_WAIT_MS);
    }, [card.view.isSavedAlready]);
    if (savedDay || undone === day || (shown.state === 'saved' && !isOpened)) {
        return (
            <SavedDay
                key={day}
                evening={shown}
                shopName={shop.name}
                why={savedDay?.why}
                canUndo={canClose}
                next={next}
                isToday={day === evening.shop_today}
                onUndoing={() => setUndone(day)}
                onUndone={() => {
                    setUndone(day);
                    return ask(PAGE_WAIT_MS);
                }}
                onOpen={() => {
                    card.act.next(empty, undefined, true);
                    openBoxes();
                    void ask(PAGE_WAIT_MS);
                }}
                onChanged={(state) => {
                    // The boxes of a day that was taken back on another phone have what was saved here.
                    if (state === 'open') card.act.next(empty, undefined, true);
                    else if (!card.act.isUntouched) card.act.load(empty);
                    openBoxes();
                    if (state === 'rest') setOpened(null);
                    void ask(PAGE_WAIT_MS);
                }}
            />
        );
    }
    if (isRestSaved || (shown.state === 'rest' && !isOpened)) {
        return (
            <RestDay
                shopName={shop.name}
                day={day}
                onOpen={canClose ? () => openBoxes('rest') : undefined}
                next={next}
            />
        );
    }
    if (!canClose) {
        return (
            <section className={CARD} aria-label={t('Today')}>
                <ShopAndDay name={shop.name} day={day} />
                <p className="text-2xl font-bold">{t('Not closed yet')}</p>
                <GoOn next={next} />
            </section>
        );
    }
    if (isResting || !rest.act.isUntouched) {
        return (
            <RestCard
                card={rest}
                empty={emptyRest(shown)}
                canEveryWeek={canEveryWeek}
                onBack={() => leaveRest(shown)}
                next={next}
            />
        );
    }
    return (
        <div className="max-w-xl space-y-3">
            {/* Above the boxes, so that nobody counts for the day before. */}
            <GoOn next={next} />
            {isSavedAlready && (
                <SavedAlready
                    day={day}
                    onLoad={() => {
                        setOpened(null);
                        card.act.load(empty);
                        void ask(PAGE_WAIT_MS);
                    }}
                />
            )}
            <DayCard card={card} evening={shown} shop={shop} people={people} empty={empty} />
            {isEmpty && (
                <button
                    type="button"
                    onClick={() => {
                        setIsResting(true);
                        rest.act.load(emptyRest(shown));
                    }}
                    className={QUIET_BUTTON}
                >
                    {t('We were closed')}
                </button>
            )}
        </div>
    );
}

function emptyRest({ shop, day }: Evening): Filling {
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
                        options={people}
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
