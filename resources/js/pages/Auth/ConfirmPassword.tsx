import type { FormEvent } from 'react';
import { Link, useForm, usePage } from '@inertiajs/react';
import { KeyRound } from 'lucide-react';
import { AuthField } from '@/components/ui/AuthField';
import { useAuthFailure } from '@/hooks/useAuthFailure';
import { AuthLayout } from '@/layouts/AuthLayout';
import type { SharedProps } from '@/types/books';

export default function ConfirmPassword() {
    const { auth } = usePage<SharedProps>().props;
    const { failure, failInPlace } = useAuthFailure();
    const form = useForm({ password: '' });

    const confirm = (event: FormEvent) => {
        event.preventDefault();
        if (form.processing) return;
        form.post('/confirm-password', {
            ...failInPlace('confirmPassword', form),
            preserveScroll: 'errors',
            replace: true,
            onError: () => form.reset('password'),
        });
    };

    return (
        <AuthLayout
            title="Confirm your password"
            subtitle="Type your password again before you change how you sign in."
            icon={KeyRound}
            failure={failure}
            footer={
                <Link
                    href="/home"
                    className="font-semibold text-[var(--color-app-action-primary)] hover:underline dark:text-teal-300"
                >
                    Not now, back to Books
                </Link>
            }
        >
            <form onSubmit={confirm} className="space-y-4">
                <input type="email" autoComplete="username" value={auth.user?.email ?? ''} readOnly hidden />
                <AuthField
                    label="Password"
                    type="password"
                    required
                    autoFocus
                    autoComplete="current-password"
                    value={form.data.password}
                    onChange={(event) => form.setData('password', event.target.value)}
                    error={form.errors.password}
                />
                <button
                    type="submit"
                    disabled={form.processing}
                    className="flex h-11 w-full items-center justify-center rounded-xl bg-gradient-to-r from-[var(--color-app-action-primary)] to-[var(--color-app-action-primary-end)] text-sm font-semibold text-white shadow-sm transition-all hover:opacity-95 disabled:cursor-not-allowed disabled:opacity-60"
                >
                    {form.processing ? 'Checking...' : 'Continue'}
                </button>
                <p className="text-center text-xs text-slate-500 dark:text-slate-400">
                    Do you only sign in with email codes?{' '}
                    <Link
                        href="/forgot-password"
                        className="font-semibold text-[var(--color-app-action-primary)] hover:underline dark:text-teal-300"
                    >
                        Set a password first
                    </Link>
                </p>
            </form>
        </AuthLayout>
    );
}
