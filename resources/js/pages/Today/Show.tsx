import { useEffect } from 'react';
import { Link, usePage } from '@inertiajs/react';
import { ChipsBlank, PickBlank, TextBlank } from '@/components/act/Blank';
import { BIG_BUTTON } from '@/components/act/QuestionCard';
import { SaveCard } from '@/components/act/SaveCard';
import { SavedCard } from '@/components/act/SavedCard';
import { SimpleLayout } from '@/layouts/SimpleLayout';
import { useCard, type Filling } from '@/lib/act';
import { PAGE_WAIT_MS, useNewest, type PageAnswer } from '@/lib/askPage';
import { formatMoney } from '@/lib/money';
import { useTexts } from '@/lib/texts';
import { workspacePath, type SharedProps } from '@/types/books';

interface Named {
    id: string;
    name: string;
}

interface OfferedShop extends Named {
    drawer_id: string | null;
    places: Named[];
}

interface TodayValues {
    /** The day of the business, by the server. */
    today: string;
    shops: OfferedShop[];
    people: Named[];
}

export interface TodayShowProps extends TodayValues {
    canSave: boolean;
    canSetUpShops: boolean;
}

function isWhole({ today, shops, people }: Partial<TodayValues>): boolean {
    return typeof today === 'string' && Array.isArray(shops) && Array.isArray(people);
}

export default function TodayShow({ canSave, canSetUpShops, ...given }: TodayShowProps) {
    const { newest, ask } = useNewest<TodayValues>('/today', given, isWhole);
    const { shops } = newest;
    const { workspace } = usePage<SharedProps>().props;
    const { t } = useTexts();
    const shopPage = workspacePath(workspace?.slug ?? '', '/shop');

    return (
        <SimpleLayout title={t('Today')}>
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

function AddCost({ ask, ...newest }: TodayValues & { ask: (waitMs: number) => Promise<PageAnswer<TodayValues>> }) {
    const { today, shops, people } = newest;
    const { workspace } = usePage<SharedProps>().props;
    const { t, locale } = useTexts();
    const onlyShop = shops.length === 1 ? shops[0] : undefined;
    const card = useCard('cost.save', emptyCost(newest), {
        choices: (blanks) => ({
            shop: shops.map(({ id }) => id),
            paid_from: placesOf(shops, blanks.shop)?.map(({ id }) => id) ?? [],
            who_got_it: people.map(({ id }) => id),
        }),
    });
    useEffect(() => card.act.renew(emptyCost(newest)), [today, shops, people]);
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
                {(people.length > 0 || blanks.who_got_it !== '') && (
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
