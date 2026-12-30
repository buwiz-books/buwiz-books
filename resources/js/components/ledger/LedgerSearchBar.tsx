import { Check, ChevronDown, Columns3, Filter, LayoutGrid, List, Lock, Search, X } from 'lucide-react';
import { type CSSProperties, type RefObject, useEffect, useLayoutEffect, useRef, useState } from 'react';
import {
    hasHiddenLedgerColumns,
    LOCKED_LEDGER_COLUMNS,
    TOGGLEABLE_LEDGER_COLUMNS,
    type LedgerColumnVisibility,
    type LedgerToggleableColumn,
} from '@/components/ledger/ledgerColumns';
import { useEscapeKeyWithRestore } from '@/hooks/useOverlayBehavior';

export interface FilterChip {
    id: string;
    label: string;
    group?: string;
}

interface LedgerSearchBarProps {
    transactionCount: number;
    searchQuery: string;
    onSearchChange: (query: string) => void;
    searchInputRef?: RefObject<HTMLInputElement | null>;
    allCollapsed: boolean;
    onToggleCollapse: () => void;
    showCollapseToggle?: boolean;
    onToggleFilters: () => void;
    hasActiveFilters: boolean;
    filterChips?: FilterChip[];
    onRemoveChip?: (chipId: string) => void;
    onClearAll?: () => void;
    columnVisibility: LedgerColumnVisibility;
    onToggleColumn: (column: LedgerToggleableColumn) => void;
    onResetColumns: () => void;
    showBalance: boolean;
}

const MAX_VISIBLE_LINES = 4;
const LINE_HEIGHT = 32;

