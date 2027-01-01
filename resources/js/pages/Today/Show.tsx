import { useEffect, useState } from 'react';
import { Link, usePage } from '@inertiajs/react';
import { ChipsBlank, PickBlank, TextBlank } from '@/components/act/Blank';
import { BIG_BUTTON } from '@/components/act/QuestionCard';
import { SaveCard } from '@/components/act/SaveCard';
import { SavedCard } from '@/components/act/SavedCard';
import { SimpleLayout } from '@/layouts/SimpleLayout';
import { useCard } from '@/lib/act';
import { formatMoney } from '@/lib/money';
import { useTexts } from '@/lib/texts';
import { workspacePath, type SharedProps } from '@/types/books';

/** How long the next card waits for the day. Without an answer it starts with the day that the page has. */
export const DAY_WAIT_MS = 5_000;

interface Named {
    id: string;
    name: string;
}

interface OfferedShop extends Named {
    drawer_id: string | null;
    /** The places that may pay a cost of this shop. */
    places: Named[];
}

export interface TodayShowProps {
    canSave: boolean;
    canSetUpShops: boolean;
    /** The day of the business, by the server. */
    today: string;
    shops: OfferedShop[];
    people: Named[];
}

export default function TodayShow(props: TodayShowProps) {
    const { canSave, canSetUpShops, shops } = props;
    const { workspace } = usePage<SharedProps>().props;
    const { t } = useTexts();
    const shopPage = workspacePath(workspace?.slug ?? '', '/shop');

    return (
        <SimpleLayout title={t('Today')}>
            {canSave && shops.length > 0 && <AddCost {...props} />}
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
 * The day of the business, also when the page stays open past midnight or comes back from the history of the browser.
 *
 * Decided: the page asks with a plain request and leaves every failure alone, because a visit to a page without a session
 * would leave the card. The price is that the day stays the old one until the server answers.
 */
function useDay(today: string) {
    const { workspace } = usePage<SharedProps>().props;
    const [day, setDay] = useState(today);
    const url = workspacePath(workspace?.slug ?? '', '/today');
    const askForTheDay = async () => {
        try {
            const response = await fetch(url, {
                headers: { Accept: 'application/json' },
                // The browser would show a kept answer as the page.
                cache: 'no-store',
                redirect: 'error',
                signal: AbortSignal.timeout(DAY_WAIT_MS),
            });
            const answer = (await response.json()) as { today?: unknown } | null;
            if (response.ok && typeof answer?.today === 'string') setDay(answer.today);
        } catch {
            // The card goes on with the day that it has.
        }
    };

    useEffect(() => {
        void askForTheDay();
        const askWhenSeen = () => {
            if (document.visibilityState === 'visible') void askForTheDay();
        };
        document.addEventListener('visibilitychange', askWhenSeen);
        return () => document.removeEventListener('visibilitychange', askWhenSeen);
    }, []);

    return { day, askForTheDay };
}

function AddCost({ today, shops, people }: TodayShowProps) {
    const { workspace } = usePage<SharedProps>().props;
    const { t, locale } = useTexts();
    const { day, askForTheDay } = useDay(today);
    const onlyShop = shops.length === 1 ? shops[0] : undefined;
    const empty = {
        amount: '',
        what: '',
        shop: onlyShop?.id ?? '',
        paid_from: onlyShop?.drawer_id ?? '',
        who_got_it: '',
        day,
    };
    const card = useCard(
        'cost.save',
        { blanks: empty, filledFrom: '' },
        {
            follows: { day },
            choices: (blanks) => ({
                shop: shops.map(({ id }) => id),
                paid_from: placesOf(shops, blanks.shop)?.map(({ id }) => id) ?? [],
                who_got_it: people.map(({ id }) => id),
            }),
        },
    );
    const { blanks, says } = card.view;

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
                    await askForTheDay();
                    card.act.next({ blanks: empty, filledFrom: '' });
                    return true;
                }}
            />
        );
    }

    const places = placesOf(shops, blanks.shop);
    return (
        <SaveCard card={card} title={t('Add a cost')}>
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
            {places && <ChipsBlank card={card} name="paid_from" label={t('Paid from')} options={places} />}
            <div className="grid gap-5 sm:grid-cols-2">
                <TextBlank card={card} name="day" label={t('Day')} kind="day" />
                {people.length > 0 && (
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

/** "2027-01-18" as "Monday, January 18, 2027", in the language of the page. */
function dayInWords(day: string, locale: string | undefined): string {
    return new Intl.DateTimeFormat(locale ?? 'en', { dateStyle: 'full', timeZone: 'UTC' }).format(new Date(day));
}
