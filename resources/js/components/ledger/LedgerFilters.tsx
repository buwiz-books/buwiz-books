import { ChevronDown, Search, X } from 'lucide-react';
import { type ReactNode, useEffect, useId, useMemo, useRef, useState } from 'react';
import { useEscapeKeyWithRestore, useFocusTrap } from '@/hooks/useOverlayBehavior';
import { parseDecimalInput } from '@/lib/money';

export type LedgerSourceType = 'manual' | 'import' | 'invoice' | 'bill' | 'reconciliation' | 'system';
export type LedgerMatchedStatus = 'matched' | 'unmatched';

export interface FilterOption {
    id: string;
    label: string;
}

interface LedgerFiltersProps {
    isOpen: boolean;
    onClose: () => void;
    typeFilter: string[];
    onTypeFilterChange: (types: string[]) => void;
    statusFilter: string[];
    onStatusFilterChange: (statuses: string[]) => void;
    sourceFilter: LedgerSourceType[];
    onSourceFilterChange: (sources: LedgerSourceType[]) => void;
    matchedFilter: LedgerMatchedStatus[];
    onMatchedFilterChange: (matched: LedgerMatchedStatus[]) => void;
    amountMin: string;
    amountMax: string;
    onAmountMinChange: (val: string) => void;
    onAmountMaxChange: (val: string) => void;
    partyFilter: string[];
    onPartyFilterChange: (ids: string[]) => void;
    partyOptions: FilterOption[];
    departmentFilter: string[];
    onDepartmentFilterChange: (ids: string[]) => void;
    departmentOptions: FilterOption[];
    locationFilter: string[];
    onLocationFilterChange: (ids: string[]) => void;
    locationOptions: FilterOption[];
    onClearAll: () => void;
}

const TRANSACTION_TYPES: FilterOption[] = [
    { id: 'pay_in', label: 'Pay In / Income' },
    { id: 'pay_out', label: 'Pay Out / Expense' },
    { id: 'transfer', label: 'Transfer' },
    { id: 'journal', label: 'Journal Entry' },
];

const STATUS_OPTIONS: FilterOption[] = [
    { id: 'draft', label: 'Unsettled (Draft)' },
    { id: 'posted', label: 'Reconciled / Posted' },
    { id: 'void', label: 'Voided' },
];

const SOURCE_OPTIONS: Array<{ id: LedgerSourceType; label: string }> = [
    { id: 'manual', label: 'Manual' },
    { id: 'import', label: 'Import' },
    { id: 'invoice', label: 'Invoice' },
    { id: 'bill', label: 'Bill' },
    { id: 'reconciliation', label: 'Reconciliation' },
    { id: 'system', label: 'System' },
];

const MATCHED_OPTIONS: Array<{ id: LedgerMatchedStatus; label: string }> = [
    { id: 'matched', label: 'Matched' },
    { id: 'unmatched', label: 'Unmatched' },
];

/** The number of an amount filter, or nothing while the text in it is not a number. */
export function filterAmount(typed: string): string | null {
    return parseDecimalInput(typed, { allowNegative: true });
}

function toggleValue<T extends string>(list: T[], value: T): T[] {
    return list.includes(value) ? list.filter((v) => v !== value) : [...list, value];
}

