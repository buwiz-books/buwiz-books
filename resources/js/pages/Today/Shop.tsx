import { useEffect, useRef, useState } from 'react';
import { Link, usePage } from '@inertiajs/react';
import { CHIP, CHIP_INPUT, Group, PickBlank, TextBlank, whyOf, YesNoChip, GoneChip } from '@/components/act/Blank';
import { SaveCard, type Loaded } from '@/components/act/SaveCard';
import { SavedCard } from '@/components/act/SavedCard';
import { FirstNumbers, type FirstValues } from '@/components/evening/FirstNumbers';
import { SimpleLayout } from '@/layouts/SimpleLayout';
import { useCard, type Card, type Filling } from '@/lib/act';
import { PAGE_WAIT_MS, useNewest, WAIT_MS, type PageAnswer } from '@/lib/askPage';
import { formatMoney } from '@/lib/money';
import { useTexts } from '@/lib/texts';
import { workspacePath, type SharedProps } from '@/types/books';

type ShopBlanks = Record<
    'shop' | 'name' | 'colour' | 'closes_at' | 'open_days' | 'stays_in_drawer' | 'who_closes',
    string
> &
    Record<'drawer' | 'box_at_home' | 'gcash', boolean>;

export type LoadedShop = ShopBlanks & { updated_at: string };

interface ShopValues {
    shops: LoadedShop[];
    people: Array<{ id: string; name: string }>;
    first: FirstValues;
}

export interface TodayShopProps extends ShopValues {
    canSave: boolean;
    canStart: boolean;
}

function isWhole({ shops, people, first }: Partial<ShopValues>): boolean {
    return Array.isArray(shops) && Array.isArray(people) && Array.isArray(first?.starts);
}

const NEW_SHOP: LoadedShop = {
    updated_at: '',
    shop: '',
    name: '',
    colour: 'teal',
    closes_at: '',
    open_days: '',
    drawer: false,
    box_at_home: false,
    gcash: false,
    stays_in_drawer: '',
    who_closes: '',
};

function fillingOf({ updated_at: filledFrom, ...blanks }: LoadedShop): Filling {
    return { blanks, filledFrom };
}

type Ask = (waitMs: number) => Promise<PageAnswer<ShopValues>>;

export default function TodayShop({ canSave, canStart, ...given }: TodayShopProps) {
    const { newest, ask } = useNewest<ShopValues>('/shop', given, isWhole);
    const { workspace } = usePage<SharedProps>().props;
    const { t } = useTexts();
    /** The shop on the card of the shop, which the card of the first numbers is about too. */
    const [shopId, setShopId] = useState(given.shops[0]?.shop ?? '');
    return (
        <SimpleLayout title={t('Shops')}>
            {canSave ? <EditShop {...newest} ask={ask} onShop={setShopId} /> : <ShopList shops={newest.shops} />}
            {canStart && <Starts {...newest.first} shopIds={canSave ? [shopId] : undefined} ask={ask} />}
            <Link
                href={workspacePath(workspace?.slug ?? '', '/today')}
                className="inline-flex min-h-11 items-center text-base font-semibold text-slate-700 underline underline-offset-4 dark:text-slate-300"
            >
                {t('Today')}
            </Link>
        </SimpleLayout>
    );
}

/** Puts the newest shop on a card that nobody touched: the same one, or the first one when there was none. */
function useNewestShop({ act }: Card, shops: LoadedShop[]) {
    const before = useRef(shops);
    useEffect(() => {
        const had = before.current;
        before.current = shops;
        const same = ({ shop }: LoadedShop) => shop === act.view.blanks.shop;
        const now = act.view.blanks.shop || had.length > 0 ? shops.find(same) : shops.at(0);
        if (now) act.renew(fillingOf(now));
    }, [shops]);
}

