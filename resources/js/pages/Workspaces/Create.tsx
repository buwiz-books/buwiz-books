import { useMemo, useState } from 'react';
import type { FormEvent } from 'react';
import { Head, Link, useForm, usePage } from '@inertiajs/react';
import { ArrowLeft, Building2, Globe, Sparkles } from 'lucide-react';
import { Combobox } from '@/components/ui/Combobox';
import { AppLayout } from '@/layouts/AppLayout';
import { COMMON_TIMEZONES, SUPPORTED_CURRENCIES } from '@/lib/constants';
import { countryOptions, startValuesForCountry } from '@/lib/country';
import { formatMoney, getCurrencyMeta } from '@/lib/money';
import { signOut, useIsSigningOut } from '@/lib/signOut';
import { workspacePath } from '@/types/books';
import type { SharedProps } from '@/types/books';

function slugifyWorkspace(input: string): string {
    return input
        .toLowerCase()
        .trim()
        .replace(/[^a-z0-9]+/g, '-')
        .replace(/^-+|-+$/g, '')
        .slice(0, 48);
}

function slugifyWorkspaceDraft(input: string): string {
    return input
        .toLowerCase()
        .replace(/[^a-z0-9]+/g, '-')
        .replace(/-{2,}/g, '-')
        .replace(/^-+/, '')
        .slice(0, 48);
}

const VAT_REGISTRATION_OPTIONS = [
    {
        preset: 'philippines_smb',
        label: 'Yes, VAT-registered',
        hint: 'Sales accounts start as VATable (12%).',
    },
    {
        preset: 'philippines_smb_non_vat',
        label: 'No, it pays the 3% tax',
        hint: 'Sales accounts start as Non-VAT with the percentage tax code PT010.',
    },
    {
        preset: 'philippines_smb_8_percent',
        label: 'No, it uses the 8% rate',
        hint: 'Sales accounts start as Non-VAT. The 8% income tax rate replaces the 3% tax.',
    },
];

export interface WorkspaceCreateProps {
    countryCodes: string[];
    offersMigration?: boolean;
    defaultCurrency?: string;
    defaultTimezone?: string;
}

