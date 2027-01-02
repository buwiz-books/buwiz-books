import { useState, type ComponentType } from 'react';
import { Link, usePage } from '@inertiajs/react';
import { BookOpen, CalendarDays, Languages, LogOut, Smartphone, Store } from 'lucide-react';
import { Asked, QUIET_BUTTON } from '@/components/act/QuestionCard';
import { hasUnsavedDay } from '@/components/evening/unsent';
import { useIsTouch } from '@/hooks/useBreakpoint';
import { hasAllBusinesses } from '@/lib/atHand';
import { signOut } from '@/lib/signOut';
import { useTexts } from '@/lib/texts';
import { workspacePath, type AtHand, type SharedProps } from '@/types/books';

const LINE =
    'flex min-h-12 w-full items-center gap-3 rounded-xl px-3 text-base font-medium text-slate-700 transition-colors hover:bg-slate-200/70 aria-[current=page]:bg-slate-200/70 aria-[current=page]:font-bold dark:text-slate-200 dark:hover:bg-slate-800 dark:aria-[current=page]:bg-slate-800';

interface MenuLine {
    href: string;
    label: string;
    icon: ComponentType<{ className?: string }>;
}

export function SimpleMenu({ atHand, onNavigate }: { atHand: AtHand; onNavigate?: () => void }) {
    const { props, url } = usePage<SharedProps>();
    const { workspace, workspaces, last_workspace_id: lastId } = props;
    const { t } = useTexts();
    const isPhone = useIsTouch();
    const userId = props.auth.user?.id;
    const [isAsking, setIsAsking] = useState(false);
    const books = workspace ?? workspaces.find(({ id }) => id === lastId) ?? workspaces[0];
    const bookkeeper = t('For the bookkeeper');

    const lines: MenuLine[] = [
        ...(books ? [{ href: workspacePath(books.slug, '/today'), label: t('Today'), icon: CalendarDays }] : []),
        ...(hasAllBusinesses(workspaces.length, atHand)
            ? [{ href: '/today', label: t('All my businesses'), icon: Store }]
            : []),
        { href: '/account#language', label: t('Language'), icon: Languages },
        ...(isPhone ? [{ href: '/account#phone', label: t('This phone'), icon: Smartphone }] : []),
        ...(books
            ? [
                  {
                      href: workspacePath(books.slug, ''),
                      label: workspaces.length > 1 ? `${bookkeeper}: ${books.name}` : bookkeeper,
                      icon: BookOpen,
                  },
              ]
            : []),
    ];

    return (
        <nav aria-label={t('Menu')}>
            <ul className="space-y-1">
                {lines.map(({ href, label, icon: Icon }) => (
                    <li key={href}>
                        <Link
                            href={href}
                            onClick={onNavigate}
                            aria-current={url.split(/[?#]/)[0] === href ? 'page' : undefined}
                            className={LINE}
                        >
                            <Icon className="h-5 w-5 shrink-0" />
                            {label}
                        </Link>
                    </li>
                ))}
                <li>
                    {isAsking ? (
                        <Asked words={t('A day is not saved yet. It goes from this phone. Sign out?')}>
                            <button type="button" onClick={() => signOut(userId)} className={QUIET_BUTTON}>
                                {t('Sign out')}
                            </button>
                            <button type="button" onClick={() => setIsAsking(false)} className={QUIET_BUTTON}>
                                {t('Keep')}
                            </button>
                        </Asked>
                    ) : (
                        <button
                            type="button"
                            onClick={() => (hasUnsavedDay(userId) ? setIsAsking(true) : signOut(userId))}
                            className={LINE}
                        >
                            <LogOut className="h-5 w-5 shrink-0" />
                            {t('Sign out')}
                        </button>
                    )}
                </li>
            </ul>
        </nav>
    );
}
