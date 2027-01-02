import { useState } from 'react';
import { ChipsBlank } from '@/components/act/Blank';
import {
    Asked,
    NotLoaded,
    QUIET_BUTTON,
    useFocusAfterPress,
    type FocusAfterPress,
} from '@/components/act/QuestionCard';
import { CARD, SaveCard, useLoad, type Loaded } from '@/components/act/SaveCard';
import type { Card, Filling } from '@/lib/act';
import { dayInWords } from '@/lib/dayInWords';
import { useTexts } from '@/lib/texts';

/** "We were closed". Who may not change the open days of the shop gets no choice: it is for this day. */
export function RestCard({
    card,
    empty,
    isRefused,
    canEveryWeek,
    onBack,
    next,
}: {
    card: Card;
    empty: Filling;
    isRefused: boolean;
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
            <SaveCard card={card} title={t('We were closed')} empty={empty} isRefused={isRefused}>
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
export function ShopAndDay({ name, day, here }: { name: string; day: string; here?: FocusAfterPress['here'] }) {
    const { locale } = useTexts();
    return (
        <div>
            <p className="text-lg font-bold wrap-anywhere">{name}</p>
            <p ref={here} tabIndex={-1} className="text-base text-slate-600 focus:outline-none dark:text-slate-400">
                {dayInWords(day, locale)}
            </p>
        </div>
    );
}

/** The day on the card, when what the person put on it is not saved: numbers, or the choice of "We were closed". */
export interface Unsaved {
    day: string;
    isChoice: boolean;
    /** Whether the tab or the phone really holds it. */
    isKept: boolean;
}

/** The day that the shop has by now, when the card shows another one. */
export interface NextDay {
    day: string;
    unsaved?: Unsaved;
    /** Shows that day as soon as the page has it. */
    go: () => Promise<Loaded>;
}

export function GoOn({ next }: { next?: NextDay }) {
    const { t, locale } = useTexts();
    if (!next) return null;
    const label = t('Go on to :day', { day: dayInWords(next.day, locale, 'long') });
    return <AskFirst label={label} unsaved={next.unsaved} go={next.go} />;
}

/** A button that leaves the card. It asks first when something on it is not saved, and says when it could not leave. */
export function AskFirst({ label, unsaved, go }: { label: string; unsaved?: Unsaved; go: () => Promise<Loaded> }) {
    const { t, locale } = useTexts();
    const { isLoading, failure, start } = useLoad(go);
    const [isAsking, setIsAsking] = useState(false);
    const focus = useFocusAfterPress();
    if (isAsking && unsaved) {
        const day = dayInWords(unsaved.day, locale, 'long');
        return (
            <Asked
                words={
                    unsaved.isChoice
                        ? t('Your choice for :day is not saved. Leave it?', { day })
                        : t('Your numbers for :day are not saved. Leave them?', { day })
                }
            >
                <button
                    type="button"
                    onClick={() => {
                        focus.pressed();
                        setIsAsking(false);
                        void start();
                    }}
                    className={QUIET_BUTTON}
                >
                    {unsaved.isChoice ? t('Leave it') : t('Leave them')}
                </button>
                <button
                    type="button"
                    onClick={() => {
                        focus.pressed();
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
        <>
            {failure && <NotLoaded failure={failure} isKept={unsaved?.isKept} />}
            <button
                ref={focus.here}
                type="button"
                aria-disabled={isLoading}
                onClick={() => {
                    if (isLoading) return;
                    if (unsaved) setIsAsking(true);
                    else void start();
                }}
                className={QUIET_BUTTON}
            >
                {isLoading ? t('One moment…') : label}
            </button>
        </>
    );
}

/** A day on which the shop is closed. A closing wins over it, so the boxes are one tap away. */
export function RestDay({
    shopName,
    day,
    here,
    onOpen,
    next,
}: {
    shopName: string;
    day: string;
    here: FocusAfterPress['here'];
    onOpen?: () => void;
    next?: NextDay;
}) {
    const { t } = useTexts();
    return (
        <section className={CARD} aria-label={t('Closed')}>
            <ShopAndDay name={shopName} day={day} here={here} />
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
