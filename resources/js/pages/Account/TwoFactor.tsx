import { useState } from 'react';
import type { FormEvent } from 'react';
import { Link, useForm } from '@inertiajs/react';
import { ShieldCheck } from 'lucide-react';
import { AuthField } from '@/components/ui/AuthField';
import { useAuthFailure } from '@/hooks/useAuthFailure';
import { AuthLayout } from '@/layouts/AuthLayout';

const PRIMARY_BUTTON =
    'flex h-11 w-full items-center justify-center rounded-xl bg-gradient-to-r from-[var(--color-app-action-primary)] to-[var(--color-app-action-primary-end)] text-sm font-semibold text-white shadow-sm transition-all hover:opacity-95 disabled:cursor-not-allowed disabled:opacity-60';
const SECONDARY_BUTTON =
    'flex h-10 w-full items-center justify-center rounded-xl border border-slate-200 text-sm font-semibold text-slate-700 transition-colors hover:bg-slate-50 disabled:cursor-not-allowed disabled:opacity-60 dark:border-slate-700 dark:text-slate-200 dark:hover:bg-slate-800';
const PAGE = '/account/two-factor';

export interface TwoFactorPageProps {
    setup: { qr_code: string; key: string } | null;
    /** Null while two-factor sign-in is off. */
    recoveryCodes: string[] | null;
}

export default function TwoFactor({ setup, recoveryCodes }: TwoFactorPageProps) {
    const { failure, failInPlace } = useAuthFailure();
    const [codesShown, setCodesShown] = useState(false);
    const [turningOff, setTurningOff] = useState(false);
    const form = useForm({ code: '' });
    const inPlace = { ...failInPlace('changeTwoFactor', form), preserveScroll: true };

    const turnOn = (event: FormEvent) => {
        event.preventDefault();
        if (form.processing) return;
        form.patch(PAGE, {
            ...inPlace,
            onSuccess: () => setCodesShown(true),
            onError: () => form.reset('code'),
        });
    };

    const turnOff = () =>
        form.delete(PAGE, {
            ...inPlace,
            onSuccess: () => {
                setTurningOff(false);
                setCodesShown(false);
                form.reset();
            },
        });

    const isOn = recoveryCodes !== null;

    return (
        <AuthLayout
            title="Two-factor sign-in"
            subtitle={
                isOn
                    ? 'It is on. Signing in also asks for a code from your authenticator app.'
                    : 'Signing in also asks for a code from an app on your phone, so a stolen password is not enough.'
            }
            icon={ShieldCheck}
            failure={failure}
            footer={
                <Link
                    href="/home"
                    className="font-semibold text-[var(--color-app-action-primary)] hover:underline dark:text-teal-300"
                >
                    Back to Books
                </Link>
            }
        >
            {isOn ? (
                <div className="space-y-4">
                    {codesShown ? (
                        <section aria-labelledby="recovery-codes">
                            <h2
                                id="recovery-codes"
                                className="text-sm font-semibold text-slate-900 dark:text-slate-100"
                            >
                                Recovery codes
                            </h2>
                            <p className="mt-1 text-xs text-slate-600 dark:text-slate-400">
                                Save these somewhere you can reach without your phone. Each one signs you in once if you
                                lose it.
                            </p>
                            {recoveryCodes.length > 0 ? (
                                <ul className="mt-3 grid grid-cols-1 gap-1.5 rounded-xl bg-slate-100 p-3.5 font-mono text-xs text-slate-800 select-all dark:bg-slate-800/80 dark:text-slate-100">
                                    {recoveryCodes.map((code) => (
                                        <li key={code} className="wrap-anywhere">
                                            {code}
                                        </li>
                                    ))}
                                </ul>
                            ) : (
                                <p className="mt-3 text-xs font-medium text-amber-700 dark:text-amber-300">
                                    You have used all of them. Get new ones below.
                                </p>
                            )}
                            <button
                                type="button"
                                disabled={form.processing}
                                onClick={() => form.post(`${PAGE}/recovery-codes`, inPlace)}
                                className={`mt-3 ${SECONDARY_BUTTON}`}
                            >
                                Replace with new codes
                            </button>
                        </section>
                    ) : (
                        <button type="button" onClick={() => setCodesShown(true)} className={SECONDARY_BUTTON}>
                            Show recovery codes ({recoveryCodes.length} left)
                        </button>
                    )}

                    {turningOff ? (
                        <div className="rounded-xl border border-red-200 p-3.5 dark:border-red-900/60">
                            <p className="text-xs text-slate-700 dark:text-slate-300">
                                Your password or an email code alone will sign you in again, and your other devices are
                                signed out.
                            </p>
                            <div className="mt-3 flex gap-2">
                                <button
                                    type="button"
                                    autoFocus
                                    disabled={form.processing}
                                    onClick={() => setTurningOff(false)}
                                    className={SECONDARY_BUTTON}
                                >
                                    Keep it on
                                </button>
                                <button
                                    type="button"
                                    disabled={form.processing}
                                    onClick={turnOff}
                                    className="flex h-10 w-full items-center justify-center rounded-xl bg-red-600 text-sm font-semibold text-white transition-colors hover:bg-red-700 disabled:cursor-not-allowed disabled:opacity-60"
                                >
                                    Turn off
                                </button>
                            </div>
                        </div>
                    ) : (
                        <button
                            type="button"
                            onClick={() => setTurningOff(true)}
                            className="flex h-10 w-full items-center justify-center rounded-xl text-sm font-semibold text-red-600 transition-colors hover:bg-red-50 hover:text-red-700 dark:hover:text-red-300 dark:text-red-400 dark:hover:bg-red-950/40"
                        >
                            Turn off, or change phone
                        </button>
                    )}
                </div>
            ) : setup ? (
                <form onSubmit={turnOn} className="space-y-4">
                    <p className="text-xs text-slate-600 dark:text-slate-400">
                        Scan this with an authenticator app, such as Google Authenticator or 1Password.
                    </p>
                    <img
                        src={`data:image/svg+xml;utf8,${encodeURIComponent(setup.qr_code)}`}
                        alt="QR code for your authenticator app"
                        className="mx-auto h-48 w-48 rounded-xl bg-white p-2"
                    />
                    <p className="text-center text-xs text-slate-600 dark:text-slate-400">
                        Can&apos;t scan it? Type this key into the app:
                        <span className="mt-1 block font-mono text-slate-900 wrap-anywhere select-all dark:text-slate-100">
                            {setup.key}
                        </span>
                    </p>
                    <AuthField
                        label="Code from the app"
                        type="text"
                        inputMode="numeric"
                        required
                        autoComplete="one-time-code"
                        placeholder="123456"
                        value={form.data.code}
                        onChange={(event) => form.setData('code', event.target.value)}
                        error={form.errors.code}
                    />
                    <button type="submit" disabled={form.processing} className={PRIMARY_BUTTON}>
                        {form.processing ? 'Saving...' : 'Turn on'}
                    </button>
                    <button
                        type="button"
                        disabled={form.processing}
                        onClick={() => form.delete(`${PAGE}/setup`, { ...inPlace, onSuccess: () => form.reset() })}
                        className={SECONDARY_BUTTON}
                    >
                        Cancel
                    </button>
                    <p className="text-center text-xs text-slate-500 dark:text-slate-400">
                        Turning it on signs you out everywhere else.
                    </p>
                </form>
            ) : (
                <button
                    type="button"
                    disabled={form.processing}
                    onClick={() => form.post(PAGE, inPlace)}
                    className={PRIMARY_BUTTON}
                >
                    Set up
                </button>
            )}
        </AuthLayout>
    );
}
