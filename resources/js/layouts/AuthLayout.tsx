import type { ComponentType, ReactNode } from 'react';
import { Head } from '@inertiajs/react';
import { Monitor, Moon, Sun } from 'lucide-react';
import { useTheme } from '@/components/ThemeContext';

export interface AuthLayoutProps {
    title: string;
    subtitle: ReactNode;
    icon: ComponentType<{ className?: string }>;
    failure?: string | null;
    status?: string | null;
    /** Hides the status, because screen readers announce the same text only when it appears again. */
    isBusy?: boolean;
    footer: ReactNode;
    children: ReactNode;
}

export function AuthLayout({
    title,
    subtitle,
    icon: Icon,
    failure,
    status,
    isBusy = false,
    footer,
    children,
}: AuthLayoutProps) {
    const { mode, cycle } = useTheme();
    const ThemeIcon = mode === 'dark' ? Moon : mode === 'system' ? Monitor : Sun;

    return (
        <div className="login-page relative">
            <Head title={`${title} — Books`} />

            <button
                type="button"
                onClick={cycle}
                aria-label={`Theme is ${mode}; switch theme`}
                className="fixed top-4 right-4 z-10 flex h-10 w-10 items-center justify-center rounded-xl border border-slate-200 bg-white/90 text-slate-600 shadow-xs backdrop-blur transition-colors hover:bg-slate-100 dark:border-slate-700 dark:bg-slate-900/90 dark:text-slate-300 dark:hover:bg-slate-800"
            >
                <ThemeIcon className="h-4 w-4" />
            </button>

            <div className="login-card">
                <div className="login-logo">
                    <div className="login-logo-icon">
                        <Icon className="h-7 w-7 text-white" />
                    </div>
                    <h1 className="login-title">{title}</h1>
                    <p className="login-subtitle wrap-anywhere">{subtitle}</p>
                </div>

                {failure && (
                    <p role="alert" className="mb-4 text-center text-xs text-red-600 dark:text-red-400">
                        {failure}
                    </p>
                )}
                {status && !failure && (
                    <div
                        role="status"
                        className={`mb-4 rounded-xl border border-emerald-200 bg-emerald-50 px-3.5 py-2.5 text-xs font-medium wrap-anywhere text-emerald-800 dark:border-emerald-900/60 dark:bg-emerald-950/40 dark:text-emerald-200 ${isBusy ? 'invisible' : ''}`}
                    >
                        {status}
                    </div>
                )}

                {children}

                <div className="mt-6 border-t border-slate-100 pt-5 text-center text-xs text-slate-500 dark:border-slate-800 dark:text-slate-400">
                    {footer}
                </div>
            </div>
        </div>
    );
}
