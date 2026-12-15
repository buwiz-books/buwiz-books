import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import type { LedgerRowData } from '@/types/books';
import LedgerRow from './LedgerRow';

function row(overrides: Partial<LedgerRowData> = {}): LedgerRowData {
    return {
        id: 'row-1',
        entry_number: 'JE-1',
        reference: null,
        entry_date: '2026-12-05',
        transaction_type: 'journal',
        description: 'December office utilities',
        status: 'posted',
        source: 'manual',
        is_matched: false,
        party_id: 'party-1',
        party_name: 'Meralco & PLDT Enterprise',
        category_account_id: 'account-1',
        category_name: 'Utilities',
        department_id: null,
        department_name: null,
        location_id: null,
        location_name: null,
        created_by_name: null,
        line_count: 2,
        debit: '16800.00',
        credit: '0.00',
        running_balance: null,
        currency_code: 'PHP',
        functional_total_debit: null,
        ...overrides,
    };
}

describe('LedgerRow assistant attachment slot', () => {
    it('keeps desktop initials outside the empty portal leaf', () => {
        const html = renderToStaticMarkup(
            <LedgerRow accountId="account-1" row={row()} currency="PHP" onClick={vi.fn()} />,
        );

        expect(html).toContain('ME');
        expect(html.match(/data-assistant-slot/g)).toHaveLength(1);
        expect(html).toMatch(/<span data-assistant-slot(?:="")?[^>]*><\/span>/);
    });

    it('keeps the mobile portal leaf empty', () => {
        const html = renderToStaticMarkup(
            <LedgerRow accountId="account-1" row={row()} currency="PHP" mobile onClick={vi.fn()} />,
        );

        expect(html.match(/data-assistant-slot/g)).toHaveLength(1);
        expect(html).toMatch(/<span data-assistant-slot(?:="")?[^>]*><\/span>/);
    });
});