/** The first numbers of these shops, or of every shop for a person who does not choose one. */
function Starts({ starts, shops, people, shopIds, ask }: FirstValues & { shopIds?: string[]; ask: Ask }) {
    return starts
        .filter(({ shop }) => !shopIds || shopIds.includes(shop))
        .map((start) => {
            const shop = shops.find(({ id }) => id === start.shop);
            return shop && <FirstNumbers key={shop.id} start={start} shop={shop} people={people} ask={ask} />;
        });
}

function EditShop({
    shops,
    people,
    ask,
    onShop,
}: ShopValues & {
    ask: Ask;
    onShop: (id: string) => void;
}) {
    const { workspace } = usePage<SharedProps>().props;
    const { t } = useTexts();
    const card = useCard('shop.save', fillingOf(shops[0] ?? NEW_SHOP));
    useNewestShop(card, shops);
    const { blanks, says } = card.view;
    const saved = says?.kind === 'saved' ? says : undefined;
    const shopId = saved ? saved.receipt.records[0].id : (blanks.shop as string);
    useEffect(() => onShop(shopId), [shopId]);
    // The first numbers stand in the places that the save made.
    useEffect(() => {
        if (saved) void ask(saved.isPressed ? WAIT_MS : PAGE_WAIT_MS);
    }, [saved?.receipt]);

    const loadAgain = async (shopId: unknown, onLoaded: (filling: Filling) => void): Promise<Loaded> => {
        const answer = await ask(WAIT_MS);
        if (answer.kind !== 'values') return answer.kind;
        const now = answer.values;
        onLoaded(fillingOf(now.shops.find(({ shop }) => shop === shopId) ?? NEW_SHOP));
        return 'loaded';
    };

    if (says?.kind === 'saved') {
        const { blanks: saved, records, created_at: savedAt } = says.receipt;
        const shop = records[0].id;
        return (
            <SavedCard
                saved={says}
                title={String(saved.name)}
                detail={
                    Number(saved.stays_in_drawer) > 0
                        ? t(':amount stays in the drawer', {
                              amount: formatMoney(String(saved.stays_in_drawer), workspace?.functional_currency, {
                                  hideZeroCentavos: true,
                                  everyDigit: true,
                              }),
                          })
                        : ''
                }
                hasUndo={false}
                nextLabel={t('Shops')}
                // The shop and its receipt are written in one moment, so the card knows from which save it goes on.
                onNext={() => loadAgain(shop, (now) => card.act.next(now, { blanks: { shop }, filledFrom: savedAt }))}
            />
        );
    }

    return (
        <SaveCard
            card={card}
            title={t('Shops')}
            empty={fillingOf(NEW_SHOP)}
            onLoadAgain={() => loadAgain(blanks.shop, (now) => card.act.load(now))}
        >
            {(shops.length > 0 || blanks.shop !== '') && (
                <Group id="shop" label={t('Which shop?')} why={whyOf(card, 'shop')}>
                    <GoneChip card={card} name="shop" options={shops.map(({ shop, name }) => ({ id: shop, name }))} />
                    {[...shops, NEW_SHOP].map((shop) => (
                        <label key={shop.shop} className={`${CHIP} border-slate-300 dark:border-slate-700`}>
                            <input
                                type="radio"
                                name="shop"
                                checked={blanks.shop === shop.shop}
                                onChange={() => {
                                    card.act.load(fillingOf(shop));
                                    // A save or an Undo can have got its answer while its card was not there.
                                    void ask(PAGE_WAIT_MS);
                                }}
                                className={CHIP_INPUT}
                            />
                            {shop.shop ? shop.name : t('New shop')}
                        </label>
                    ))}
                </Group>
            )}
            <TextBlank card={card} name="name" label={t('Name of the shop')} kind="words" />
            <Colours card={card} />
            <TextBlank card={card} name="closes_at" label={t('Closes at')} kind="time" />
            <OpenDays card={card} />
            <Group id="places" label={t('Where is the money?')}>
                <YesNoChip card={card} name="drawer" label={t('Drawer')} alsoOff={{ stays_in_drawer: '' }} />
                <YesNoChip card={card} name="box_at_home" label={t('Box at home')} />
                <YesNoChip card={card} name="gcash" label="GCash" />
            </Group>
            {(blanks.drawer === true || blanks.stays_in_drawer !== '') && (
                <TextBlank
                    card={card}
                    name="stays_in_drawer"
                    label={t('Stays in the drawer for tomorrow')}
                    kind="money"
                />
            )}
            <PickBlank
                card={card}
                name="who_closes"
                label={t('Who closes?')}
                options={people}
                none={t('Nobody named')}
            />
        </SaveCard>
    );
}

