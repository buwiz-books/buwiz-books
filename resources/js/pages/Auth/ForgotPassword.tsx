import { useEffect, useState } from 'react';
import type { FormEvent } from 'react';
import { Link, useForm, usePage } from '@inertiajs/react';
import { KeyRound } from 'lucide-react';
import { AuthField } from '@/components/ui/AuthField';
import { useAuthFailure } from '@/hooks/useAuthFailure';
import { AuthLayout } from '@/layouts/AuthLayout';
import type { SharedProps } from '@/types/books';

const RESEND_WAIT_SECONDS = 60;

export interface ForgotPasswordPageProps {
    email: string;
    linkIsDead: boolean;
    status?: string | null;
}

export default function ForgotPassword({ email, linkIsDead, status }: ForgotPasswordPageProps) {
    const { auth } = usePage<SharedProps>().props;
    const [sentTo, setSentTo] = useState<string | null>(null);
    const [resendWait, setResendWait] = useState(0);
    const { failure, failInPlace } = useAuthFailure();
    const form = useForm({ email });
    const mustWait = resendWait > 0 && form.data.email === sentTo;

    useEffect(() => {
        if (resendWait <= 0) return;
        const timer = window.setTimeout(() => setResendWait((seconds) => seconds - 1), 1000);
        return () => window.clearTimeout(timer);
    }, [resendWait]);

    const sendLink = (event: FormEvent) => {
        event.preventDefault();
        if (form.processing || mustWait) return;
        form.post('/forgot-password', {
            ...failInPlace('sendLink', form),
            preserveScroll: true,
            replace: true,
            onSuccess: () => {
                setSentTo(form.data.email);
                setResendWait(RESEND_WAIT_SECONDS);
            },
        });
    };

    return (
        <AuthLayout
            title="Set your password"
            subtitle="We'll email you a link. Use it if you forgot your password, or if you never had one."
            icon={KeyRound}
            failure={
                failure ??
                (linkIsDead && !form.processing
                    ? 'This link no longer works. If you got a newer one, use that. Otherwise, ask for a new one.'
                    : null)
            }
            status={status}
            isBusy={form.processing}
            footer={
                <Link
                    href={auth.user ? '/home' : '/login'}
                    className="font-semibold text-[var(--color-app-action-primary)] hover:underline dark:text-teal-300"
                >
                    {auth.user ? 'Not now, back to Books' : 'Back to sign in'}
                </Link>
            }
        >
            <form onSubmit={sendLink} className="space-y-4">
                <AuthField
                    label="Email address"
                    type="email"
                    required
                    autoComplete="email"
                    autoFocus={!email}
                    placeholder="you@company.com"
                    value={form.data.email}
                    onChange={(event) => form.setData('email', event.target.value)}
                    error={form.errors.email}
                />

                <button
                    type="submit"
                    disabled={form.processing || mustWait}
                    className="flex h-11 w-full items-center justify-center rounded-xl bg-gradient-to-r from-[var(--color-app-action-primary)] to-[var(--color-app-action-primary-end)] text-sm font-semibold text-white shadow-sm transition-all hover:opacity-95 disabled:cursor-not-allowed disabled:opacity-60"
                >
                    {form.processing
                        ? 'Sending link...'
                        : mustWait
                          ? `Send a new link in ${resendWait}s`
                          : 'Email me a link'}
                </button>

                <p className="text-center text-xs text-slate-500 dark:text-slate-400">
                    The link works for 60 minutes. If it doesn&apos;t arrive, look in your spam folder
                    {auth.user ? '.' : ', or sign in with an email code.'}
                </p>
            </form>
        </AuthLayout>
    );
}
