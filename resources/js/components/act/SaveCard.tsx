import { useEffect, useRef, useState, type ReactNode } from 'react';
import {
    Asked,
    Note,
    NotLoaded,
    QuestionCard,
    BIG_BUTTON,
    QUIET_BUTTON,
    moveFocus,
    useFocusAfterPress,
} from '@/components/act/QuestionCard';
import type { Card, Filling } from '@/lib/act';
import { dayInWords } from '@/lib/dayInWords';
import { formatMoney } from '@/lib/money';
import { useTexts } from '@/lib/texts';
import type { Shown } from '@/types/act';

export const CARD =
    'max-w-xl space-y-5 rounded-2xl border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900';

export type Loaded = 'loaded' | 'none' | 'signed_out';

export function useLoad(load: () => Promise<Loaded>) {
    const [state, setState] = useState<Loaded | 'loading'>('loaded');
    const start = async () => {
        if (state === 'loading') return;
        setState('loading');
        setState(await load());
    };
    const failure = state === 'none' || state === 'signed_out' ? state : null;
    return { isLoading: state === 'loading', failure, start, forget: () => setState('loaded') };
}

export function SaveCard({
    card,
    title,
    empty,
    onLoadAgain = async () => 'loaded',
    drawShown = (shown) => <ShownLines shown={shown} />,
    isRefused = false,
    whenChanged,
    children,
}: {
    card: Card;
    title: string;
    empty: Filling;
    /** Fills the card with what is there now, and says whether it did. Only a card that changes something needs it. */
    onLoadAgain?: () => Promise<Loaded>;
    /** How the card shows what the door worked out. */
    drawShown?: (shown: Shown) => ReactNode;
    /** The page knows that the door refuses this card now. So it has no Save, and no sentence that asks for a press. */
    isRefused?: boolean;
    /** The sentence when somebody else changed what the card is about, when it is not the shop. */
    whenChanged?: string;
    children: ReactNode;
}) {
    const { view, act } = card;
    const { t } = useTexts();
    const { isLoading, failure, start, forget } = useLoad(onLoadAgain);
    const form = useRef<HTMLFormElement>(null);
    const focus = useFocusAfterPress();
    /** The door is not asked while a number of the words waits. */
    const open = view.words?.read?.open.at(0);

    useEffect(forget, [view.says]);

    // A card that comes back with its sentence, because the day is open again, was not pressed.
    const told = useRef(view.says);
    useEffect(() => {
        if (told.current === view.says) return;
        told.current = view.says;
        if (view.says?.kind !== 'needs_blank') return;
        const why = form.current?.querySelector('[role="alert"]');
        moveFocus(why?.parentElement?.querySelector<HTMLElement>('input, select'));
    }, [view.says]);

    return (
        <form
            ref={form}
            tabIndex={-1}
            noValidate
            aria-label={title}
            onSubmit={(event) => {
                event.preventDefault();
                if (!isRefused) void act.press();
            }}
            className={`${CARD} focus:outline-none`}
        >
            {/* While a press is on its way the blanks are only read-only, so the focus and the keyboard of the phone stay. */}
            <fieldset disabled={view.isLocked || isLoading} aria-disabled={view.busy} className="min-w-0 space-y-5">
                {children}
            </fieldset>
            {view.shown && drawShown(view.shown)}
            {failure ? (
                <NotLoaded failure={failure} isKept={act.isKept} />
            ) : isRefused ? null : (
                <Note says={view.says} isLocked={view.isLocked} isKept={act.isKept} whenChanged={whenChanged} />
            )}
            {isRefused ? null : view.says?.kind === 'question' ? (
                <QuestionCard
                    card={card}
                    question={view.says.question}
                    again={t('Save')}
                    onNo={() => {
                        focus.pressed();
                        act.no(empty);
                    }}
                />
            ) : view.says?.kind === 'changed' ? (
                <button type="button" aria-disabled={isLoading} onClick={() => void start()} className={BIG_BUTTON}>
                    {t('Load again')}
                </button>
            ) : (
                <>
                    {open && (
                        <p className="text-base font-medium">
                            {t('Say first where “:number” goes.', { number: open.number })}
                        </p>
                    )}
                    <button
                        ref={focus.here}
                        type="submit"
                        aria-disabled={view.busy || open !== undefined}
                        className={BIG_BUTTON}
                    >
                        {view.busy ? t('One moment…') : view.isLocked ? t('Save again') : t('Save')}
                    </button>
                </>
            )}
            {view.canLeave && !view.busy && (
                <LeaveCard
                    onLeave={() => {
                        act.leave(empty);
                        form.current?.focus();
                    }}
                />
            )}
        </form>
    );
}

function LeaveCard({ onLeave }: { onLeave: () => void }) {
    const { t } = useTexts();
    const [isAsking, setIsAsking] = useState(false);
    const focus = useFocusAfterPress();

    if (!isAsking) {
        return (
            <button
                ref={focus.here}
                type="button"
                onClick={() => setIsAsking(true)}
                className="mx-auto flex min-h-11 items-center px-3 text-base font-semibold text-slate-700 underline underline-offset-4 focus-visible:outline-2 focus-visible:outline-[var(--color-app-action-primary)] dark:text-slate-300"
            >
                {t('Leave this one')}
            </button>
        );
    }
    return (
        <Asked words={t('It may be saved. Look at the entries first. Leave it?')}>
            <button type="button" onClick={onLeave} className={QUIET_BUTTON}>
                {t('Leave it')}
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

/** What the door worked out. No number here comes from the blanks. */
export function ShownLines({ shown }: { shown: Shown }) {
    const { t, locale } = useTexts();
    const places = shown.places ?? [];
    if (shown.lines.length === 0 && places.length === 0) return null;
    return (
        <ul className="divide-y divide-slate-200 rounded-xl bg-slate-50 px-4 text-sm text-slate-700 dark:divide-slate-800 dark:bg-slate-950 dark:text-slate-300">
            {shown.lines.map((line, position) => (
                <li key={`${position}:${line.account_id}`} className="flex justify-between gap-3 py-2.5">
                    <span className="min-w-0 wrap-anywhere">
                        {[line.account, line.person?.name, line.day && dayInWords(line.day, locale, 'long')]
                            .filter(Boolean)
                            .join(' · ')}
                    </span>
                    <span className="tabular-figures shrink-0 font-semibold">
                        {line.side === 'credit' && '−'}
                        {formatMoney(line.amount, shown.currency, { everyDigit: true })}
                    </span>
                </li>
            ))}
            {places.map((place) => (
                <li key={place.place} className="flex justify-between gap-3 py-2.5">
                    <span className="min-w-0 wrap-anywhere">{place.name}</span>
                    {place.is_new && <span className="shrink-0 font-semibold">{t('New')}</span>}
                </li>
            ))}
        </ul>
    );
}