export default function LedgerSearchBar({
    transactionCount,
    searchQuery,
    onSearchChange,
    searchInputRef,
    allCollapsed,
    onToggleCollapse,
    showCollapseToggle = true,
    onToggleFilters,
    hasActiveFilters,
    filterChips = [],
    onRemoveChip,
    onClearAll,
    columnVisibility,
    onToggleColumn,
    onResetColumns,
    showBalance,
}: LedgerSearchBarProps) {
    const [expanded, setExpanded] = useState(false);
    const chipsRef = useRef<HTMLDivElement>(null);
    const [isOverflowing, setIsOverflowing] = useState(false);

    const hasChips = filterChips.length > 0;

    useEffect(() => {
        if (!chipsRef.current) return;
        setIsOverflowing(chipsRef.current.scrollHeight > LINE_HEIGHT + 4);
    }, [filterChips]);

    const chipsMaxHeight = expanded ? MAX_VISIBLE_LINES * LINE_HEIGHT : LINE_HEIGHT;

    if (!hasChips) {
        return (
            <div className="flex items-center gap-2 border-b border-slate-200 px-4 py-2 sm:px-5 dark:border-slate-700">
                <div className="relative flex-1">
                    <Search className="pointer-events-none absolute top-1/2 left-3 h-3.5 w-3.5 -translate-y-1/2 text-slate-400 dark:text-slate-500" />
                    <input
                        ref={searchInputRef}
                        type="text"
                        value={searchQuery}
                        onChange={(e) => onSearchChange(e.target.value)}
                        data-testid="search-input"
                        placeholder={`Filter ${transactionCount} transaction${transactionCount !== 1 ? 's' : ''}… (press /)`}
                        className="w-full rounded-lg border border-slate-200 bg-slate-50 py-1.5 pr-3 pl-9 text-sm text-slate-800 placeholder-slate-400 transition-colors focus:border-[var(--color-app-header-teal)] focus:ring-1 focus:ring-[var(--color-app-header-teal)] focus:outline-none sm:text-[13px] dark:border-slate-700 dark:bg-slate-800 dark:text-slate-100 dark:placeholder-slate-500"
                    />
                </div>

                {showCollapseToggle && <ViewToggle allCollapsed={allCollapsed} onToggleCollapse={onToggleCollapse} />}
                <ColumnsButton
                    visibility={columnVisibility}
                    onToggleColumn={onToggleColumn}
                    onReset={onResetColumns}
                    showBalance={showBalance}
                />
                <FilterButton onToggle={onToggleFilters} active={hasActiveFilters} />
            </div>
        );
    }

    return (
        <div className="border-b border-slate-200 dark:border-slate-700">
            <div className="flex items-start gap-2 px-4 py-2 sm:px-5">
                <div className="flex h-8 shrink-0 items-center">
                    <Search className="h-3.5 w-3.5 text-slate-400 dark:text-slate-500" />
                </div>

                <div className="min-w-0 flex-1">
                    <div
                        ref={chipsRef}
                        className="flex flex-wrap items-center gap-1.5 overflow-hidden transition-all duration-200"
                        style={{ maxHeight: chipsMaxHeight, overflowY: expanded ? 'auto' : 'hidden' }}
                    >
                        {filterChips.map((chip) => (
                            <span
                                key={chip.id}
                                data-testid={`filter-chip-${chip.id}`}
                                className="inline-flex items-center gap-1 rounded-full border border-teal-200 bg-teal-50 px-2 py-0.5 text-[11px] font-medium whitespace-nowrap text-[var(--color-app-header-teal)] dark:border-teal-800 dark:bg-teal-950/60 dark:text-teal-300"
                            >
                                {chip.label}
                                {onRemoveChip && (
                                    <button
                                        type="button"
                                        onClick={() => onRemoveChip(chip.id)}
                                        aria-label={`Remove ${chip.label}`}
                                        className="flex h-3.5 w-3.5 cursor-pointer items-center justify-center rounded-full text-teal-600/70 transition-colors hover:bg-teal-200/70 hover:text-teal-900 dark:hover:text-teal-200 dark:text-teal-400 dark:hover:bg-teal-900/60"
                                    >
                                        <X className="h-2.5 w-2.5" />
                                    </button>
                                )}
                            </span>
                        ))}

                        <input
                            ref={searchInputRef}
                            type="text"
                            value={searchQuery}
                            onChange={(e) => onSearchChange(e.target.value)}
                            data-testid="search-input"
                            placeholder={`Filter ${transactionCount} transaction${transactionCount !== 1 ? 's' : ''}…`}
                            className="min-w-[120px] flex-1 bg-transparent py-0.5 text-sm text-slate-800 placeholder-slate-400 focus:outline-none sm:text-[13px] dark:text-slate-100 dark:placeholder-slate-500"
                        />
                    </div>
                </div>

                {isOverflowing && (
                    <button
                        type="button"
                        onClick={() => setExpanded((prev) => !prev)}
                        className="flex h-8 w-6 cursor-pointer items-center justify-center text-slate-400 hover:text-slate-600 dark:text-slate-500 dark:hover:text-slate-300"
                        title={expanded ? 'Collapse filters' : 'Expand filters'}
                    >
                        <ChevronDown className={`h-3.5 w-3.5 transition-transform ${expanded ? 'rotate-180' : ''}`} />
                    </button>
                )}

                {onClearAll && (
                    <div className="flex h-8 shrink-0 items-center">
                        <button
                            type="button"
                            onClick={onClearAll}
                            data-testid="ledger-clear-all"
                            className="cursor-pointer px-2 text-[11px] font-semibold whitespace-nowrap text-[var(--color-app-header-teal)] transition-colors hover:text-teal-700 dark:hover:text-teal-300 dark:text-teal-400"
                        >
                            Clear all
                        </button>
                    </div>
                )}

                <div className="flex h-8 shrink-0 items-center gap-1.5">
                    {showCollapseToggle && (
                        <ViewToggle allCollapsed={allCollapsed} onToggleCollapse={onToggleCollapse} />
                    )}
                    <ColumnsButton
                        visibility={columnVisibility}
                        onToggleColumn={onToggleColumn}
                        onReset={onResetColumns}
                        showBalance={showBalance}
                    />
                    <FilterButton onToggle={onToggleFilters} active={hasActiveFilters} />
                </div>
            </div>
        </div>
    );
}

