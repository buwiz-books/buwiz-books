import type { FormEvent } from 'react';
import { Link, useForm } from '@inertiajs/react';
import { ShieldCheck } from 'lucide-react';
import { AuthField } from '@/components/ui/AuthField';
import { useAuthFailure } from '@/hooks/useAuthFailure';
import { AuthLayout } from '@/layouts/AuthLayout';

export default function TwoFactorChallenge() {
    const { failure, failInPlace } = useAuthFailure();
    const form = useForm({ code: '' });

    const signIn = (event: FormEvent) => {
        event.preventDefault();
        if (form.processing) return;
        form.post('/two-factor-challenge', {
            ...failInPlace('checkCode', form),
            preserveScroll: 'errors',
            replace: true,
            onError: () => form.reset('code'),
        });
    };

    return (
        <AuthLayout
            title="Enter your code"
            subtitle="Open your authenticator app and type the 6-digit code it shows for Books."
            icon={ShieldCheck}
            failure={failure}
            footer={
                <Link
                    href="/login"
                    className="font-semibold text-[var(--color-app-action-primary)] hover:underline dark:text-teal-300"
                >
                    Back to sign in
                </Link>
            }
        >
            <form onSubmit={signIn} className="space-y-4">
                <AuthField
                    label="Code"
                    type="text"
                    required
                    autoFocus
                    autoComplete="one-time-code"
                    autoCapitalize="none"
                    spellCheck={false}
                    placeholder="123456"
                    value={form.data.code}
                    onChange={(event) => form.setData('code', event.target.value)}
                    error={form.errors.code}
                />
                <button
                    type="submit"
                    disabled={form.processing}
                    className="flex h-11 w-full items-center justify-center rounded-xl bg-gradient-to-r from-[var(--color-app-action-primary)] to-[var(--color-app-action-primary-end)] text-sm font-semibold text-white shadow-sm transition-all hover:opacity-95 disabled:cursor-not-allowed disabled:opacity-60"
                >
                    {form.processing ? 'Checking...' : 'Sign in'}
                </button>
                <p className="text-center text-xs text-slate-500 dark:text-slate-400">
                    Lost your phone? Type one of your recovery codes instead.
                </p>
            </form>
        </AuthLayout>
    );
}
