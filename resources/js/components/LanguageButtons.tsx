import { useState } from 'react';
import { router, usePage } from '@inertiajs/react';

const LANGUAGES = [
    { locale: 'en', name: 'English' },
    { locale: 'fil', name: 'Tagalog' },
] as const;

export function LanguageButtons({ picked }: { picked?: string }) {
    const { url } = usePage();
    const [saving, setSaving] = useState(false);

    const pick = (locale: string) =>
        router.patch(
            '/account/language',
            { locale, back: url.split('#')[0] },
            { preserveScroll: true, onStart: () => setSaving(true), onFinish: () => setSaving(false) },
        );

    return (
        <div className="grid grid-cols-2 gap-3">
            {LANGUAGES.map(({ locale, name }) => (
                <button
                    key={locale}
                    type="button"
                    lang={locale}
                    aria-pressed={picked === locale}
                    disabled={saving}
                    onClick={() => pick(locale)}
                    className={`h-14 rounded-xl border text-base font-semibold transition-colors disabled:opacity-60 ${
                        picked === locale
                            ? 'border-[var(--color-app-action-primary)] bg-[var(--color-app-action-primary)] text-white'
                            : 'border-slate-300 bg-white text-slate-900 hover:bg-slate-100 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-100 dark:hover:bg-slate-800'
                    }`}
                >
                    {name}
                </button>
            ))}
        </div>
    );
}
