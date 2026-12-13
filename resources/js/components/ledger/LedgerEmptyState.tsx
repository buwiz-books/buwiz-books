interface LedgerEmptyStateProps {
    searchQuery: string;
    hasStructuredFilters: boolean;
    onClearSearch: () => void;
    onClearStructuredFilters: () => void;
    onChangePeriod: () => void;
    accountScoped?: boolean;
}

export default function LedgerEmptyState({
    searchQuery,
    hasStructuredFilters,
    onClearSearch,
    onClearStructuredFilters,
    onChangePeriod,
    accountScoped = false,
}: LedgerEmptyStateProps) {
    const hasSearch = searchQuery.trim().length > 0;
    const scope = accountScoped ? 'for this account ' : '';

    if (hasSearch) {
        return (
            <div className="flex flex-col items-center justify-center px-6 py-16 text-center">
                <p className="text-sm font-medium text-slate-600 dark:text-slate-300">
                    No transactions {scope}match “{searchQuery.trim()}”
                </p>
                <p className="mt-1 text-xs text-slate-400 dark:text-slate-500">
                    Clear only the text search to keep the remaining filters unchanged.
                </p>
                <button
                    type="button"
                    onClick={onClearSearch}
                    data-testid="empty-clear-search"
                    className="mt-3 cursor-pointer rounded-lg border border-teal-200 px-3 py-1.5 text-xs font-semibold text-[var(--color-app-header-teal)] hover:bg-teal-50 dark:border-teal-800 dark:hover:bg-teal-950/40"
                >
                    Clear search
                </button>
            </div>
        );
    }

    if (hasStructuredFilters) {
        return (
            <div className="flex flex-col items-center justify-center px-6 py-16 text-center">
                <p className="text-sm font-medium text-slate-600 dark:text-slate-300">
                    No transactions {scope}match the selected filters
                </p>
                <p className="mt-1 text-xs text-slate-400 dark:text-slate-500">
                    Structured filters are still active; the text search is already clear.
                </p>
                <button
                    type="button"
                    onClick={onClearStructuredFilters}
                    data-testid="empty-clear-filters"
                    className="mt-3 cursor-pointer rounded-lg border border-teal-200 px-3 py-1.5 text-xs font-semibold text-[var(--color-app-header-teal)] hover:bg-teal-50 dark:border-teal-800 dark:hover:bg-teal-950/40"
                >
                    Clear structured filters
                </button>
            </div>
        );
    }

    return (
        <div className="flex flex-col items-center justify-center px-6 py-16 text-center">
            <p className="text-sm font-medium text-slate-600 dark:text-slate-300">
                No transactions {scope}in this period
            </p>
            <p className="mt-1 text-xs text-slate-400 dark:text-slate-500">
                This period is empty; try a different date range or add a transaction.
            </p>
            <button
                type="button"
                onClick={onChangePeriod}
                data-testid="empty-change-period"
                className="mt-3 cursor-pointer rounded-lg border border-teal-200 px-3 py-1.5 text-xs font-semibold text-[var(--color-app-header-teal)] hover:bg-teal-50 dark:border-teal-800 dark:hover:bg-teal-950/40"
            >
                Change period
            </button>
        </div>
    );
}
