// @vitest-environment happy-dom
import { act, type ComponentProps, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type BatchActionBar from '@/components/ledger/BatchActionBar';
import type DateRangeNavigator from '@/components/ledger/DateRangeNavigator';
import type FinancialPackageModal from '@/components/ledger/FinancialPackageModal';
import type LedgerRow from '@/components/ledger/LedgerRow';
import type MatchConfirmModal from '@/components/ledger/MatchConfirmModal';
import type { ConfirmModal } from '@/components/shared/ConfirmModal';
import { NO_CONNECTION } from '@/lib/connection';
import type { LedgerRowData } from '@/types/books';
import TransactionsIndex from './Index';

const shown = vi.hoisted(() => ({ rows: {}, bar: {}, dates: {}, packages: {}, match: {}, remove: {} })) as {
    rows: Record<string, ComponentProps<typeof LedgerRow>>;
    bar: ComponentProps<typeof BatchActionBar>;
    dates: ComponentProps<typeof DateRangeNavigator>;
    packages: ComponentProps<typeof FinancialPackageModal>;
    match: ComponentProps<typeof MatchConfirmModal>;
    remove: ComponentProps<typeof ConfirmModal>;
};

vi.mock('@inertiajs/react', () => ({
    Head: () => null,
    Link: () => null,
    router: { visit: vi.fn(), reload: vi.fn() },
    usePage: () => ({ props: { workspace: { slug: 'acme', functional_currency: 'PHP', role: 'owner' } } }),
}));
vi.mock('@/layouts/AppLayout', () => ({ AppLayout: ({ children }: { children: ReactNode }) => children }));
vi.mock('@/hooks/useWorkspaceRealtime', () => ({ useWorkspaceRealtime: () => ({ hasPendingUpdate: false }) }));
vi.mock('@/components/ledger/LedgerRow', () => ({
    default: (props: ComponentProps<typeof LedgerRow>) => {
        shown.rows[props.row.id] = props;
        return null;
    },
    LedgerColumnHeader: () => null,
}));
vi.mock('@/components/ledger/BatchActionBar', () => ({
    default: (props: typeof shown.bar) => void (shown.bar = props),
}));
vi.mock('@/components/ledger/DateRangeNavigator', () => ({
    default: (props: typeof shown.dates) => void (shown.dates = props),
}));
vi.mock('@/components/ledger/FinancialPackageModal', () => ({
    default: (props: typeof shown.packages) => void (shown.packages = props),
}));
vi.mock('@/components/ledger/MatchConfirmModal', () => ({
    default: (props: typeof shown.match) => void (shown.match = props),
}));
vi.mock('@/components/shared/ConfirmModal', () => ({
    ConfirmModal: (props: typeof shown.remove) => void (shown.remove = props),
}));

let root: Root;
const fetch = vi.fn();
const rows = ['one', 'two'].map((id) => ({
    id,
    entry_number: id,
    entry_date: '2026-06-30',
    transaction_type: 'journal',
    status: 'draft',
    debit: '100.00',
    credit: '0.00',
})) as LedgerRowData[];

beforeEach(async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.stubGlobal('fetch', fetch.mockRejectedValue(new TypeError('Failed to fetch')));
    window.history.replaceState(null, '', '/?account_id=supplies&mode=edit');
    root = createRoot(document.body.appendChild(document.createElement('div')));
    await act(async () => root.render(<TransactionsIndex rows={rows} />));
    for (const { id } of rows) await act(async () => shown.rows[id].onToggleCheck?.());
    await act(async () => shown.bar.onMatch?.([rows[0], rows[1]]));
});
afterEach(async () => {
    await act(async () => root.unmount());
    document.body.innerHTML = '';
    vi.unstubAllGlobals();
    fetch.mockReset();
});

const banner = () => document.querySelector('[data-testid="ledger-action-banner"]')?.textContent;

it.each<[string, () => unknown]>([
    ['bulk change', () => shown.bar.onApply({ party_id: 'meralco' })],
    ['bulk delete', () => shown.remove.onConfirm()],
    ['duplicate match', () => shown.match.onConfirm('one', 'two', 'Same bill')],
    ['CSV export', () => shown.dates.onDownloadCSV?.()],
    ['financial package', () => shown.packages.onDownload({} as Parameters<typeof shown.packages.onDownload>[0])],
])('says that the server could not be reached for a %s', async (_action, run) => {
    await act(async () => void run());
    expect(fetch).toHaveBeenCalledOnce();
    expect(banner()).toBe(NO_CONNECTION);
});

it('says that the server could not be reached for the preview of a match', async () => {
    let preview: Promise<unknown> = Promise.resolve();
    await act(async () => {
        preview = shown.match.onPreview('one', 'two');
        await preview.catch(() => {});
    });
    await expect(preview).rejects.toThrow(NO_CONNECTION);
});

it('says so when the connection is lost in the middle of a CSV export', async () => {
    const body = new ReadableStream({ start: (stream) => stream.error(new TypeError('network error')) });
    fetch.mockResolvedValue(new Response(body));
    await act(async () => shown.dates.onDownloadCSV?.());
    expect(banner()).toBe(NO_CONNECTION);
});
