import type { ComponentProps } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
import type { LedgerRowData } from '@/types/books';
import AccountGroupedList from './AccountGroupedList';
import type LedgerRow from './LedgerRow';
import { DEFAULT_LEDGER_COLUMN_VISIBILITY } from './ledgerColumns';

const list = vi.hoisted(() => ({
    rows: [] as Array<Pick<ComponentProps<typeof LedgerRow>, 'row' | 'lockReason' | 'onToggleCheck'>>,
    toggleAll: undefined as (() => void) | undefined,
}));

vi.mock('./LedgerRow', () => ({
    default: (props: ComponentProps<typeof LedgerRow>) => {
        list.rows.push(props);
        return null;
    },
    LedgerColumnHeader: ({ onToggleAll }: { onToggleAll?: () => void }) => {
        list.toggleAll = onToggleAll;
        return null;
    },
}));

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

it('leaves a reversal and the entry that it reverses out of a selection', () => {
    const check = vi.fn<(ids: string[]) => void>();
    renderToStaticMarkup(
        <AccountGroupedList
            groups={[
                {
                    account_id: 'supplies',
                    account_number: '60100',
                    account_name: 'Supplies',
                    account_type: 'expense',
                    parent_path: [],
                    balance: '100.00',
                    transaction_count: 3,
                    transactions: [
                        row('payment'),
                        row('original', { is_reversed: true }),
                        row('reversal', { is_reversal: true }),
                    ],
                    has_more: false,
                },
            ]}
            currency="PHP"
            allCollapsed={false}
            selectedRowId={null}
            onSelectRow={vi.fn()}
            editMode
            onToggleCheckRow={vi.fn()}
            onToggleCheckMany={check}
            columnVisibility={DEFAULT_LEDGER_COLUMN_VISIBILITY}
            searchQuery=""
            hasStructuredFilters={false}
            onClearSearch={vi.fn()}
            onClearStructuredFilters={vi.fn()}
            onChangePeriod={vi.fn()}
        />,
    );
    list.toggleAll?.();

    expect(check).toHaveBeenCalledWith(['payment']);
    expect(list.rows.map(({ lockReason, onToggleCheck }) => [lockReason, Boolean(onToggleCheck)])).toEqual([
        [undefined, true],
        ['A reversed entry cannot be edited', false],
        ['A reversing entry cannot be edited', false],
    ]);
});
