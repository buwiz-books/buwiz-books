import { useState } from 'react';
import type { FormEvent } from 'react';
import { Link, useForm, usePage } from '@inertiajs/react';
import { KeyRound } from 'lucide-react';
import { AuthField } from '@/components/ui/AuthField';
import { useAuthFailure } from '@/hooks/useAuthFailure';
import { AuthLayout } from '@/layouts/AuthLayout';
import type { SharedProps } from '@/types/books';

export interface ResetPasswordPageProps {
    token: string;
    email: string;
}

export default function ResetPassword({ token, email }: ResetPasswordPageProps) {
    const { auth } = usePage<SharedProps>().props;
    const [passwordsDiffer, setPasswordsDiffer] = useState(false);
    const { failure, failInPlace } = useAuthFailure();
    const form = useForm({ token, email, password: '', password_confirmation: '' });

    const savePassword = (event: FormEvent) => {
        event.preventDefault();
        if (form.processing) return;
        const differ = form.data.password !== form.data.password_confirmation;
        setPasswordsDiffer(differ);
        if (differ) return;
        form.post('/reset-password', {
            ...failInPlace('savePassword', form),
            preserveScroll: 'errors',
            replace: true,
        });
    };

    const change = (field: 'password' | 'password_confirmation', value: string) => {
        form.setData(field, value);
        setPasswordsDiffer(false);
    };

    return (
        <AuthLayout
            title="Choose your password"
            subtitle={
                auth.user && auth.user.email !== email
                    ? `Saving it signs out ${auth.user.email} here and ${email} everywhere else, and then signs you in as ${email}.`
                    : 'Saving it signs you out everywhere else, so save open work there first.'
            }
            icon={KeyRound}
            failure={failure}
            footer={
                <Link
                    href="/login"
                    className="font-semibold text-[var(--color-app-action-primary)] hover:underline dark:text-teal-300"
                >
                    Keep the password as it is
                </Link>
            }
        >
            <form onSubmit={savePassword} className="space-y-4">
                <AuthField label="Email address" type="email" readOnly autoComplete="username" value={email} />
                <AuthField
                    label="New password"
                    type="password"
                    required
                    minLength={8}
                    autoFocus
                    autoComplete="new-password"
                    placeholder="Minimum 8 characters"
                    value={form.data.password}
                    onChange={(event) => change('password', event.target.value)}
                    error={form.errors.password}
                />
                <AuthField
                    label="Confirm password"
                    type="password"
                    required
                    autoComplete="new-password"
                    placeholder="Re-enter password"
                    value={form.data.password_confirmation}
                    onChange={(event) => change('password_confirmation', event.target.value)}
                    error={passwordsDiffer ? 'Passwords do not match.' : form.errors.password_confirmation}
                />

                <button
                    type="submit"
                    disabled={form.processing}
                    className="flex h-11 w-full items-center justify-center rounded-xl bg-gradient-to-r from-[var(--color-app-action-primary)] to-[var(--color-app-action-primary-end)] text-sm font-semibold text-white shadow-sm transition-all hover:opacity-95 disabled:cursor-not-allowed disabled:opacity-60"
                >
                    {form.processing ? 'Saving...' : 'Save and sign in'}
                </button>
            </form>
        </AuthLayout>
    );
}
