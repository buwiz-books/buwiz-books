import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { Link, usePage } from '@inertiajs/react';
import { BOX, EDGE } from '@/components/act/Blank';
import type { Card } from '@/lib/act';
import { useTexts } from '@/lib/texts';
import type { Question, Says } from '@/types/act';
import { workspacePath, type SharedProps } from '@/types/books';

export const BIG_BUTTON =
    'flex min-h-14 w-full items-center justify-center rounded-xl bg-[var(--color-app-action-primary)] px-4 text-lg font-bold text-white hover:opacity-95 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-app-action-primary)] aria-disabled:opacity-60';
export const QUIET_BUTTON =
    'flex min-h-12 w-full items-center justify-center rounded-xl border border-slate-300 bg-white px-4 text-base font-semibold text-slate-800 hover:bg-slate-100 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-app-action-primary)] disabled:opacity-60 aria-disabled:opacity-60 dark:border-slate-700 dark:bg-slate-950 dark:text-slate-100 dark:hover:bg-slate-800';

/**
 * Moves the focus to the result of a press.
 *
 * Decided: not away from a field of another card, because the answer can come while the person types there. The price is
 * that the keyboard does not lead to that result.
 */
export function moveFocus(to: HTMLElement | null | undefined) {
    const at = document.activeElement;
    if (at?.matches('input, textarea, select') && at.closest('form') !== to?.closest('form')) return;
    to?.focus();
}

/** A question on the card. It takes the focus, so the keyboard and the screen reader go on from here. */
export function Asked({ words, children }: { words: string; children: ReactNode }) {
    return (
        <div
            ref={moveFocus}
            tabIndex={-1}
            role="alertdialog"
            aria-label={words}
            className="space-y-3 rounded-xl border border-amber-300 bg-amber-50 p-4 focus:outline-none dark:border-amber-800 dark:bg-amber-950/40"
        >
            <p className="text-base font-semibold text-amber-950 dark:text-amber-100">{words}</p>
            {children}
        </div>
    );
}

/**
 * Gives the focus to the result of a press: `here` is the ref of what the press leads to, and `pressed` is called together
 * with the changes that draw it. The focus moves once, with that drawing, and no later one.
 *
 * Decided: only a press moves the focus, because what the page reads by itself would take the keyboard from a person who
 * types. The price is that a screen reader is not led to what changed in the background.
 */
export function useFocusAfterPress() {
    const result = useRef<HTMLElement>(null);
    const [presses, setPresses] = useState(0);
    const here = useCallback((element: HTMLElement | null) => {
        result.current = element;
    }, []);
    useEffect(() => {
        if (presses > 0) moveFocus(result.current);
    }, [presses]);
    return { pressed: () => setPresses((before) => before + 1), here };
}
export type FocusAfterPress = ReturnType<typeof useFocusAfterPress>;

export function QuestionCard({
    card,
    question,
    again,
    onNo,
}: {
    card: Card;
    question: Question;
    /** The word of the action, for the button that repeats it. */
    again: string;
    onNo: () => void;
}) {
    const { t, said } = useTexts();
    const [words, setWords] = useState('');
    const isGap = question.question === 'gap';
    const isUnanswered = isGap && words.trim() === '';
    const yes = () => {
        switch (question.question) {
            case 'another_one':
                return t('Yes, another one');
            case 'closed_month':
                return t('Write it today');
            case 'look_again':
                return again;
            case 'gap':
                return t('Go on');
            case 'owed_before':
                return t('Yes');
            case 'check_numbers':
                return null;
        }
    };
    const no = () => {
        switch (question.question) {
            case 'another_one':
            case 'closed_month':
            case 'look_again':
            case 'owed_before':
                return t('No');
            case 'gap':
            case 'check_numbers':
                return t('Back to the numbers');
        }
    };
    const yesLabel = yes();
    return (
        <Asked words={said(question.words)}>
            {isGap && (
                <input
                    id="gap"
                    aria-label={t('What happened?')}
                    autoComplete="off"
                    maxLength={120}
                    value={words}
                    onChange={(event) => setWords(event.target.value)}
                    className={`${BOX} ${EDGE} text-base`}
                />
            )}
            {yesLabel && (
                <button
                    type="button"
                    aria-disabled={isUnanswered}
                    onClick={() => !isUnanswered && void card.act.yes(words)}
                    className={BIG_BUTTON}
                >
                    {yesLabel}
                </button>
            )}
            <button type="button" onClick={onNo} className={QUIET_BUTTON}>
                {no()}
            </button>
        </Asked>
    );
}

function Line({ words }: { words: string }) {
    return (
        <p className="rounded-xl bg-slate-100 px-4 py-3 text-base font-medium text-slate-900 dark:bg-slate-800 dark:text-slate-100">
            {words}
        </p>
    );
}

/**
 * One line about the last answer. The blanks and the questions speak for themselves.
 *
 * Decided: the link to a day names the business of the receipt, because a page can show receipts of more than one. The
 * price is that there is no link where no business is known.
 */
export function Note({
    says,
    isLocked = false,
    isKept = false,
    isUndo = false,
    business,
    whenChanged,
}: {
    says: Says | null;
    isLocked?: boolean;
    /** Whether the tab or the phone really holds the numbers. */
    isKept?: boolean;
    /** An Undo has no numbers of its own. */
    isUndo?: boolean;
    /** The business of the receipt, when the page does not say it. */
    business?: string;
    /** What was changed by somebody else, when it is not the shop. */
    whenChanged?: string;
}) {
    const { t, said } = useTexts();
    const { url, props } = usePage<SharedProps>();
    const slug = business ?? props.workspace?.slug;
    const words = () => {
        switch (says?.kind) {
            case undefined:
            case 'question':
            case 'saved':
                return null;
            case 'check':
                return t('Is this right? Press again.');
            case 'needs_blank':
                return t('Something is missing.');
            case 'refused':
                return said(says.why);
            case 'changed':
                return whenChanged ?? t('This shop was changed. Load it again.');
            case 'no_answer':
                if (isUndo) return t('No answer yet. Press Undo again.');
                if (isLocked) return t('No answer yet. Save again.');
                return isKept
                    ? t('No answer yet. Your numbers are kept. Press again.')
                    : t('No answer yet. Try again.');
            case 'signed_out':
                return isKept ? t('You are signed out. Your numbers are kept.') : t('You are signed out.');
            case 'stopped':
                return says.why ? said(says.why) : t('Not saved. Reload the page and try again.');
        }
    };
    const line = words();
    return (
        <div role="status">
            {line && <Line words={line} />}
            {says?.kind === 'refused' && says.fixDay && slug && (
                <Link
                    href={`${workspacePath(slug, '/today')}?${new URLSearchParams({ ...says.fixDay }).toString()}#fix`}
                    className={`${QUIET_BUTTON} mt-3`}
                >
                    {t('Fix the day')}
                </Link>
            )}
            {says?.kind === 'signed_out' && (
                <Link href={url} className={`${QUIET_BUTTON} mt-3`}>
                    {t('Sign in')}
                </Link>
            )}
        </div>
    );
}

export function NotLoaded({ failure, isKept = false }: { failure: 'none' | 'signed_out'; isKept?: boolean }) {
    const { t } = useTexts();
    if (failure === 'signed_out') return <Note says={{ kind: 'signed_out' }} isKept={isKept} />;
    return (
        <div role="status">
            <Line words={t('No answer yet. Try again.')} />
        </div>
    );
}