export default function LedgerFilters({
    isOpen,
    onClose,
    typeFilter,
    onTypeFilterChange,
    statusFilter,
    onStatusFilterChange,
    sourceFilter,
    onSourceFilterChange,
    matchedFilter,
    onMatchedFilterChange,
    amountMin,
    amountMax,
    onAmountMinChange,
    onAmountMaxChange,
    partyFilter,
    onPartyFilterChange,
    partyOptions,
    departmentFilter,
    onDepartmentFilterChange,
    departmentOptions,
    locationFilter,
    onLocationFilterChange,
    locationOptions,
    onClearAll,
}: LedgerFiltersProps) {
    const panelRef = useRef<HTMLDivElement>(null);
    useEscapeKeyWithRestore(isOpen, onClose);
    useFocusTrap(isOpen, panelRef);

    useEffect(() => {
        if (!isOpen) return;
        const onPointerDown = (event: MouseEvent) => {
            if (panelRef.current && !panelRef.current.contains(event.target as Node)) onClose();
        };
        document.addEventListener('mousedown', onPointerDown);
        return () => document.removeEventListener('mousedown', onPointerDown);
    }, [isOpen, onClose]);

    if (!isOpen) return null;

    const activeAmounts = [amountMin, amountMax].filter(filterAmount).length;
    const totalActive =
        typeFilter.length +
        statusFilter.length +
        sourceFilter.length +
        matchedFilter.length +
        activeAmounts +
        partyFilter.length +
        departmentFilter.length +
        locationFilter.length;

    return (
        <>
            <div className="fixed inset-0 z-30 bg-slate-900/10 dark:bg-black/60" aria-hidden="true" />
            <div
                ref={panelRef}
                data-testid="ledger-filters-drawer"
                role="dialog"
                aria-modal="true"
                aria-label="Ledger filters"
                className="fixed inset-y-0 right-0 z-40 flex w-80 max-w-[90vw] flex-col border-l border-slate-200 bg-white shadow-xl dark:border-slate-700 dark:bg-slate-900"
            >
                {/* Header */}
                <div className="flex items-center justify-between border-b border-slate-200 px-4 py-3 dark:border-slate-700">
                    <div className="flex items-center gap-2">
                        <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">Filters</h2>
                        {totalActive > 0 && (
                            <span className="rounded-full bg-teal-50 px-2 py-0.5 text-[11px] font-semibold text-[var(--color-app-header-teal)] dark:bg-teal-950/60 dark:text-teal-300">
                                {totalActive}
                            </span>
                        )}
                    </div>
                    <div className="flex items-center gap-2">
                        {totalActive > 0 && (
                            <button
                                type="button"
                                onClick={onClearAll}
                                className="cursor-pointer text-xs font-medium text-[var(--color-app-header-teal)] hover:underline"
                            >
                                Clear all
                            </button>
                        )}
                        <button
                            type="button"
                            onClick={onClose}
                            aria-label="Close filters"
                            className="flex h-7 w-7 cursor-pointer items-center justify-center rounded-md text-slate-400 hover:bg-slate-100 hover:text-slate-700 dark:hover:bg-slate-800 dark:hover:text-slate-200"
                        >
                            <X className="h-4 w-4" />
                        </button>
                    </div>
                </div>

                {/* Sections */}
                <div className="flex-1 divide-y divide-slate-100 overflow-y-auto px-4 dark:divide-slate-800">
                    <FilterSection title="Transaction Type" count={typeFilter.length} defaultOpen>
                        <CheckboxList
                            options={TRANSACTION_TYPES}
                            selected={typeFilter}
                            onToggle={(id) => onTypeFilterChange(toggleValue(typeFilter, id))}
                        />
                    </FilterSection>

                    <FilterSection title="Status" count={statusFilter.length} defaultOpen>
                        <CheckboxList
                            options={STATUS_OPTIONS}
                            selected={statusFilter}
                            onToggle={(id) => onStatusFilterChange(toggleValue(statusFilter, id))}
                        />
                    </FilterSection>

                    <FilterSection title="Source" count={sourceFilter.length}>
                        <CheckboxList
                            options={SOURCE_OPTIONS}
                            selected={sourceFilter}
                            onToggle={(id) => onSourceFilterChange(toggleValue(sourceFilter, id as LedgerSourceType))}
                        />
                    </FilterSection>

                    <FilterSection title="Reconciliation Match" count={matchedFilter.length}>
                        <CheckboxList
                            options={MATCHED_OPTIONS}
                            selected={matchedFilter}
                            onToggle={(id) =>
                                onMatchedFilterChange(toggleValue(matchedFilter, id as LedgerMatchedStatus))
                            }
                        />
                    </FilterSection>

                    <FilterSection
                        title="Amount Range"
                        count={activeAmounts}
                        defaultOpen={Boolean(amountMin || amountMax)}
                    >
                        <div className="grid grid-cols-2 gap-2">
                            <AmountFilter
                                label="Min"
                                value={amountMin}
                                onChange={onAmountMinChange}
                                placeholder="0.00"
                                testId="filter-amount-min"
                            />
                            <AmountFilter
                                label="Max"
                                value={amountMax}
                                onChange={onAmountMaxChange}
                                placeholder="Any"
                                testId="filter-amount-max"
                            />
                        </div>
                    </FilterSection>

                    <FilterSection title="Party" count={partyFilter.length}>
                        <SearchableCheckboxList
                            options={partyOptions}
                            selected={partyFilter}
                            placeholder="Search parties…"
                            onToggle={(id) => onPartyFilterChange(toggleValue(partyFilter, id))}
                        />
                    </FilterSection>

                    <FilterSection title="Department" count={departmentFilter.length}>
                        <SearchableCheckboxList
                            options={departmentOptions}
                            selected={departmentFilter}
                            placeholder="Search departments…"
                            onToggle={(id) => onDepartmentFilterChange(toggleValue(departmentFilter, id))}
                        />
                    </FilterSection>

                    <FilterSection title="Location" count={locationFilter.length}>
                        <SearchableCheckboxList
                            options={locationOptions}
                            selected={locationFilter}
                            placeholder="Search locations…"
                            onToggle={(id) => onLocationFilterChange(toggleValue(locationFilter, id))}
                        />
                    </FilterSection>
                </div>
            </div>
        </>
    );
}

