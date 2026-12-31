import { router } from '@inertiajs/react';
import React, { useEffect, useState } from 'react';
import { Modal } from '@/components/ui/Modal';
import { workspacePath, type CoaPresetCatalog, type CoaPresetPreview } from '@/types/books';
import { postJson } from './requests';

interface PresetPickerModalProps {
    isOpen: boolean;
    onClose: () => void;
    workspaceSlug: string;
    initialCatalog?: CoaPresetCatalog | null;
}

type Step = 'choose' | 'preview' | 'done';

export interface PresetApplied {
    created: number;
    mappings_written: number;
    tax_codes_added: number;
    tax_codes_linked: number;
}

const DEFAULT_CATALOG: CoaPresetCatalog = {
    applied_preset_id: null,
    recommended_preset_id: 'ph_general_business',
    presets: [
        {
            id: 'ph_general_business',
            version: 1,
            label: 'Philippine General Business (BIR-Ready)',
            description:
                'Complete double-entry chart of accounts with VAT, EWT, and BIR income/expense metadata ready for buwiz-forms.',
            industries: ['general', 'services', 'trading'],
            account_count: 58,
        },
        {
            id: 'saas_startup',
            version: 1,
            label: 'SaaS & Technology Startup',
            description:
                'Subscription revenue, deferred revenue, cloud hosting COGS, software tools, and contractor expenses.',
            industries: ['saas', 'software'],
            account_count: 52,
        },
        {
            id: 'professional_services',
            version: 1,
            label: 'Professional Services & Agency',
            description:
                'Consulting retainers, project billings, subcontractor costs, and withholding-tax-ready expense accounts.',
            industries: ['agency', 'consulting', 'accounting'],
            account_count: 46,
        },
    ],
};

const secondaryButton =
    'h-11 cursor-pointer rounded-lg border border-gray-200 bg-white px-4 text-sm font-semibold text-[var(--color-app-text-navy)] transition-colors hover:bg-[#f5f6f9] dark:border-slate-600 dark:bg-slate-700 dark:text-slate-200 dark:hover:bg-slate-600';
const primaryButton =
    'h-11 cursor-pointer rounded-lg bg-[var(--color-app-header-teal)] px-4 text-sm font-semibold text-white transition-colors hover:bg-[#248f82] disabled:cursor-not-allowed disabled:opacity-50';

function plural(count: number, singular: string, pluralWord = `${singular}s`): string {
    return count === 1 ? singular : pluralWord;
}

/** What the template changes when it is applied. */
export const PresetChanges: React.FC<{ preview: CoaPresetPreview }> = ({ preview }) => {
    if (preview.is_noop) {
        return (
            <p className="text-sm text-[#6b7c93] dark:text-slate-400">
                {preview.warnings.length > 0
                    ? 'Nothing more to add.'
                    : 'Nothing to do — this template is already fully applied.'}
            </p>
        );
    }

    return (
        <ul className="mb-3 space-y-1 text-sm text-[#6b7c93] dark:text-slate-300">
            <li>
                <strong className="tabular-figures">{preview.will_create.length}</strong>{' '}
                {plural(preview.will_create.length, 'category', 'categories')} will be created
            </li>
            {preview.will_reuse.length > 0 && (
                <li>
                    <strong className="tabular-figures">{preview.will_reuse.length}</strong> existing{' '}
                    {plural(preview.will_reuse.length, 'category', 'categories')} will be reused as-is
                </li>
            )}
            {preview.will_fill_subtype.length > 0 && (
                <li>
                    <strong className="tabular-figures">{preview.will_fill_subtype.length}</strong>{' '}
                    {plural(preview.will_fill_subtype.length, 'category', 'categories')} will have a missing subtype
                    filled in: {preview.will_fill_subtype.map((a) => a.name).join(', ')}
                </li>
            )}
            <li>
                <strong className="tabular-figures">{preview.will_map.length}</strong> category{' '}
                {plural(preview.will_map.length, 'mapping')} will be set
                {preview.keeps_existing_mappings > 0 &&
                    ` (${preview.keeps_existing_mappings} you already set ${plural(preview.keeps_existing_mappings, 'is', 'are')} left alone)`}
            </li>
            {preview.will_add_tax_codes.length > 0 && (
                <li>
                    <strong className="tabular-figures">{preview.will_add_tax_codes.length}</strong> tax{' '}
                    {plural(preview.will_add_tax_codes.length, 'code')} will be added:{' '}
                    {preview.will_add_tax_codes.map((t) => t.code).join(', ')}
                </li>
            )}
            {preview.will_link_tax_codes.length > 0 && (
                <li>
                    <strong className="tabular-figures">{preview.will_link_tax_codes.length}</strong> tax{' '}
                    {plural(preview.will_link_tax_codes.length, 'code')} without a category will get one:{' '}
                    {preview.will_link_tax_codes.map((t, index, codes) => (
                        <React.Fragment key={t.code}>
                            {index > 0 && ', '}
                            <span className="whitespace-nowrap">{t.code}</span>
                            {codes[index + 1]?.account_number !== t.account_number &&
                                ` (${t.account_number} ${t.account_name})`}
                        </React.Fragment>
                    ))}
                </li>
            )}
            {preview.changes_preset && <li>This becomes the template of the workspace</li>}
            <li className="pt-1 text-xs">No categories are removed, renamed, or re-typed.</li>
        </ul>
    );
};

