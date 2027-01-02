import { useState, type ComponentProps } from 'react';
import { usePage } from '@inertiajs/react';
import { Asked, QUIET_BUTTON } from '@/components/act/QuestionCard';
import { hasUnsavedDay } from '@/components/evening/unsent';
import { signOut } from '@/lib/signOut';
import { useTexts } from '@/lib/texts';
import type { SharedProps } from '@/types/books';

/**
 * The one button that signs out. It asks first when a day on this phone is not saved.
 *
 * Decided: every page uses this one, because a sign-out takes what is kept on the phone. The price is that the question
 * stands on pages that know nothing of a day.
 */
export function SignOut({
    askedClassName,
    ...button
}: Pick<ComponentProps<'button'>, 'aria-label' | 'children' | 'className' | 'title'> & {
    /** Where the question stands, when the button has no room for it. */
    askedClassName?: string;
}) {
    const { t } = useTexts();
    const userId = usePage<SharedProps>().props.auth.user?.id;
    const [isAsking, setIsAsking] = useState(false);
    if (!isAsking) {
        return (
            <button
                type="button"
                onClick={() => (hasUnsavedDay(userId) ? setIsAsking(true) : signOut(userId))}
                {...button}
            />
        );
    }
    return (
        <div className={askedClassName}>
            <Asked words={t('A day is not saved yet. It goes from this phone. Sign out?')}>
                <button type="button" onClick={() => signOut(userId)} className={QUIET_BUTTON}>
                    {t('Sign out')}
                </button>
                <button type="button" onClick={() => setIsAsking(false)} className={QUIET_BUTTON}>
                    {t('Keep')}
                </button>
            </Asked>
        </div>
    );
}
