import { useEffect, useState } from 'react';
import { router, usePage } from '@inertiajs/react';
import { QUIET_BUTTON } from '@/components/act/QuestionCard';
import { KnockButton } from '@/components/evening/KnockChoice';
import { lookAtThisPhone, removePhone, tryPhone } from '@/lib/knock';
import { useTexts } from '@/lib/texts';
import type { SharedProps } from '@/types/books';

export interface MyPhone {
    id: string;
    name: string;
    mark: string;
}

/** What a press on a phone of the list led to. */
type Said = { id: string; words: 'busy' | 'rang' | 'no_answer' | 'not_removed' };

/**
 * Decided: a phone that does not exist any more goes from the list by itself, and a mail asks instead. The price is that
 * the person adds it again when it was theirs.
 */
export function MyPhones({ phones, pushKey }: { phones: MyPhone[]; pushKey: string | null }) {
    const { t } = useTexts();
    const userId = usePage<SharedProps>().props.auth.user?.id;
    const [mark, setMark] = useState<string | null>(null);
    const [said, setSaid] = useState<Said | null>(null);
    useEffect(
        () =>
            void lookAtThisPhone().then((phone) =>
                setMark(phone.kind === 'can' ? (phone.address?.mark ?? null) : null),
            ),
        [phones],
    );

    const isBusy = said?.words === 'busy';
    const load = () => router.reload({ only: ['phones'] });
    const press = async (id: string, work: () => Promise<Said['words'] | null>) => {
        if (isBusy) return;
        setSaid({ id, words: 'busy' });
        const words = await work();
        setSaid(words && { id, words });
        // A phone that is gone is off the list by now.
        load();
    };
    const words = {
        busy: t('One moment…'),
        rang: t('It knocks now.'),
        no_answer: t('This phone does not answer.'),
        not_removed: t('This phone was not removed. Try again.'),
    };
    return (
        <div className="space-y-4">
            {phones.length === 0 && <p className="text-base">{t('No phone yet.')}</p>}
            {phones.length > 0 && (
                <ul className="space-y-4">
                    {phones.map(({ id, name, mark: its }) => (
                        <li key={id}>
                            <p className="text-lg font-semibold wrap-anywhere">
                                {name}
                                {its === mark && (
                                    <span className="ml-2 text-sm font-medium text-slate-600 dark:text-slate-400">
                                        {t('This phone')}
                                    </span>
                                )}
                            </p>
                            <div className="mt-2 grid grid-cols-2 gap-2">
                                <button
                                    type="button"
                                    aria-label={`${t('Try it now')}: ${name}`}
                                    aria-disabled={isBusy}
                                    onClick={() =>
                                        void press(id, async () =>
                                            (await tryPhone(id, userId)) ? 'rang' : 'no_answer',
                                        )
                                    }
                                    className={QUIET_BUTTON}
                                >
                                    {t('Try it now')}
                                </button>
                                <button
                                    type="button"
                                    aria-label={`${t('Remove')}: ${name}`}
                                    aria-disabled={isBusy}
                                    onClick={() =>
                                        void press(id, async () =>
                                            (await removePhone(id, its === mark, userId)) ? null : 'not_removed',
                                        )
                                    }
                                    className={QUIET_BUTTON}
                                >
                                    {t('Remove')}
                                </button>
                            </div>
                        </li>
                    ))}
                </ul>
            )}
            <p role="status" className="text-base empty:hidden">
                {said && words[said.words]}
            </p>
            {pushKey && (
                <KnockButton
                    // A removed phone can be added again.
                    key={phones.map(({ id }) => id).join()}
                    pushKey={pushKey}
                    marks={phones.map((phone) => phone.mark)}
                    onAdded={load}
                />
            )}
        </div>
    );
}
