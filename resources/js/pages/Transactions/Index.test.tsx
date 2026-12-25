import type { ComponentProps, ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, expect, it, vi } from 'vitest';
import type LedgerRow from '@/components/ledger/LedgerRow';
import type { LedgerRowData } from '@/types/books';
import TransactionsIndex from './Index';

const ledger = vi.hoisted(() => ({
    rows: [] as Array<ComponentProps<typeof LedgerRow>>,
    changes: [] as unknown[],
    visit: vi.fn<(url: string) => void>(),
    downloadCsv: () => {},
}));

vi.mock('react', async (load) => {
    const react = await load<typeof import('react')>();
    return {
        ...react,
        useState: (initial: unknown) => [react.useState(initial)[0], (next: unknown) => ledger.changes.push(next)],
    };
});
vi.mock('@inertiajs/react', () => ({
    Head: () => null,
    Link: () => null,
    router: { visit: ledger.visit },
    usePage: () => ({ props: { workspace: { slug: 'acme', functional_currency: 'PHP', role: 'owner' } } }),
}));
vi.mock('@/layouts/AppLayout', () => ({ AppLayout: ({ children }: { children: ReactNode }) => children }));
vi.mock('@/hooks/useWorkspaceRealtime', () => ({ useWorkspaceRealtime: () => ({ hasPendingUpdate: false }) }));
vi.mock('@/components/ledger/DateRangeNavigator', () => ({
    default: ({ onDownloadCSV }: { onDownloadCSV: () => void }) => {
        ledger.downloadCsv = onDownloadCSV;
        return null;
    },
}));
vi.mock('@/components/ledger/LedgerRow', () => ({
    default: (props: ComponentProps<typeof LedgerRow>) => {
        ledger.rows.push(props);
        return null;
    },
    LedgerColumnHeader: () => null,
}));

afterEach(() => {
    vi.unstubAllGlobals();
    ledger.rows = [];
    ledger.changes = [];
});

function row(id: string, overrides: Partial<LedgerRowData> = {}): LedgerRowData {
    return {
        id,
        entry_number: 'JE-1',
        reference: null,
        entry_date: '2026-06-30',
        transaction_type: 'journal',
        description: 'Supplies',
        status: 'posted',
        source: 'manual',
        is_matched: false,
        party_id: null,
        party_name: null,
        category_account_id: null,
        category_name: null,
        department_id: null,
        department_name: null,
        location_id: null,
        location_name: null,
        created_by_name: null,
        line_count: 2,
        debit: '100.00',
        credit: '0.00',
        running_balance: null,
        currency_code: 'PHP',
        functional_total_debit: null,
        ...overrides,
    };
}

function openAccount(rows: LedgerRowData[], filter = '') {
    vi.stubGlobal('window', { location: { search: `?account_id=supplies&mode=edit${filter}` } });
    return renderToStaticMarkup(<TransactionsIndex rows={rows} />);
}

it('locks a reversal and the entry that it reverses in the ledger of one account', () => {
    openAccount([row('payment'), row('original', { is_reversed: true }), row('reversal', { is_reversal: true })]);

    expect(ledger.rows.map(({ lockReason, onToggleCheck }) => [lockReason, Boolean(onToggleCheck)])).toEqual([
        [undefined, true],
        ['A reversed entry cannot be edited', false],
        ['A reversing entry cannot be edited', false],
    ]);
});

it('opens an entry without a change of the ledger, because its reload would cancel the visit', () => {
    openAccount([row('payment')]);
    ledger.rows[0].onClick();

    expect(ledger.visit).toHaveBeenCalledWith('/w/acme/transactions/payment');
    expect(ledger.changes).toEqual([]);
});

it('asks for an amount only when the filter holds a number', () => {
    const fetch = vi.fn<(url: string) => Promise<Response>>(async () => new Response(null, { status: 500 }));
    vi.stubGlobal('fetch', fetch);
    for (const [min, max, sent] of [
        ['1,000', '', { amount_min: '1000' }],
        ['', '₱1,000.50', { amount_max: '1000.50' }],
        ['-', 'abc', {}],
    ] as const) {
        const page = openAccount([], `&amount_min=${min}&amount_max=${max}`);
        ledger.downloadCsv();

        const query = new URL(fetch.mock.lastCall?.[0] ?? '', 'http://localhost').searchParams;
        expect(Object.fromEntries([...query].filter(([name]) => name.startsWith('amount')))).toEqual(sent);
        expect([page.includes(`Min: ${min}`), page.includes(`Max: ${max}`)]).toEqual([
            'amount_min' in sent,
            'amount_max' in sent,
        ]);
    }
});