function Colours({ card }: { card: Card }) {
    const { t } = useTexts();
    const colours = [
        { id: 'amber', name: t('Yellow'), dot: 'bg-amber-500' },
        { id: 'blue', name: t('Blue'), dot: 'bg-blue-600' },
        { id: 'green', name: t('Green'), dot: 'bg-green-600' },
        { id: 'pink', name: t('Pink'), dot: 'bg-pink-500' },
        { id: 'purple', name: t('Purple'), dot: 'bg-purple-600' },
        { id: 'teal', name: t('Teal'), dot: 'bg-teal-600' },
    ];
    return (
        <Group id="colour" label={t('Colour')} why={whyOf(card, 'colour')}>
            {colours.map(({ id, name, dot }) => (
                <label
                    key={id}
                    title={name}
                    className="relative -mx-0.5 flex size-11 cursor-pointer items-center justify-center rounded-full border-2 border-transparent has-checked:border-slate-900 has-focus-visible:ring-2 has-focus-visible:ring-[#2a9d8f] has-focus-visible:ring-offset-2 dark:has-checked:border-white dark:has-focus-visible:ring-offset-slate-900"
                >
                    <input
                        type="radio"
                        name="colour"
                        aria-label={name}
                        checked={card.view.blanks.colour === id}
                        onChange={() => card.act.change({ colour: id })}
                        className={CHIP_INPUT}
                    />
                    <span aria-hidden className={`size-8 rounded-full ${dot}`} />
                </label>
            ))}
        </Group>
    );
}

function useDays() {
    const { t } = useTexts();
    return [t('Mon'), t('Tue'), t('Wed'), t('Thu'), t('Fri'), t('Sat'), t('Sun')].map((name, index) => ({
        id: String(index + 1),
        name,
    }));
}

function OpenDays({ card }: { card: Card }) {
    const { t } = useTexts();
    const days = useDays();
    const open = card.view.blanks.open_days as string;
    return (
        <Group id="open_days" label={t('Open on')} why={whyOf(card, 'open_days')}>
            {days.map(({ id, name }) => (
                <label key={id} className={`${CHIP} min-w-14 border-slate-300 px-2 dark:border-slate-700`}>
                    <input
                        type="checkbox"
                        checked={open.includes(id)}
                        onChange={(event) =>
                            card.act.change({
                                open_days: days
                                    .filter((day) => (day.id === id ? event.target.checked : open.includes(day.id)))
                                    .map((day) => day.id)
                                    .join(''),
                            })
                        }
                        className={CHIP_INPUT}
                    />
                    {name}
                </label>
            ))}
        </Group>
    );
}

function ShopList({ shops }: Pick<ShopValues, 'shops'>) {
    const { t } = useTexts();
    const days = useDays();
    if (shops.length === 0) return <p className="text-base">{t('The owner sets up the shop first.')}</p>;
    return (
        <ul className="max-w-xl divide-y divide-slate-200 rounded-2xl border border-slate-200 bg-white px-5 dark:divide-slate-800 dark:border-slate-800 dark:bg-slate-900">
            {shops.map((shop) => (
                <li key={shop.shop} className="py-4">
                    <p className="text-lg font-bold wrap-anywhere">{shop.name}</p>
                    <p className="text-base text-slate-600 dark:text-slate-400">
                        {t('Closes at')} {shop.closes_at}
                        {' · '}
                        {days
                            .filter(({ id }) => shop.open_days.includes(id))
                            .map(({ name }) => name)
                            .join(' ')}
                    </p>
                </li>
            ))}
        </ul>
    );
}