export default function WorkspaceCreate({
    countryCodes,
    offersMigration = false,
    defaultCurrency = 'PHP',
    defaultTimezone = 'Asia/Manila',
}: WorkspaceCreateProps) {
    const { auth, workspace, workspaces, can_create_workspace: canCreateWorkspace } = usePage<SharedProps>().props;
    const [slugTouched, setSlugTouched] = useState(false);
    const [currencyTouched, setCurrencyTouched] = useState(false);
    const [timezoneTouched, setTimezoneTouched] = useState(false);
    const isSigningOut = useIsSigningOut();

    const form = useForm({
        name: '',
        slug: '',
        country_code: '',
        functional_currency: defaultCurrency,
        timezone: defaultTimezone,
        blank_for_migration: false,
        coa_preset: '',
        is_practice: false,
    });

    const asksVat = form.data.country_code === 'PH' && !form.data.blank_for_migration;

    const countries = useMemo(() => countryOptions(countryCodes), [countryCodes]);

    const handleCountryChange = (code: string) => {
        const start = startValuesForCountry(code);
        form.setData((data) => ({
            ...data,
            country_code: code,
            functional_currency: currencyTouched ? data.functional_currency : start.currency,
            timezone: timezoneTouched ? data.timezone : start.timezone,
        }));
    };

    const currencyOptions = useMemo(
        () =>
            SUPPORTED_CURRENCIES.map((c) => ({
                value: c.code,
                label: `${c.code} — ${c.name}`,
                sublabel: `Symbol: ${c.symbol} · ${c.minorUnits} decimals`,
            })),
        [],
    );

    const timezoneOptions = COMMON_TIMEZONES;

    const selectedCurrencyMeta = getCurrencyMeta(form.data.functional_currency);

    const handleNameChange = (value: string) => {
        form.setData('name', value);
        if (!slugTouched) {
            form.setData('slug', slugifyWorkspace(value));
        }
    };

    const handleSubmit = (e: FormEvent) => {
        e.preventDefault();
        form.transform((data) => ({
            ...data,
            name: data.name.trim(),
            slug: slugifyWorkspace(data.slug),
            coa_preset: asksVat ? data.coa_preset : null,
        }));
        form.post('/workspaces');
    };

    if (!canCreateWorkspace) {
        return (
            <div className="app-page-bg flex min-h-screen items-center justify-center px-4">
                <Head title="Ask for an invitation — Books" />
                <main className="w-full max-w-md rounded-2xl border border-slate-200 bg-white p-6 text-center shadow-sm dark:border-slate-800 dark:bg-slate-900">
                    <Building2 className="mx-auto h-8 w-8 text-[#2a9d8f]" />
                    <h1 className="mt-3 text-lg font-bold text-slate-900 dark:text-slate-100">
                        {workspaces.length > 0 ? 'You can’t create a workspace' : 'You are not in a workspace yet'}
                    </h1>
                    <p className="mt-2 text-sm text-slate-600 dark:text-slate-300">
                        {workspaces.length > 0
                            ? 'Ask the people who run this server to create it for you.'
                            : 'Ask the owner of your business for an invitation, then open the link in the email.'}
                    </p>
                    {workspaces.length > 0 && (
                        <Link
                            href={workspacePath(workspaces[0].slug, '/transactions')}
                            className="mt-5 flex h-11 items-center justify-center rounded-xl bg-[var(--color-app-action-primary)] px-4 text-sm font-semibold text-white hover:opacity-95"
                        >
                            Back to {workspaces[0].name}
                        </Link>
                    )}
                    <button
                        type="button"
                        onClick={() => signOut(auth.user?.id)}
                        aria-disabled={isSigningOut}
                        className="mt-3 h-11 w-full rounded-xl text-sm font-medium text-slate-600 hover:bg-slate-100 dark:text-slate-300 dark:hover:bg-slate-800"
                    >
                        {isSigningOut ? 'One moment…' : 'Sign out'}
                    </button>
                </main>
            </div>
        );
    }

    const content = (
        <div className="mx-auto max-w-2xl px-4 py-8 sm:px-6">
            <Head title="Create Workspace — Books" />

            {workspace && (
                <Link
                    href={workspacePath(workspace.slug, '/transactions')}
                    className="mb-4 inline-flex items-center gap-1.5 rounded-md text-xs font-medium text-slate-500 transition-colors hover:text-slate-800 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-app-action-primary)] dark:text-slate-400 dark:hover:text-slate-200"
                >
                    <ArrowLeft className="h-3.5 w-3.5" />
                    Back to {workspace.name}
                </Link>
            )}

            <div className="overflow-hidden rounded-2xl border border-slate-200 bg-white shadow-sm dark:border-slate-800 dark:bg-slate-900">
                <div className="books-header-gradient px-6 py-6 text-white">
                    <div className="flex items-center gap-3">
                        <div className="flex h-11 w-11 shrink-0 items-center justify-center rounded-xl bg-white/15 backdrop-blur-xs">
                            <Building2 className="h-6 w-6 text-white" />
                        </div>
                        <div>
                            <h1 className="text-xl font-bold tracking-tight">Create a Workspace</h1>
                            <p className="mt-0.5 text-xs text-white/85">
                                Each workspace has its own Chart of Accounts, ledger, reconciliations, and team roles.
                            </p>
                        </div>
                    </div>
                </div>

                <form onSubmit={handleSubmit} className="space-y-5 p-6">
                    <div>
                        <label
                            htmlFor="workspace-name"
                            className="mb-1.5 block text-xs font-semibold text-slate-700 dark:text-slate-300"
                        >
                            Workspace / Company Name
                        </label>
                        <input
                            id="workspace-name"
                            type="text"
                            required
                            value={form.data.name}
                            onChange={(e) => handleNameChange(e.target.value)}
                            placeholder="Acme Trading"
                            aria-invalid={Boolean(form.errors.name)}
                            aria-describedby={form.errors.name ? 'workspace-name-error' : undefined}
                            className="w-full rounded-xl border border-slate-200 bg-white px-3.5 py-2.5 text-sm text-slate-900 transition-colors focus:border-[#2a9d8f] focus:ring-2 focus:ring-[#2a9d8f]/15 focus:outline-none dark:border-slate-700 dark:bg-slate-950 dark:text-slate-100"
                        />
                        {form.errors.name && (
                            <p
                                id="workspace-name-error"
                                role="alert"
                                className="mt-1 text-xs text-red-600 dark:text-red-400"
                            >
                                {form.errors.name}
                            </p>
                        )}
                    </div>

                    <div>
                        <label
                            htmlFor="workspace-slug"
                            className="mb-1.5 block text-xs font-semibold text-slate-700 dark:text-slate-300"
                        >
                            Workspace URL Slug
                        </label>
                        <div className="flex items-center overflow-hidden rounded-xl border border-slate-200 bg-slate-50 focus-within:border-[#2a9d8f] focus-within:ring-2 focus-within:ring-[#2a9d8f]/15 dark:border-slate-700 dark:bg-slate-800/60">
                            <span className="border-r border-slate-200 px-3 py-2.5 font-mono text-xs text-slate-500 dark:border-slate-700 dark:text-slate-400">
                                /w/
                            </span>
                            <input
                                id="workspace-slug"
                                type="text"
                                required
                                value={form.data.slug}
                                onChange={(e) => {
                                    setSlugTouched(true);
                                    form.setData('slug', slugifyWorkspaceDraft(e.target.value));
                                }}
                                placeholder="acme-trading"
                                onBlur={() => form.setData('slug', slugifyWorkspace(form.data.slug))}
                                aria-invalid={Boolean(form.errors.slug)}
                                aria-describedby={form.errors.slug ? 'workspace-slug-error' : 'workspace-slug-help'}
                                className="w-full bg-white px-3 py-2.5 font-mono text-sm text-slate-900 focus:outline-none dark:bg-slate-950 dark:text-slate-100"
                            />
                        </div>
                        <p id="workspace-slug-help" className="mt-1 text-[11px] text-slate-500 dark:text-slate-400">
                            URL-scoped tenancy lets you keep multiple workspaces open in separate browser tabs safely.
                        </p>
                        {form.errors.slug && (
                            <p
                                id="workspace-slug-error"
                                role="alert"
                                className="mt-1 text-xs text-red-600 dark:text-red-400"
                            >
                                {form.errors.slug}
                            </p>
                        )}
                    </div>

                    <div>
                        <label
                            htmlFor="workspace-country"
                            className="mb-1.5 block text-xs font-semibold text-slate-700 dark:text-slate-300"
                        >
                            Country of the Business
                        </label>
                        <Combobox
                            id="workspace-country"
                            options={countries}
                            value={form.data.country_code}
                            ariaLabel="Country of the business"
                            onChange={handleCountryChange}
                            placeholder="Select country..."
                            searchPlaceholder="Search country..."
                        />
                        <p className="mt-1 text-[11px] text-slate-500 dark:text-slate-400">
                            Books shows the tax screens of this country. BIR screens are only for the Philippines.
                        </p>
                        {form.errors.country_code && (
                            <p role="alert" className="mt-1 text-xs text-red-600 dark:text-red-400">
                                {form.errors.country_code}
                            </p>
                        )}
                    </div>

                    <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                        <div>
                            <label
                                htmlFor="workspace-currency"
                                className="mb-1.5 block text-xs font-semibold text-slate-700 dark:text-slate-300"
                            >
                                Functional (Base) Currency
                            </label>
                            <Combobox
                                id="workspace-currency"
                                options={currencyOptions}
                                value={form.data.functional_currency}
                                ariaLabel="Functional base currency"
                                onChange={(val) => {
                                    setCurrencyTouched(true);
                                    form.setData('functional_currency', val);
                                }}
                                placeholder="Select currency..."
                                searchPlaceholder="Search ISO code or currency..."
                            />
                            {form.errors.functional_currency && (
                                <p role="alert" className="mt-1 text-xs text-red-600 dark:text-red-400">
                                    {form.errors.functional_currency}
                                </p>
                            )}
                        </div>

                        <div>
                            <label
                                htmlFor="workspace-timezone"
                                className="mb-1.5 block text-xs font-semibold text-slate-700 dark:text-slate-300"
                            >
                                Reporting Timezone
                            </label>
                            <Combobox
                                id="workspace-timezone"
                                options={timezoneOptions}
                                value={form.data.timezone}
                                ariaLabel="Reporting timezone"
                                onChange={(val) => {
                                    setTimezoneTouched(true);
                                    form.setData('timezone', val);
                                }}
                                placeholder="Select timezone..."
                                searchPlaceholder="Search IANA timezone..."
                            />
                            {form.errors.timezone && (
                                <p role="alert" className="mt-1 text-xs text-red-600 dark:text-red-400">
                                    {form.errors.timezone}
                                </p>
                            )}
                        </div>
                    </div>

                    {offersMigration && (
                        <fieldset className="space-y-2">
                            <legend className="mb-1.5 block text-xs font-semibold text-slate-700 dark:text-slate-300">
                                Workspace Setup
                            </legend>
                            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                                <label
                                    className={`flex cursor-pointer items-start gap-2.5 rounded-xl border p-3 text-xs transition-colors ${
                                        !form.data.blank_for_migration
                                            ? 'border-[#2a9d8f] bg-emerald-50/50 dark:border-[#2a9d8f] dark:bg-emerald-950/30'
                                            : 'border-slate-200 bg-white hover:border-slate-300 dark:border-slate-700 dark:bg-slate-950'
                                    }`}
                                >
                                    <input
                                        type="radio"
                                        name="workspace_setup"
                                        checked={!form.data.blank_for_migration}
                                        onChange={() => form.setData('blank_for_migration', false)}
                                        className="mt-0.5 accent-[#2a9d8f]"
                                    />
                                    <div>
                                        <div className="font-semibold text-slate-900 dark:text-slate-100">
                                            Standard workspace
                                        </div>
                                        <p className="mt-0.5 text-[11px] text-slate-500 dark:text-slate-400">
                                            Seeds default Chart of Accounts and tax codes for immediate use.
                                        </p>
                                    </div>
                                </label>
                                <label
                                    className={`flex cursor-pointer items-start gap-2.5 rounded-xl border p-3 text-xs transition-colors ${
                                        form.data.blank_for_migration
                                            ? 'border-[#2a9d8f] bg-emerald-50/50 dark:border-[#2a9d8f] dark:bg-emerald-950/30'
                                            : 'border-slate-200 bg-white hover:border-slate-300 dark:border-slate-700 dark:bg-slate-950'
                                    }`}
                                >
                                    <input
                                        type="radio"
                                        name="workspace_setup"
                                        checked={form.data.blank_for_migration}
                                        onChange={() => form.setData('blank_for_migration', true)}
                                        className="mt-0.5 accent-[#2a9d8f]"
                                    />
                                    <div>
                                        <div className="font-semibold text-slate-900 dark:text-slate-100">
                                            Blank for QuickBooks migration
                                        </div>
                                        <p className="mt-0.5 text-[11px] text-slate-500 dark:text-slate-400">
                                            Empty workspace with no seeded accounts or tax codes for v1 QBO import.
                                        </p>
                                    </div>
                                </label>
                            </div>
                        </fieldset>
                    )}

                    {asksVat && (
                        <fieldset className="space-y-2">
                            <legend className="mb-1.5 block text-xs font-semibold text-slate-700 dark:text-slate-300">
                                Is the business registered for VAT?
                            </legend>
                            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
                                {VAT_REGISTRATION_OPTIONS.map((option) => (
                                    <label
                                        key={option.preset}
                                        className={`flex cursor-pointer items-start gap-2.5 rounded-xl border p-3 text-xs transition-colors ${
                                            form.data.coa_preset === option.preset
                                                ? 'border-[#2a9d8f] bg-emerald-50/50 dark:border-[#2a9d8f] dark:bg-emerald-950/30'
                                                : 'border-slate-200 bg-white hover:border-slate-300 dark:border-slate-700 dark:bg-slate-950'
                                        }`}
                                    >
                                        <input
                                            type="radio"
                                            name="vat_registration"
                                            required
                                            checked={form.data.coa_preset === option.preset}
                                            onChange={() => form.setData('coa_preset', option.preset)}
                                            className="mt-0.5 accent-[#2a9d8f]"
                                        />
                                        <div>
                                            <div className="font-semibold text-slate-900 dark:text-slate-100">
                                                {option.label}
                                            </div>
                                            <p className="mt-0.5 text-[11px] text-slate-500 dark:text-slate-400">
                                                {option.hint}
                                            </p>
                                        </div>
                                    </label>
                                ))}
                            </div>
                        </fieldset>
                    )}

                    <label className="flex min-h-11 cursor-pointer items-center gap-2.5 text-sm font-semibold text-slate-900 dark:text-slate-100">
                        <input
                            type="checkbox"
                            checked={form.data.is_practice}
                            onChange={(e) => form.setData('is_practice', e.target.checked)}
                            className="size-5 accent-[#2a9d8f]"
                        />
                        Only for practice. Nothing goes out.
                    </label>

                    {form.data.functional_currency && (
                        <div className="rounded-xl border border-emerald-200/70 bg-emerald-50/60 p-4 dark:border-emerald-900/50 dark:bg-emerald-950/30">
                            <div className="flex items-start gap-3">
                                <Sparkles className="mt-0.5 h-4 w-4 shrink-0 text-[#2a9d8f]" />
                                <div className="min-w-0 flex-1 text-xs">
                                    <div className="font-semibold text-slate-900 dark:text-slate-100">
                                        Functional Currency Preview ({selectedCurrencyMeta.code})
                                    </div>
                                    <div className="mt-1 flex flex-wrap items-center gap-x-4 gap-y-1 text-slate-600 dark:text-slate-300">
                                        <span className="tabular-figures font-mono font-semibold text-emerald-700 dark:text-emerald-300">
                                            {formatMoney('125430.50', form.data.functional_currency)}
                                        </span>
                                        <span className="inline-flex items-center gap-1 text-[11px] text-slate-500 dark:text-slate-400">
                                            <Globe className="h-3 w-3" />
                                            {form.data.timezone}
                                        </span>
                                    </div>
                                    <p className="mt-1.5 text-[11px] text-slate-500 dark:text-slate-400">
                                        Foreign-currency transactions convert to {selectedCurrencyMeta.code} with
                                        explicit exchange rates and exact decimal precision.
                                    </p>
                                </div>
                            </div>
                        </div>
                    )}

                    <div className="flex flex-col-reverse gap-2 border-t border-slate-100 pt-4 sm:flex-row sm:justify-end dark:border-slate-800">
                        {workspace && (
                            <Link
                                href={workspacePath(workspace.slug, '/transactions')}
                                className="flex h-10 items-center justify-center rounded-xl border border-slate-200 px-4 text-sm font-medium text-slate-700 transition-colors hover:bg-slate-50 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-app-action-primary)] dark:border-slate-700 dark:text-slate-200 dark:hover:bg-slate-800"
                            >
                                Cancel
                            </Link>
                        )}
                        <button
                            type="submit"
                            disabled={
                                form.processing ||
                                !form.data.name.trim() ||
                                !form.data.slug.trim() ||
                                !form.data.country_code ||
                                !form.data.functional_currency ||
                                (asksVat && !form.data.coa_preset)
                            }
                            className="flex h-10 items-center justify-center rounded-xl bg-gradient-to-r from-[var(--color-app-action-primary)] to-[var(--color-app-action-primary-end)] px-5 text-sm font-semibold text-white shadow-sm transition-opacity hover:opacity-95 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-app-action-primary)] disabled:cursor-not-allowed disabled:opacity-60"
                        >
                            {form.processing ? 'Creating workspace...' : 'Create Workspace'}
                        </button>
                    </div>
                </form>
            </div>
        </div>
    );

    if (workspace) {
        return <AppLayout>{content}</AppLayout>;
    }

    return <div className="app-page-bg min-h-screen py-6">{content}</div>;
}
