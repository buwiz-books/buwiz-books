import { useEffect, useState } from 'react';
import { Link } from '@inertiajs/react';
import { ChipsBlank, PickBlank } from '@/components/act/Blank';
import { NotLoaded, QUIET_BUTTON, useFocusAfterPress } from '@/components/act/QuestionCard';
import { CARD, SaveCard, useLoad } from '@/components/act/SaveCard';
import { UndoButton } from '@/components/act/SavedCard';
import { SimpleLayout } from '@/layouts/SimpleLayout';
import { useAnswer } from '@/lib/act';
import { useNewest, WAIT_MS } from '@/lib/askPage';
import { formatMoney } from '@/lib/money';
import { useTexts, type Translate } from '@/lib/texts';
import { workspacePath } from '@/types/books';

export interface BusinessLine {
    name: string;
    slug: string;
    currency: string;
    is_practice: boolean;
    state: 'saved' | 'open' | 'rest' | 'no_shop' | 'not_loaded';
    /** What its shops sold. Nothing while no day is saved. */
    sold: string | null;
}

export interface HappenedLine {
    receipt_id: string;
    slug: string;
    business: string;
    currency: string;
    action: 'shop.save' | 'cost.save' | 'start.numbers' | 'day.close' | 'day.fix' | 'day.rest' | 'question.answer';
    person: string;
    what: string;
    account: string | null;
    amount: string | null;
    may_undo: boolean;
}

export interface TaughtAnswer {
    receipt_id: string;
    slug: string;
    business: string;
    what: string;
    account: string;
}

export interface AskedQuestion {
    id: string;
    slug: string;
    business: string;
    asks: 'cost_word' | 'receipts';
    /** The English text, which is the key of its translation. */
    words: string;
    blanks: Record<string, string>;
    accounts: Array<{ id: string; name: string }>;
    asked_at: string;
}

export interface TodayIndexProps {
    businesses: BusinessLine[];
    /** The server adds. Nothing when no number is there, or when they are in two currencies. */
    together: { sold: string; currency: string; is_so_far: boolean } | null;
    happened: HappenedLine[];
    question: AskedQuestion | null;
    /** How many questions wait, with the one that is shown. */
    questions: number;
    /** Every answer that holds always, in the businesses where the person may teach. */
    taught: TaughtAnswer[];
}

function isWhole({ businesses, together, happened, question, questions, taught }: Partial<TodayIndexProps>): boolean {
    return (
        Array.isArray(businesses) &&
        Array.isArray(happened) &&
        Array.isArray(taught) &&
        together !== undefined &&
        question !== undefined &&
        typeof questions === 'number'
    );
}

export default function TodayIndex(given: TodayIndexProps) {
    const { t } = useTexts();
    const { newest, ask } = useNewest<TodayIndexProps>('/today', given, isWhole);
    const { businesses, together, happened, question, questions, taught } = newest;
    const askAgain = () => void ask(WAIT_MS);
    const { isLoading, failure, start } = useLoad(async () => {
        const answer = await ask(WAIT_MS);
        return answer.kind === 'values' ? 'loaded' : answer.kind;
    });

    return (
        <SimpleLayout title={t('All my businesses')}>
            <section className={CARD}>
                {together && (
                    <div>
                        <h2 className="text-base font-semibold text-slate-600 dark:text-slate-400">
                            {together.is_so_far ? t('Sold so far') : t('Sold today')}
                        </h2>
                        <p className="tabular-figures text-4xl font-bold wrap-anywhere">
                            {formatMoney(together.sold, together.currency, { hideZeroCentavos: true })}
                        </p>
                    </div>
                )}
                <ul className="divide-y divide-slate-200 dark:divide-slate-800">
                    {businesses.map((business) => (
                        <Business key={business.slug} business={business} />
                    ))}
                </ul>
                {businesses.some(({ state }) => state === 'not_loaded') && (
                    <>
                        {failure && <NotLoaded failure={failure} />}
                        <button
                            type="button"
                            aria-disabled={isLoading}
                            onClick={() => void start()}
                            className={QUIET_BUTTON}
                        >
                            {isLoading ? t('One moment…') : t('Load again')}
                        </button>
                    </>
                )}
            </section>
            {happened.length > 0 && (
                <section className={CARD}>
                    <h2 className="text-base font-bold">{t('What happened')}</h2>
                    <ul className="divide-y divide-slate-200 dark:divide-slate-800">
                        {happened.map((line) => (
                            <Happened key={line.receipt_id} line={line} onUndone={askAgain} />
                        ))}
                    </ul>
                </section>
            )}
            {question && (
                <QuestionToAnswer
                    key={`${question.id}:${question.asked_at}`}
                    question={question}
                    others={questions - 1}
                    onAnswered={askAgain}
                />
            )}
            {taught.length > 0 && (
                <section className={CARD}>
                    <h2 className="text-base font-bold">{t('From now on')}</h2>
                    <ul className="divide-y divide-slate-200 dark:divide-slate-800">
                        {taught.map(({ receipt_id: id, slug, business, what, account }) => (
                            <LineWithUndo
                                key={id}
                                receiptId={id}
                                slug={slug}
                                words={`${what} → ${account}`}
                                detail={business}
                                undo={t('Forget')}
                                onUndone={askAgain}
                            />
                        ))}
                    </ul>
                </section>
            )}
        </SimpleLayout>
    );
}