function ColumnsButton({
    visibility,
    onToggleColumn,
    onReset,
    showBalance,
}: {
    visibility: LedgerColumnVisibility;
    onToggleColumn: (column: LedgerToggleableColumn) => void;
    onReset: () => void;
    showBalance: boolean;
}) {
    const [open, setOpen] = useState(false);
    const rootRef = useRef<HTMLDivElement>(null);
    const triggerRef = useRef<HTMLButtonElement>(null);
    const [menuStyle, setMenuStyle] = useState<CSSProperties>({});
    const menuId = 'ledger-columns-menu';
    const hidden = hasHiddenLedgerColumns(visibility);

    useEscapeKeyWithRestore(open, () => setOpen(false));

    useLayoutEffect(() => {
        if (!open) return;

        const updatePosition = () => {
            const rect = triggerRef.current?.getBoundingClientRect();
            if (!rect) return;
            const margin = 8;
            const width = Math.min(256, window.innerWidth - margin * 2);
            const left = Math.max(margin, Math.min(rect.right - width, window.innerWidth - width - margin));
            const top = rect.bottom + 4;
            const availableHeight = Math.max(120, window.innerHeight - top - margin);
            setMenuStyle({ left, top, width, maxHeight: availableHeight });
        };

        updatePosition();
        window.addEventListener('resize', updatePosition);
        return () => window.removeEventListener('resize', updatePosition);
    }, [open]);

    useEffect(() => {
        if (!open) return;
        const onPointerDown = (event: MouseEvent) => {
            if (rootRef.current && !rootRef.current.contains(event.target as Node)) setOpen(false);
        };
        document.addEventListener('mousedown', onPointerDown);
        return () => document.removeEventListener('mousedown', onPointerDown);
    }, [open]);

    return (
        <div ref={rootRef} className="relative shrink-0">
            <button
                ref={triggerRef}
                type="button"
                onClick={() => setOpen((value) => !value)}
                data-testid="ledger-columns-btn"
                title="Columns"
                aria-label="Columns"
                aria-expanded={open}
                aria-controls={open ? menuId : undefined}
                className={`relative flex h-8 w-8 shrink-0 cursor-pointer items-center justify-center rounded-lg border transition-colors ${
                    hidden
                        ? 'border-teal-300 bg-teal-50 text-[var(--color-app-header-teal)] dark:border-teal-700 dark:bg-teal-950/50 dark:text-teal-300'
                        : 'border-slate-200 bg-white text-slate-500 hover:bg-slate-50 hover:text-slate-700 dark:hover:text-slate-200 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-400 dark:hover:bg-slate-700'
                }`}
            >
                <Columns3 className="h-3.5 w-3.5" />
                {hidden && (
                    <span className="absolute -top-0.5 -right-0.5 h-2 w-2 rounded-full bg-[var(--color-app-header-teal)]" />
                )}
            </button>

            {open && (
                <div
                    id={menuId}
                    role="menu"
                    aria-label="Ledger columns"
                    data-testid="ledger-columns-menu"
                    style={menuStyle}
                    className="fixed z-50 overflow-y-auto rounded-lg border border-slate-200 bg-white py-1 shadow-lg dark:border-slate-700 dark:bg-slate-900"
                >
                    <div className="px-3 pt-2 pb-1 text-[10px] font-semibold tracking-wider text-slate-400 uppercase dark:text-slate-500">
                        Required columns
                    </div>
                    {LOCKED_LEDGER_COLUMNS.map((column) => (
                        <div
                            key={column.key}
                            className="flex items-center gap-2 px-3 py-1.5 text-xs text-slate-500 dark:text-slate-400"
                            aria-disabled="true"
                        >
                            <span className="flex h-4 w-4 items-center justify-center rounded border border-teal-600 bg-[var(--color-app-header-teal)] text-white">
                                <Check className="h-3 w-3 stroke-[3]" />
                            </span>
                            <span className="min-w-0 flex-1">{column.label}</span>
                            <span className="flex items-center gap-1 text-[10px] text-slate-400 dark:text-slate-500">
                                <Lock className="h-3 w-3" />
                                Required
                            </span>
                        </div>
                    ))}

                    <div className="mt-1 border-t border-slate-100 px-3 pt-2 pb-1 text-[10px] font-semibold tracking-wider text-slate-400 uppercase dark:border-slate-800 dark:text-slate-500">
                        Optional columns
                    </div>
                    {TOGGLEABLE_LEDGER_COLUMNS.map((column) => {
                        const available = column.key !== 'balance' || showBalance;
                        const checked = available && visibility[column.key];
                        return (
                            <button
                                key={column.key}
                                type="button"
                                role="menuitemcheckbox"
                                aria-checked={checked}
                                disabled={!available}
                                onClick={() => onToggleColumn(column.key)}
                                data-testid={`ledger-column-toggle-${column.key}`}
                                className="flex w-full cursor-pointer items-center gap-2 px-3 py-1.5 text-left text-xs text-slate-700 transition-colors hover:bg-slate-50 disabled:cursor-not-allowed disabled:opacity-55 dark:text-slate-200 dark:hover:bg-slate-800"
                            >
                                <span
                                    className={`flex h-4 w-4 items-center justify-center rounded border ${
                                        checked
                                            ? 'border-teal-600 bg-[var(--color-app-header-teal)] text-white'
                                            : 'border-slate-300 bg-white dark:border-slate-600 dark:bg-slate-800'
                                    }`}
                                >
                                    {checked && <Check className="h-3 w-3 stroke-[3]" />}
                                </span>
                                <span className="min-w-0 flex-1">{column.label}</span>
                                {!available && <span className="text-[10px] text-slate-400">Single account</span>}
                            </button>
                        );
                    })}

                    <div className="mt-1 border-t border-slate-100 p-1 dark:border-slate-800">
                        <button
                            type="button"
                            onClick={onReset}
                            data-testid="ledger-columns-reset"
                            className="w-full cursor-pointer rounded-md px-2 py-1.5 text-left text-xs font-medium text-[var(--color-app-header-teal)] transition-colors hover:bg-teal-50 dark:text-teal-300 dark:hover:bg-teal-950/40"
                        >
                            Reset defaults
                        </button>
                    </div>
                </div>
            )}
        </div>
    );
}