function AmountFilter({
    label,
    value,
    onChange,
    placeholder,
    testId,
}: {
    label: string;
    value: string;
    onChange: (value: string) => void;
    placeholder: string;
    testId: string;
}) {
    const hintId = useId();
    const isInvalid = filterAmount(value) === null;
    return (
        <div>
            <label className="mb-1 block text-[11px] text-slate-500 dark:text-slate-400">{label}</label>
            <input
                type="text"
                inputMode="decimal"
                value={value}
                onChange={(e) => onChange(e.target.value)}
                placeholder={placeholder}
                data-testid={testId}
                aria-invalid={isInvalid}
                aria-describedby={isInvalid ? hintId : undefined}
                className="tabular-figures w-full rounded-md border border-slate-200 bg-slate-50 px-2.5 py-1.5 font-mono text-xs text-slate-800 focus:border-[var(--color-app-header-teal)] focus:outline-none dark:border-slate-700 dark:bg-slate-800 dark:text-slate-100"
            />
            {isInvalid && (
                <p id={hintId} className="mt-1 text-[11px] text-red-600 dark:text-red-400">
                    Enter a number, such as 1,000.50.
                </p>
            )}
        </div>
    );
}

function FilterSection({
    title,
    count,
    defaultOpen = false,
    children,
}: {
    title: string;
    count: number;
    defaultOpen?: boolean;
    children: ReactNode;
}) {
    const [open, setOpen] = useState(defaultOpen || count > 0);
    return (
        <div className="py-3">
            <button
                type="button"
                onClick={() => setOpen((v) => !v)}
                className="flex w-full cursor-pointer items-center justify-between text-left text-xs font-semibold text-slate-800 dark:text-slate-200"
            >
                <span className="flex items-center gap-1.5">
                    {title}
                    {count > 0 && (
                        <span className="rounded-full bg-teal-100 px-1.5 py-0.5 text-[10px] font-semibold text-teal-700 dark:bg-teal-900/60 dark:text-teal-300">
                            {count}
                        </span>
                    )}
                </span>
                <ChevronDown
                    className={`h-3.5 w-3.5 text-slate-400 transition-transform ${open ? 'rotate-180' : ''}`}
                />
            </button>
            {open && <div className="mt-2.5">{children}</div>}
        </div>
    );
}

function CheckboxList({
    options,
    selected,
    onToggle,
}: {
    options: FilterOption[];
    selected: string[];
    onToggle: (id: string) => void;
}) {
    if (options.length === 0) {
        return <p className="text-xs text-slate-400">None available</p>;
    }
    return (
        <div className="space-y-1.5">
            {options.map((opt) => (
                <label
                    key={opt.id}
                    className="flex cursor-pointer items-center gap-2 text-xs text-slate-700 dark:text-slate-300"
                >
                    <input
                        type="checkbox"
                        checked={selected.includes(opt.id)}
                        onChange={() => onToggle(opt.id)}
                        className="h-3.5 w-3.5 rounded border-slate-300 text-[var(--color-app-header-teal)] focus:ring-[var(--color-app-header-teal)]"
                    />
                    <span className="truncate">{opt.label}</span>
                </label>
            ))}
        </div>
    );
}

function SearchableCheckboxList({
    options,
    selected,
    placeholder,
    onToggle,
}: {
    options: FilterOption[];
    selected: string[];
    placeholder: string;
    onToggle: (id: string) => void;
}) {
    const [q, setQ] = useState('');
    const filtered = useMemo(() => {
        const needle = q.trim().toLowerCase();
        if (!needle) return options;
        return options.filter((o) => o.label.toLowerCase().includes(needle));
    }, [options, q]);

    return (
        <div className="space-y-2">
            {options.length > 5 && (
                <div className="relative">
                    <Search className="pointer-events-none absolute top-1/2 left-2 h-3 w-3 -translate-y-1/2 text-slate-400" />
                    <input
                        type="text"
                        value={q}
                        onChange={(e) => setQ(e.target.value)}
                        placeholder={placeholder}
                        className="w-full rounded-md border border-slate-200 bg-slate-50 py-1 pr-2 pl-7 text-xs text-slate-700 placeholder-slate-400 focus:border-[var(--color-app-header-teal)] focus:outline-none dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200"
                    />
                </div>
            )}
            <div className="max-h-40 space-y-1.5 overflow-y-auto pr-1">
                <CheckboxList options={filtered} selected={selected} onToggle={onToggle} />
            </div>
        </div>
    );
}