function wordsOfState(state: BusinessLine['state'], t: Translate): string | null {
    switch (state) {
        case 'saved':
            return null;
        case 'open':
            return t('Still open');
        case 'rest':
            return t('We were closed');
        case 'no_shop':
            return t('No shop yet');
        case 'not_loaded':
            return t('Not loaded');
    }
}

function Business({ business }: { business: BusinessLine }) {
    const { t } = useTexts();
    const { name, slug, currency, is_practice: isPractice, state, sold } = business;
    const words = wordsOfState(state, t);
    return (
        <li>
            <Link
                href={workspacePath(slug, state === 'no_shop' ? '' : '/today')}
                className="flex min-h-14 items-center justify-between gap-3 py-2 hover:underline focus-visible:outline-2 focus-visible:outline-[var(--color-app-action-primary)]"
            >
                <span className="min-w-0 text-base font-semibold wrap-anywhere">
                    {name}
                    {isPractice && (
                        <span className="ml-2 rounded-md bg-amber-100 px-2 py-0.5 text-sm font-semibold text-amber-950 dark:bg-amber-950 dark:text-amber-100">
                            {t('Practice')}
                        </span>
                    )}
                </span>
                <span className="shrink-0 text-right">
                    {sold !== null && (
                        <span className="tabular-figures block text-lg font-bold">
                            {formatMoney(sold, currency, { hideZeroCentavos: true })}
                        </span>
                    )}
                    {words && (
                        <span className="block text-sm font-semibold text-amber-800 dark:text-amber-300">{words}</span>
                    )}
                </span>
            </Link>
        </li>
    );
}

function wordsOf({ action, person, what, account }: HappenedLine, t: Translate): string {
    const values = { person, what, account: account ?? '' };
    switch (action) {
        case 'day.close':
            return t(':person closed :what', values);
        case 'day.fix':
            return t(':person fixed the day of :what', values);
        case 'day.rest':
            return t(':person wrote a rest day for :what', values);
        case 'start.numbers':
            return t(':person wrote the first numbers of :what', values);
        case 'shop.save':
            return t(':person saved the shop :what', values);
        case 'cost.save':
            return t(':person saved a cost: :what', values);
        case 'question.answer':
            return t(':person answered: :what is :account', values);
    }
}

function Happened({ line, onUndone }: { line: HappenedLine; onUndone: () => void }) {
    const { t } = useTexts();
    const business = line.business === line.what ? null : line.business;
    const amount = line.amount && formatMoney(line.amount, line.currency, { hideZeroCentavos: true });
    const undo = line.action === 'question.answer' ? t('Forget') : t('Undo');
    return (
        <LineWithUndo
            receiptId={line.receipt_id}
            slug={line.slug}
            words={wordsOf(line, t)}
            detail={[business, amount].filter(Boolean).join(' · ')}
            undo={line.may_undo ? undo : null}
            onUndone={onUndone}
        />
    );
}