function ViewToggle({ allCollapsed, onToggleCollapse }: { allCollapsed: boolean; onToggleCollapse: () => void }) {
    return (
        <div className="inline-flex items-center rounded-lg border border-slate-200 bg-slate-50 p-0.5 dark:border-slate-700 dark:bg-slate-800">
            <button
                type="button"
                onClick={() => {
                    if (allCollapsed) onToggleCollapse();
                }}
                title="Expand all account groups"
                aria-label="Expand all account groups"
                className={`flex h-7 w-7 cursor-pointer items-center justify-center rounded-md transition-colors ${
                    !allCollapsed
                        ? 'bg-white text-slate-800 shadow-2xs dark:bg-slate-700 dark:text-slate-100'
                        : 'text-slate-400 hover:text-slate-600 dark:text-slate-500 dark:hover:text-slate-300'
                }`}
            >
                <List className="h-3.5 w-3.5" />
            </button>
            <button
                type="button"
                onClick={() => {
                    if (!allCollapsed) onToggleCollapse();
                }}
                title="Collapse all (balances overview)"
                aria-label="Collapse all (balances overview)"
                className={`flex h-7 w-7 cursor-pointer items-center justify-center rounded-md transition-colors ${
                    allCollapsed
                        ? 'bg-white text-slate-800 shadow-2xs dark:bg-slate-700 dark:text-slate-100'
                        : 'text-slate-400 hover:text-slate-600 dark:text-slate-500 dark:hover:text-slate-300'
                }`}
            >
                <LayoutGrid className="h-3.5 w-3.5" />
            </button>
        </div>
    );
}

function FilterButton({ onToggle, active }: { onToggle: () => void; active: boolean }) {
    return (
        <button
            type="button"
            onClick={onToggle}
            data-testid="toggle-filters-btn"
            title="Filter transactions"
            aria-label="Filter transactions"
            className={`relative flex h-8 w-8 shrink-0 cursor-pointer items-center justify-center rounded-lg border transition-colors ${
                active
                    ? 'border-teal-300 bg-teal-50 text-[var(--color-app-header-teal)] dark:border-teal-700 dark:bg-teal-950/50 dark:text-teal-300'
                    : 'border-slate-200 bg-white text-slate-500 hover:bg-slate-50 hover:text-slate-700 dark:hover:text-slate-200 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-400 dark:hover:bg-slate-700'
            }`}
        >
            <Filter className="h-3.5 w-3.5" />
            {active && (
                <span className="absolute -top-0.5 -right-0.5 h-2 w-2 rounded-full bg-[var(--color-app-header-teal)]" />
            )}
        </button>
    );
}
