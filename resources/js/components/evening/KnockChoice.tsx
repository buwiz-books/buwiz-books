import { useEffect, useState } from 'react';
import { usePage } from '@inertiajs/react';
import { QUIET_BUTTON } from '@/components/act/QuestionCard';
import { addThisPhone, lookAtThisPhone, type Added, type ThisPhone } from '@/lib/knock';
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
    offer?: KnockOffer | null;
    /** Asks the server for the newest marks. */
    onPressed: () => void;
}

/**
 * "Knock on this phone at closing time." The page Today shows it beside a saved day of a shop that asks this person.
 *
 * Decided: it is there until this phone is on the list of the person, and nothing remembers a "no", because one line does
 * not stand in the way. The price is that it comes back with each saved day.
 *
 * Decided: only the newest marks of the server say whether this phone is on the list, so the page asks again after every
 * press. The price is one more request.
 */
export function KnockChoice({
    offer,
    shop,
    isSaved,
    onPressed,
}: {
    offer?: KnockOffer | null;
    shop?: string;
    isSaved: boolean;
    onPressed: () => void;
}) {
    if (!offer || !isSaved || !shop || !offer.shops.includes(shop)) return null;
    return (
        <div className="max-w-xl">
            <KnockButton offer={offer} onPressed={onPressed} />
        </div>
    );
}

/** Nothing without an offer of the server, on a phone that is on the list, and in a browser that gets no knock. */
export function KnockButton({ offer, onPressed }: KnockButtonProps) {
    const { t } = useTexts();
    const userId = usePage<SharedProps>().props.auth.user?.id;
    const [phone, setPhone] = useState<ThisPhone | null>(null);
    const [added, setAdded] = useState<Added | null>(null);
    const [busy, setBusy] = useState(false);
    useEffect(() => void lookAtThisPhone().then(setPhone), []);

    if (!offer) return null;
    const add = async () => {
        if (busy) return;
        setBusy(true);
        setAdded(null);
        const answer = await addThisPhone(offer.key, userId);
        setPhone(await lookAtThisPhone());
        setBusy(false);
        setAdded(answer);
        onPressed();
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
    if (phone.mark !== null && offer.marks.includes(phone.mark)) return null;
    return (
        <>
            <button type="button" onClick={() => void add()} aria-disabled={busy} className={QUIET_BUTTON}>
                {busy ? t('One moment…') : t('Knock on this phone at closing time.')}
            </button>
            <p role="status" className="mt-2 text-base empty:mt-0">
                {added?.kind === 'not_allowed' &&
                    t('This phone does not let Books knock. Allow notifications in its settings.')}
                {added?.kind === 'failed' && (added.why ?? t('This phone was not added. Try again.'))}
            </p>
        </>
    );
}