interface LineProps {
    receiptId: string;
    slug: string;
    words: string;
    detail: string;
    /** The word on the small button. Nothing for a person who can not take it back. */
    undo: string | null;
    onUndone: () => void;
}

/**
 * Decided: a small button opens the Undo of a line, because a long list would ask the door about each line when the page
 * opens. The price is a second press.
 */
function LineWithUndo({ receiptId, slug, words, detail, undo, onUndone }: LineProps) {
    const [isOpen, setIsOpen] = useState(false);
    const focus = useFocusAfterPress();
    return (
        <li className="space-y-3 py-2">
            <div className="flex min-h-11 items-center justify-between gap-3">
                <p className="min-w-0 wrap-anywhere">
                    <span className="block text-base font-medium">{words}</span>
                    <span className="block text-sm text-slate-600 dark:text-slate-400">{detail}</span>
                </p>
                {undo && !isOpen && (
                    <button
                        type="button"
                        aria-label={`${undo}: ${words}`}
                        onClick={() => {
                            focus.pressed();
                            setIsOpen(true);
                        }}
                        className="flex min-h-11 shrink-0 items-center px-3 text-base font-semibold text-slate-700 underline underline-offset-4 focus-visible:outline-2 focus-visible:outline-[var(--color-app-action-primary)] dark:text-slate-300"
                    >
                        {undo}
                    </button>
                )}
            </div>
            {isOpen && (
                <div ref={focus.here} tabIndex={-1} className="focus:outline-none">
                    <UndoButton receiptId={receiptId} business={slug} onUndone={onUndone} />
                </div>
            )}
        </li>
    );
}

interface QuestionProps {
    question: AskedQuestion;
    others: number;
    onAnswered: () => void;
}

function QuestionToAnswer(props: QuestionProps) {
    switch (props.question.asks) {
        case 'cost_word':
            return <CostWord {...props} />;
        case 'receipts':
            return <Receipts {...props} />;
    }
}

function Heading({ question, others }: Omit<QuestionProps, 'onAnswered'>) {
    const { t, said } = useTexts();
    return (
        <div>
            <h2 className="text-lg font-bold wrap-anywhere">{said(question.words, question.blanks)}</h2>
            <p className="text-sm text-slate-600 dark:text-slate-400">
                {[question.business, others > 0 && t(':count more after this', { count: others })]
                    .filter(Boolean)
                    .join(' · ')}
            </p>
        </div>
    );
}

/** What is left of a card whose page could not load again says that it is saved. */
function CostWord({ question, others, onAnswered }: QuestionProps) {
    const { t, said } = useTexts();
    const card = useAnswer(question.id, question.slug);
    const { says } = card.view;
    const isSaved = says?.kind === 'saved';
    // Somebody else may have answered when the door refuses, so the page asks then too.
    const isOver = isSaved || says?.kind === 'refused';
    useEffect(() => {
        if (isOver) onAnswered();
        // The parent makes a new function each time it draws.
    }, [isOver]);

    if (isSaved) {
        return (
            <section className={CARD}>
                <p role="status" className="text-base font-semibold">
                    {t('Saved')}
                </p>
            </section>
        );
    }
    return (
        <SaveCard
            card={card}
            title={said(question.words, question.blanks)}
            empty={{ blanks: { question: question.id, account: '', holds: 'always' }, filledFrom: '' }}
        >
            <Heading question={question} others={others} />
            <PickBlank
                card={card}
                name="account"
                label={t('It belongs to')}
                none={t('Choose')}
                options={question.accounts}
            />
            <ChipsBlank
                card={card}
                name="holds"
                label={t('For how long?')}
                options={[
                    { id: 'always', name: t('From now on') },
                    { id: 'once', name: t('Only this time') },
                ]}
            />
            <p className="text-sm text-slate-600 dark:text-slate-400">{t('What is saved already does not move.')}</p>
        </SaveCard>
    );
}

function Receipts({ question, others }: QuestionProps) {
    const { t } = useTexts();
    return (
        <section className={CARD}>
            <Heading question={question} others={others} />
            <Link href={workspacePath(question.slug, '')} className={QUIET_BUTTON}>
                {t('Look at the entries')}
            </Link>
        </section>
    );
}