export const PresetAppliedCounts: React.FC<{ applied: PresetApplied }> = ({ applied }) => (
    <p className="tabular-figures text-sm text-[#6b7c93] dark:text-slate-400">
        {applied.created} {plural(applied.created, 'category', 'categories')} created and {applied.mappings_written}{' '}
        {plural(applied.mappings_written, 'mapping')} set.
        {applied.tax_codes_added > 0 &&
            ` ${applied.tax_codes_added} tax ${plural(applied.tax_codes_added, 'code')} added.`}
        {applied.tax_codes_linked > 0 &&
            ` ${applied.tax_codes_linked} tax ${plural(applied.tax_codes_linked, 'code')} linked.`}
    </p>
);

export const PresetPickerModal: React.FC<PresetPickerModalProps> = ({
    isOpen,
    onClose,
    workspaceSlug,
    initialCatalog,
}) => {
    const [step, setStep] = useState<Step>('choose');
    const [catalog, setCatalog] = useState<CoaPresetCatalog>(initialCatalog ?? DEFAULT_CATALOG);
    const [selectedId, setSelectedId] = useState<string | null>(null);
    const [preview, setPreview] = useState<CoaPresetPreview | null>(null);
    const [error, setError] = useState<string | null>(null);
    const [isPreviewing, setIsPreviewing] = useState(false);
    const [isApplying, setIsApplying] = useState(false);
    const [applied, setApplied] = useState<PresetApplied | null>(null);

    useEffect(() => {
        if (initialCatalog) {
            setCatalog(initialCatalog);
        }
    }, [initialCatalog]);

    useEffect(() => {
        if (!isOpen || initialCatalog) return;
        let cancelled = false;
        fetch(workspacePath(workspaceSlug, '/accounts/presets'), {
            headers: { Accept: 'application/json' },
        })
            .then((res) => (res.ok ? res.json() : null))
            .then((data: CoaPresetCatalog | null) => {
                if (!cancelled && data && Array.isArray(data.presets)) {
                    setCatalog(data);
                }
            })
            .catch(() => {
                // Fall back to default catalog when endpoint is unavailable in static preview.
            });
        return () => {
            cancelled = true;
        };
    }, [isOpen, initialCatalog, workspaceSlug]);

    const handlePreview = async () => {
        if (!selectedId) return;
        setIsPreviewing(true);
        setError(null);
        try {
            const data = await postJson<CoaPresetPreview>(
                workspacePath(workspaceSlug, '/accounts/presets/preview'),
                { preset_id: selectedId, options: { on_conflict: 'renumber' } },
                'Unable to preview template.',
            );
            setPreview(data);
            setStep('preview');
        } catch (err) {
            setError(err instanceof Error ? err.message : 'Unable to preview template.');
        } finally {
            setIsPreviewing(false);
        }
    };

    const handleApply = async () => {
        if (!preview) return;
        setIsApplying(true);
        setError(null);
        try {
            const data = await postJson<PresetApplied>(
                workspacePath(workspaceSlug, '/accounts/presets/apply'),
                {
                    preset_id: preview.preset_id,
                    expected_plan_hash: preview.plan_hash,
                    options: { on_conflict: 'renumber' },
                },
                'Unable to apply template.',
            );
            setApplied(data);
            setStep('done');
            router.reload({ only: ['accounts', 'presetCatalog'] });
        } catch (err) {
            setError(err instanceof Error ? err.message : 'Unable to apply template.');
        } finally {
            setIsApplying(false);
        }
    };

    const handleClose = () => {
        setStep('choose');
        setSelectedId(null);
        setPreview(null);
        setApplied(null);
        setError(null);
        onClose();
    };

    const hasConflicts = (preview?.conflicts.length ?? 0) > 0;

    const footer = (
        <>
            {step === 'choose' && (
                <>
                    <button type="button" onClick={handleClose} className={secondaryButton}>
                        Cancel
                    </button>
                    <button
                        type="button"
                        disabled={!selectedId || isPreviewing}
                        onClick={handlePreview}
                        className={primaryButton}
                    >
                        {isPreviewing ? 'Checking…' : 'Continue'}
                    </button>
                </>
            )}
            {step === 'preview' && preview && (
                <>
                    <button type="button" onClick={() => setStep('choose')} className={secondaryButton}>
                        Back
                    </button>
                    <button
                        type="button"
                        disabled={preview.is_noop || isApplying}
                        onClick={handleApply}
                        className={primaryButton}
                    >
                        {isApplying ? 'Applying…' : 'Apply template'}
                    </button>
                </>
            )}
            {step === 'done' && (
                <button type="button" onClick={handleClose} className={primaryButton}>
                    Done
                </button>
            )}
        </>
    );

    return (
        <Modal
            open={isOpen}
            onClose={handleClose}
            title="Start from a template"
            mobile="fullscreen"
            size="md"
            footer={footer}
        >
            {error && (
                <div className="mb-3 rounded-lg border border-red-300 bg-red-50 px-3 py-2 text-sm text-red-700 dark:border-red-900/60 dark:bg-red-950/30 dark:text-red-300">
                    {error}
                </div>
            )}

            {step === 'choose' && (
                <>
                    <p className="mb-3 text-sm text-[#6b7c93] dark:text-slate-400">
                        Each template creates a complete chart of accounts and fills in every category mapping so
                        transactions and reconciliations can post straight away. Nothing you already have is renamed,
                        retyped, or deleted.
                    </p>
                    <div className="flex flex-col gap-2">
                        {catalog.presets.map((preset) => {
                            const isRecommended = preset.id === catalog.recommended_preset_id;
                            const isApplied = preset.id === catalog.applied_preset_id;
                            const isSelected = preset.id === selectedId;
                            return (
                                <button
                                    key={preset.id}
                                    type="button"
                                    onClick={() => setSelectedId(preset.id)}
                                    className={`cursor-pointer rounded-xl border p-3 text-left transition-all ${
                                        isSelected
                                            ? 'border-[var(--color-app-header-teal)] bg-[#f0f9f9] dark:bg-slate-700'
                                            : 'border-gray-200 hover:bg-[#f5f6f9] dark:border-slate-600 dark:hover:bg-slate-700'
                                    }`}
                                >
                                    <div className="mb-1 flex items-center gap-2">
                                        <span className="font-semibold text-[var(--color-app-text-navy)] dark:text-slate-100">
                                            {preset.label}
                                        </span>
                                        {isRecommended && (
                                            <span className="rounded bg-[var(--color-app-header-teal)] px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide text-white">
                                                Recommended
                                            </span>
                                        )}
                                        {isApplied && (
                                            <span className="rounded bg-gray-200 px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide text-[#6b7c93] dark:bg-slate-600 dark:text-slate-300">
                                                Applied
                                            </span>
                                        )}
                                    </div>
                                    <div className="text-xs text-[#6b7c93] dark:text-slate-400">
                                        {preset.description}
                                    </div>
                                    <div className="tabular-figures mt-1 text-xs text-[#6b7c93] dark:text-slate-500">
                                        {preset.account_count} {plural(preset.account_count, 'category', 'categories')}
                                    </div>
                                </button>
                            );
                        })}
                    </div>
                </>
            )}

            {step === 'preview' && preview && (
                <>
                    <div className="mb-2 text-sm font-semibold text-[var(--color-app-text-navy)] dark:text-slate-100">
                        {preview.preset_label}
                    </div>

                    <PresetChanges preview={preview} />

                    {hasConflicts && (
                        <div className="mb-3 rounded-lg border border-amber-300 bg-amber-50 px-3 py-2 text-sm text-amber-800 dark:border-amber-900/60 dark:bg-amber-950/30 dark:text-amber-200">
                            <div className="mb-1 font-semibold">
                                {preview.conflicts.length} category number
                                {preview.conflicts.length === 1 ? ' is' : 's are'} already in use by a different account
                                type
                            </div>
                            <ul className="space-y-0.5 text-xs">
                                {preview.conflicts.slice(0, 5).map((c) => (
                                    <li key={c.account_number}>
                                        <span className="font-mono">{c.account_number}</span> is{' '}
                                        {c.existing_account_type}, template expects {c.preset_account_type}
                                    </li>
                                ))}
                            </ul>
                            <div className="mt-1 text-xs">
                                Applying will give the template&apos;s categories new numbers instead. Your existing
                                accounts are not touched.
                            </div>
                        </div>
                    )}

                    {preview.warnings.length > 0 && (
                        <ul className="mb-3 max-h-48 space-y-0.5 overflow-y-auto text-xs text-[#6b7c93] dark:text-slate-400">
                            {preview.warnings.map((w) => (
                                <li key={w}>• {w}</li>
                            ))}
                        </ul>
                    )}

                    {preview.will_create.length > 0 && (
                        <details className="text-xs text-[#6b7c93] dark:text-slate-400">
                            <summary className="cursor-pointer select-none py-2">
                                Show the {preview.will_create.length}{' '}
                                {plural(preview.will_create.length, 'category', 'categories')}
                            </summary>
                            <ul className="mt-2 max-h-48 space-y-0.5 overflow-y-auto">
                                {preview.will_create.map((a) => (
                                    <li key={`${a.account_number}-${a.name}`}>
                                        <span className="tabular-figures font-mono">{a.account_number}</span> {a.name}
                                        {a.renumbered_from && (
                                            <span className="text-amber-600"> (was {a.renumbered_from})</span>
                                        )}
                                    </li>
                                ))}
                            </ul>
                        </details>
                    )}
                </>
            )}

            {step === 'done' && applied && (
                <div className="py-6 text-center">
                    <div className="mx-auto mb-3 flex h-12 w-12 items-center justify-center rounded-full bg-emerald-100 text-emerald-600 dark:bg-emerald-950/50 dark:text-emerald-400">
                        <svg
                            width="24"
                            height="24"
                            viewBox="0 0 24 24"
                            fill="none"
                            stroke="currentColor"
                            strokeWidth="2.5"
                        >
                            <path d="M20 6L9 17l-5-5" />
                        </svg>
                    </div>
                    <div className="mb-1 font-semibold text-[var(--color-app-text-navy)] dark:text-slate-100">
                        Chart of accounts ready
                    </div>
                    <PresetAppliedCounts applied={applied} />
                </div>
            )}
        </Modal>
    );
};

export default PresetPickerModal;
