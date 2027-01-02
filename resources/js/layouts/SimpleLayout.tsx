import { useEffect, useState } from 'react';
import type { ReactNode } from 'react';
import { Head, usePage } from '@inertiajs/react';
import { BookOpen, Menu, X } from 'lucide-react';
import { LanguageButtons } from '@/components/LanguageButtons';
import { PracticeLine } from '@/components/PracticeLine';
import { SimpleMenu } from '@/components/SimpleMenu';
import { WaitingLine } from '@/components/WaitingLine';
import { useAtHand } from '@/lib/atHand';
import { useTexts } from '@/lib/texts';
import type { SharedProps } from '@/types/books';

export function SimpleLayout({ title, children }: { title: string; children: ReactNode }) {
    const { locale_chosen: localeChosen } = usePage<SharedProps>().props;
    const { t, locale } = useTexts();
    const atHand = useAtHand();
    const [menuOpen, setMenuOpen] = useState(false);
    const MenuIcon = menuOpen ? X : Menu;

    // The server writes the language only when a page loads in full. The pages outside this frame are in English.
    useEffect(() => {
        document.documentElement.lang = locale ?? 'en';
        return () => {
            document.documentElement.lang = 'en';
        };
    }, [locale]);

    return (
        <div className="min-h-screen bg-slate-50 pb-[env(safe-area-inset-bottom)] text-slate-900 dark:bg-slate-950 dark:text-slate-100">
            <Head title={`${title} — Books`} />
            <header className="sticky top-0 z-30 border-b border-slate-200 bg-white pt-[env(safe-area-inset-top)] dark:border-slate-800 dark:bg-slate-900">
                <div className="mx-auto flex h-14 max-w-5xl items-center justify-between px-4">
                    <span className="flex items-center gap-2 text-base font-bold">
                        <BookOpen aria-hidden className="h-5 w-5 text-[#2a9d8f]" />
                        Books
                    </span>
                    {localeChosen && (
                        <button
                            type="button"
                            onClick={() => setMenuOpen(!menuOpen)}
                            aria-label={t('Menu')}
                            aria-expanded={menuOpen}
                            aria-controls="simple-menu"
                            className="flex size-11 items-center justify-center rounded-lg text-slate-700 hover:bg-slate-100 lg:hidden dark:text-slate-200 dark:hover:bg-slate-800"
                        >
                            <MenuIcon className="h-6 w-6" />
                        </button>
                    )}
                </div>
                {localeChosen && (
                    <div
                        id="simple-menu"
                        hidden={!menuOpen}
                        className="absolute inset-x-0 top-full max-h-[calc(100dvh-3.5rem-env(safe-area-inset-top))] overflow-y-auto overscroll-contain border-b border-slate-200 bg-white p-4 shadow-lg lg:hidden dark:border-slate-800 dark:bg-slate-900"
                    >
                        <SimpleMenu atHand={atHand} onNavigate={() => setMenuOpen(false)} />
                    </div>
                )}
            </header>
            <PracticeLine />
            {localeChosen && <WaitingLine waiting={atHand.waiting} />}
            {localeChosen ? (
                <div className="mx-auto grid max-w-5xl gap-6 px-4 py-6 lg:grid-cols-[16rem_minmax(0,1fr)]">
                    <aside className="hidden lg:block">
                        <SimpleMenu atHand={atHand} />
                    </aside>
                    <main className="min-w-0 space-y-6">
                        <h1 className="text-2xl font-bold">{title}</h1>
                        {children}
                    </main>
                </div>
            ) : (
                <main className="mx-auto max-w-md space-y-6 px-4 py-16">
                    <h1 className="text-center text-2xl font-bold">{t('Which language?')}</h1>
                    <LanguageButtons />
                </main>
            )}
        </div>
    );
}
