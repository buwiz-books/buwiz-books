import { useEffect, useState } from 'react';
import { usePage } from '@inertiajs/react';
import { QUIET_BUTTON } from '@/components/act/QuestionCard';
import { addThisPhone, isListed, lookAtThisPhone, type Added, type ThisPhone } from '@/lib/knock';
import { useTexts } from '@/lib/texts';
import type { SharedProps } from '@/types/books';

/** The server gives it only to a person whom a shop asks at closing time, and only while it knocks on phones. */
export interface KnockOffer {
    key: string;
    shops: string[];
    /** The phones of the person. */
    marks: string[];
}

interface KnockButtonProps {
    pushKey: string;
    marks: string[];
    onAdded?: () => void;
}

/**
 * "Knock on this phone at closing time." The page Today shows it beside a saved day of a shop that asks this person.
 *
 * Decided: it is there until this phone is on the list of the person, and nothing remembers a "no", because one line does
 * not stand in the way. The price is that it comes back with each saved day.
 *
 * Decided: an address for an earlier key of the server counts as not listed, because it does not ring any more. The price
 * is that the person presses once more after the server got new keys.
 */
export function KnockChoice({ offer, shop, isSaved }: { offer?: KnockOffer | null; shop?: string; isSaved: boolean }) {
    if (!offer || !isSaved || !shop || !offer.shops.includes(shop)) return null;
    return (
        <div className="max-w-xl">
            <KnockButton pushKey={offer.key} marks={offer.marks} />
        </div>
    );
}

/** Nothing on a phone that is on the list, and in a browser that gets no knock. */
export function KnockButton({ pushKey, marks, onAdded }: KnockButtonProps) {
    const { t } = useTexts();
    const userId = usePage<SharedProps>().props.auth.user?.id;
    const [phone, setPhone] = useState<ThisPhone | null>(null);
    const [added, setAdded] = useState<Added | null>(null);
    const [busy, setBusy] = useState(false);
    useEffect(() => void lookAtThisPhone().then(setPhone), []);

    const add = () => {
        if (busy) return;
        setBusy(true);
        setAdded(null);
        void addThisPhone(pushKey, marks, userId).then((answer) => {
            setBusy(false);
            setAdded(answer);
            if (answer.kind === 'added') onAdded?.();
        });
    };
    if (!phone || phone.kind === 'can_not') return null;
    if (phone.kind === 'home_screen_first')
        return <p className="text-base">{t('Put Books on your Home Screen first. Then it can knock.')}</p>;
    if (added?.kind === 'added')
        return (
            <p role="status" className="text-base font-semibold">
                {t('This phone knocks at closing time.')}
            </p>
        );
    if (isListed(phone.address, pushKey, marks)) return null;
    return (
        <>
            <button type="button" onClick={add} aria-disabled={busy} className={QUIET_BUTTON}>
                {busy ? t('One moment…') : t('Knock on this phone at closing time.')}
            </button>
            <p role="status" className="mt-2 text-base empty:mt-0">
                {added?.kind === 'not_allowed' &&
                    t('This phone does not let Books knock. Allow notifications in its settings.')}
                {added?.kind === 'failed' && t('This phone was not added. Try again.')}
            </p>
        </>
    );
}
