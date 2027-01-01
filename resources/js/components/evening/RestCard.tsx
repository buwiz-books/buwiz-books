import { useState } from 'react';
import { ChipsBlank } from '@/components/act/Blank';
import { Asked, QUIET_BUTTON, useFocusBack } from '@/components/act/QuestionCard';
import { CARD, SaveCard } from '@/components/act/SaveCard';
import type { Card, Filling } from '@/lib/act';
import { dayInWords } from '@/lib/dayInWords';
import { useTexts } from '@/lib/texts';

/** "We were closed". Who may not change the open days of the shop gets no choice: it is for this day. */
export function RestCard({
    card,
    empty,
    canEveryWeek,
    onBack,
    next,
}: {
    card: Card;
    empty: Filling;
    canEveryWeek: boolean;
    onBack: () => void;
    next?: NextDay;
}) {
    const { t, locale } = useTexts();
    const { blanks, busy, isLocked } = card.view;
    const day = blanks.day as string;
    const weekday = new Intl.DateTimeFormat(locale ?? 'en', { weekday: 'long', timeZone: 'UTC' }).format(new Date(day));
    return (
        <div className="max-w-xl space-y-3">
            <SaveCard card={card} title={t('We were closed')} empty={empty}>
                <p className="text-xl font-bold">{t('We were closed')}</p>
                <p className="text-base">{dayInWords(day, locale)}</p>
                {(canEveryWeek || blanks.how_often !== 'once') && (
                    <ChipsBlank
                        card={card}
                        name="how_often"
                        label={t('How often?')}
                        options={[
                            { id: 'once', name: t('Only this day') },
                            { id: 'every_week', name: t('Every :day', { day: weekday }) },
                        ]}
                    />
                )}
            </SaveCard>
            {!busy && !isLocked && (
                <button type="button" onClick={onBack} className={QUIET_BUTTON}>
                    {t('We were open')}
                </button>
            )}
            <GoOn next={next} />
        </div>
    );
}

/** Which shop and which day a card of the evening is about. */
export function ShopAndDay({ name, day }: { name: string; day: string }) {
    const { locale } = useTexts();
    return (
        <div>
            <p className="text-lg font-bold wrap-anywhere">{name}</p>
            <p className="text-base text-slate-600 dark:text-slate-400">{dayInWords(day, locale)}</p>
        </div>
    );
}

/** The day that the shop has by now, when the card shows another one. */
export interface NextDay {
    day: string;
    /** The day on the card, when it has numbers that are not saved. */
    unsaved?: string;
    go: () => void;
}

export function GoOn({ next }: { next?: NextDay }) {
    const { t, locale } = useTexts();
    if (!next) return null;
    const label = t('Go on to :day', { day: dayInWords(next.day, locale, 'long') });
    return <AskFirst label={label} unsaved={next.unsaved} go={next.go} />;
}

/** A button that leaves the card. It asks first when `unsaved` is a day with numbers that are not saved. */
export function AskFirst({ label, unsaved, go }: { label: string; unsaved?: string; go: () => void }) {
    const { t, locale } = useTexts();
    const [isAsking, setIsAsking] = useState(false);
    const focusBack = useFocusBack();
    if (isAsking && unsaved) {
        return (
            <Asked
                words={t('Your numbers for :day are not saved. Leave them?', {
                    day: dayInWords(unsaved, locale, 'long'),
                })}
            >
                <button type="button" onClick={go} className={QUIET_BUTTON}>
                    {t('Leave them')}
                </button>
                <button
                    type="button"
                    onClick={() => {
                        focusBack.close();
                        setIsAsking(false);
                    }}
                    className={QUIET_BUTTON}
                >
                    {t('Keep')}
                </button>
            </Asked>
        );
    }
    return (
        <button
            ref={focusBack.button}
            type="button"
            onClick={() => (unsaved ? setIsAsking(true) : go())}
            className={QUIET_BUTTON}
        >
            {label}
        </button>
    );
}

/** A day on which the shop is closed. A closing wins over it, so the boxes are one tap away. */
export function RestDay({
    shopName,
    day,
    onOpen,
    next,
}: {
    shopName: string;
    day: string;
    onOpen?: () => void;
    next?: NextDay;
}) {
    const { t } = useTexts();
    return (
        <section className={CARD} aria-label={t('Closed')}>
            <ShopAndDay name={shopName} day={day} />
            <p className="text-4xl font-bold">{t('Closed')}</p>
            {onOpen && (
                <button type="button" onClick={onOpen} className={QUIET_BUTTON}>
                    {t('We were open')}
                </button>
            )}
            <GoOn next={next} />
        </section>
    );
}
