export type LedgerToggleableColumn = 'source' | 'category' | 'department' | 'location' | 'balance';

export interface LedgerColumnVisibility {
    source: boolean;
    category: boolean;
    department: boolean;
    location: boolean;
    balance: boolean;
}

export const LEDGER_COLUMN_STORAGE_KEY = 'books.ledger.columnVisibility';

export const LOCKED_LEDGER_COLUMNS = [
    { key: 'date', label: 'Date' },
    { key: 'party', label: 'Party' },
    { key: 'debit', label: 'Debit' },
    { key: 'credit', label: 'Credit' },
] as const;

export const TOGGLEABLE_LEDGER_COLUMNS: Array<{ key: LedgerToggleableColumn; label: string }> = [
    { key: 'source', label: 'Source' },
    { key: 'category', label: 'Category' },
    { key: 'department', label: 'Department' },
    { key: 'location', label: 'Location' },
    { key: 'balance', label: 'Balance' },
];

export const DEFAULT_LEDGER_COLUMN_VISIBILITY: LedgerColumnVisibility = {
    source: true,
    category: true,
    department: true,
    location: true,
    balance: true,
};

export function normalizeLedgerColumnVisibility(value: unknown): LedgerColumnVisibility {
    const source = typeof value === 'object' && value !== null ? (value as Record<string, unknown>) : {};
    return {
        source: typeof source.source === 'boolean' ? source.source : true,
        category: typeof source.category === 'boolean' ? source.category : true,
        department: typeof source.department === 'boolean' ? source.department : true,
        location: typeof source.location === 'boolean' ? source.location : true,
        balance: typeof source.balance === 'boolean' ? source.balance : true,
    };
}

export function parseLedgerColumnVisibility(serialized: string | null): LedgerColumnVisibility {
    if (!serialized) return { ...DEFAULT_LEDGER_COLUMN_VISIBILITY };
    try {
        return normalizeLedgerColumnVisibility(JSON.parse(serialized));
    } catch {
        return { ...DEFAULT_LEDGER_COLUMN_VISIBILITY };
    }
}

export function loadLedgerColumnVisibility(storage?: Pick<Storage, 'getItem'>): LedgerColumnVisibility {
    try {
        const target = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
        if (!target) return { ...DEFAULT_LEDGER_COLUMN_VISIBILITY };
        return parseLedgerColumnVisibility(target.getItem(LEDGER_COLUMN_STORAGE_KEY));
    } catch {
        return { ...DEFAULT_LEDGER_COLUMN_VISIBILITY };
    }
}

export function saveLedgerColumnVisibility(
    visibility: LedgerColumnVisibility,
    storage?: Pick<Storage, 'setItem'>,
): void {
    try {
        const target = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
        target?.setItem(LEDGER_COLUMN_STORAGE_KEY, JSON.stringify(normalizeLedgerColumnVisibility(visibility)));
    } catch {
        // Column visibility is a preference; unavailable storage must not block the Ledger.
    }
}

interface GridSpec {
    status: string;
    date: string;
    party: string;
    source: string;
    category: string;
    department: string;
    location: string;
    debit: string;
    credit: string;
    balance: string;
    chevron: string;
    baseMinWidth: number;
}

function gridSpec(showBalance: boolean, editMode: boolean): GridSpec {
    if (editMode) {
        return showBalance
            ? {
                  status: '32px',
                  date: '54px',
                  party: 'minmax(188px, 1fr)',
                  source: '28px',
                  category: '160px',
                  department: '130px',
                  location: '130px',
                  debit: '92px',
                  credit: '92px',
                  balance: '100px',
                  chevron: '24px',
                  baseMinWidth: 1054,
              }
            : {
                  status: '32px',
                  date: '54px',
                  party: 'minmax(196px, 1fr)',
                  source: '28px',
                  category: '160px',
                  department: '130px',
                  location: '130px',
                  debit: '92px',
                  credit: '92px',
                  balance: '100px',
                  chevron: '24px',
                  baseMinWidth: 960,
              };
    }

    return showBalance
        ? {
              status: '4px',
              date: '52px',
              party: 'minmax(112px, 1fr)',
              source: '28px',
              category: '96px',
              department: '82px',
              location: '68px',
              debit: '88px',
              credit: '88px',
              balance: '96px',
              chevron: '20px',
              baseMinWidth: 734,
          }
        : {
              status: '4px',
              date: '54px',
              party: 'minmax(120px, 1fr)',
              source: '30px',
              category: '114px',
              department: '92px',
              location: '74px',
              debit: '90px',
              credit: '90px',
              balance: '96px',
              chevron: '22px',
              baseMinWidth: 690,
          };
}

function pixelValue(token: string): number {
    const match = token.match(/^(\d+)px$/);
    return match ? Number(match[1]) : 0;
}

export function computeLedgerGrid(options: {
    showBalance: boolean;
    editMode: boolean;
    visibility: LedgerColumnVisibility;
}): { gridTemplateColumns: string; minWidth: number } {
    const spec = gridSpec(options.showBalance, options.editMode);
    const visibility = normalizeLedgerColumnVisibility(options.visibility);
    const columns = [spec.status, spec.date, spec.party];
    let hiddenWidth = 0;

    const addToggleable = (key: LedgerToggleableColumn, width: string, available = true) => {
        if (!available) return;
        if (visibility[key]) {
            columns.push(width);
        } else {
            hiddenWidth += pixelValue(width);
        }
    };

    addToggleable('source', spec.source);
    addToggleable('category', spec.category);
    addToggleable('department', spec.department);
    addToggleable('location', spec.location);
    columns.push(spec.debit, spec.credit);
    addToggleable('balance', spec.balance, options.showBalance);
    columns.push(spec.chevron);

    return {
        gridTemplateColumns: columns.join(' '),
        minWidth: Math.max(420, spec.baseMinWidth - hiddenWidth),
    };
}

export function hasHiddenLedgerColumns(visibility: LedgerColumnVisibility): boolean {
    const normalized = normalizeLedgerColumnVisibility(visibility);
    return TOGGLEABLE_LEDGER_COLUMNS.some((column) => !normalized[column.key]);
}
