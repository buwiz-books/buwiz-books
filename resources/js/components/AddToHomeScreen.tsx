import { useEffect, useState } from 'react';
import { Share } from 'lucide-react';
import { useTexts } from '@/lib/texts';

type Phone = 'installed' | 'iphone' | 'other';

function detectPhone(): Phone {
    const isInstalled =
        window.matchMedia('(display-mode: standalone)').matches ||
        ('standalone' in navigator && navigator.standalone === true);
    if (isInstalled) return 'installed';
    // An iPad says that it is a Mac.
    const isApple =
        /iPhone|iPad|iPod/.test(navigator.userAgent) ||
        (navigator.userAgent.includes('Macintosh') && navigator.maxTouchPoints > 1);
    return isApple ? 'iphone' : 'other';
}

export function AddToHomeScreen() {
    const { t } = useTexts();
    const [phone, setPhone] = useState<Phone | null>(null);
    useEffect(() => setPhone(detectPhone()), []);

    if (!phone) return null;
    if (phone === 'installed') return <p>{t('Books is on your Home Screen.')}</p>;
    return (
        <>
            <p className="font-semibold">{t('Put Books on your Home Screen')}</p>
            {phone === 'iphone' ? (
                <ol className="mt-3 list-decimal space-y-3 pl-6">
                    <li>
                        {t('In Safari, tap Share.')} <Share aria-hidden className="inline h-5 w-5 align-text-bottom" />{' '}
                        {t('No Share button? Tap ••• first.')}
                    </li>
                    <li>{t('Tap “Add to Home Screen”.')}</li>
                    <li>{t('Tap “Add”.')}</li>
                </ol>
            ) : (
                <p className="mt-2">{t('Open the menu of your browser and tap “Add to Home screen” or “Install”.')}</p>
            )}
        </>
    );
}
