import { useEffect, useState } from 'react';
import type { FormEvent } from 'react';
import { Head, Link, useForm, usePage } from '@inertiajs/react';
import { MailCheck, Monitor, Moon, Sun } from 'lucide-react';
import { useTheme } from '@/components/ThemeContext';
import { CodeInput } from '@/components/ui/CodeInput';
import { useAuthFailure } from '@/hooks/useAuthFailure';
import { signOut, useIsSigningOut } from '@/lib/signOut';
import type { SharedProps } from '@/types/books';

const RESEND_WAIT_SECONDS = 60;

export interface VerifyEmailPageProps {
    email: string;
    codeSent: boolean;
    status?: string | null;
}

export default function VerifyEmail({ email, codeSent, status }: VerifyEmailPageProps) {
    const { mode, cycle } = useTheme();
    const { auth, workspaces } = usePage<SharedProps>().props;
    const [codeInputKey, setCodeInputKey] = useState(0);
    const [resendWait, setResendWait] = useState(codeSent ? RESEND_WAIT_SECONDS : 0);
    const { failure, failInPlace } = useAuthFailure();
    const isSigningOut = useIsSigningOut();

    const sendForm = useForm({});
    const codeForm = useForm({ code: '' });

    useEffect(() => {
        if (resendWait <= 0) return;
        const timer = window.setTimeout(() => setResendWait((seconds) => seconds - 1), 1000);
        return () => window.clearTimeout(timer);
    }, [resendWait]);

    const emptyCodeInput = () => {
        codeForm.reset();
        setCodeInputKey((key) => key + 1);
    };

    const sendCode = () => {
        if (sendForm.processing || codeForm.processing) return;
        sendForm.post('/verify-email/code', {
            ...failInPlace('sendCode', sendForm),
            preserveScroll: true,
            replace: true,
            onSuccess: () => {
                emptyCodeInput();
                codeForm.clearErrors();
                setResendWait(RESEND_WAIT_SECONDS);
            },
        });
    };

    const confirm = () => {
        if (codeForm.processing) return;
        codeForm.post('/verify-email', {
            ...failInPlace('checkCode', codeForm),
            preserveScroll: 'errors',
            replace: true,
            onError: emptyCodeInput,
        });
    };

    const handleSubmit = (event: FormEvent) => {
        event.preventDefault();
        confirm();
    };

    const ThemeIcon = mode === 'dark' ? Moon : mode === 'system' ? Monitor : Sun;

    return (
        <div className="login-page relative">
            <Head title="Confirm your email — Books" />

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
                        <MailCheck className="h-7 w-7 text-white" />
                    </div>
                    <h1 className="login-title">Confirm your email</h1>
                    <p className="login-subtitle">
                        {codeSent ? 'Enter the 6-digit code we sent to ' : "We'll send a 6-digit code to "}
                        <strong className="font-semibold wrap-anywhere text-slate-700 dark:text-slate-200">
                            {email}
                        </strong>
                        . You need a confirmed email to create or join a workspace, and to invite people.
                    </p>
                </div>

                {failure && (
                    <p role="alert" className="mb-4 text-center text-xs text-red-600 dark:text-red-400">
                        {failure}
                    </p>
                )}
                {status && !failure && (
                    <div
                        role="status"
                        className={`mb-4 rounded-xl border border-emerald-200 bg-emerald-50 px-3.5 py-2.5 text-xs font-medium wrap-anywhere text-emerald-800 dark:border-emerald-900/60 dark:bg-emerald-950/40 dark:text-emerald-200 ${sendForm.processing ? 'invisible' : ''}`}
                    >
                        {status}
                    </div>
                )}

                {codeSent ? (
                    <form onSubmit={handleSubmit} className="space-y-4">
                        <CodeInput
                            key={codeInputKey}
                            error={failure ? undefined : codeForm.errors.code}
                            onChange={(code) => codeForm.setData('code', code)}
                            onComplete={confirm}
                        />

                        <button
                            type="submit"
                            disabled={codeForm.processing || codeForm.data.code.length !== 6}
                            className="flex h-11 w-full items-center justify-center rounded-xl bg-gradient-to-r from-[var(--color-app-action-primary)] to-[var(--color-app-action-primary-end)] text-sm font-semibold text-white shadow-sm transition-all hover:opacity-95 disabled:cursor-not-allowed disabled:opacity-60"
                        >
                            {codeForm.processing ? 'Confirming...' : 'Confirm email'}
                        </button>

                        <div className="space-y-1.5 text-center text-xs text-slate-500 dark:text-slate-400">
                            <p>The code works for 10 minutes. If you can&apos;t find it, look in your spam folder.</p>
                            {resendWait > 0 ? (
                                <p>Send a new code in {resendWait}s</p>
                            ) : (
                                <button
                                    type="button"
                                    aria-disabled={sendForm.processing || codeForm.processing}
                                    onClick={sendCode}
                                    className="font-semibold text-[var(--color-app-action-primary)] hover:underline aria-disabled:opacity-60 dark:text-teal-300"
                                >
                                    {sendForm.processing ? 'Sending code...' : 'Send a new code'}
                                </button>
                            )}
                        </div>
                    </form>
                ) : (
                    <div className="space-y-4">
                        {codeForm.errors.code && !failure && (
                            <p role="alert" className="text-center text-xs text-red-600 dark:text-red-400">
                                This code no longer works. Ask for a new one.
                            </p>
                        )}
                        <button
                            type="button"
                            autoFocus
                            disabled={sendForm.processing}
                            onClick={sendCode}
                            className="flex h-11 w-full items-center justify-center rounded-xl bg-gradient-to-r from-[var(--color-app-action-primary)] to-[var(--color-app-action-primary-end)] text-sm font-semibold text-white shadow-sm transition-all hover:opacity-95 disabled:cursor-not-allowed disabled:opacity-60"
                        >
                            {sendForm.processing ? 'Sending code...' : 'Send 6-digit code'}
                        </button>
                    </div>
                )}

                <div className="mt-6 border-t border-slate-100 pt-5 text-center text-xs text-slate-500 dark:border-slate-800 dark:text-slate-400">
                    {workspaces.length > 0 ? (
                        <Link
                            href="/home"
                            className="font-semibold text-[var(--color-app-action-primary)] hover:underline dark:text-teal-300"
                        >
                            Not now, back to Books
                        </Link>
                    ) : (
                        <>
                            Wrong address?{' '}
                            <button
                                type="button"
                                onClick={() => signOut(auth.user?.id)}
                                aria-disabled={isSigningOut}
                                className="font-semibold text-[var(--color-app-action-primary)] hover:underline dark:text-teal-300"
                            >
                                {isSigningOut ? 'One moment…' : 'Sign out'}
                            </button>{' '}
                            and sign up again.
                        </>
                    )}
                </div>
            </div>
        </div>
    );
}
