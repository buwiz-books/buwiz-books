import { expect, it } from 'vitest';
import type { ReconciliationSummary } from '@/types/books';
import { countFinalizedInYear, findReconciliationForPeriod } from './helpers';

function reconciliation(id: string, start: string, end: string): ReconciliationSummary {
    return {
        id,
        financial_account_id: 'fa-1',
        financial_account_name: 'Operating account',
        account_kind: 'bank',
        currency_code: 'PHP',
        statement_start_date: start,
        statement_end_date: end,
        statement_ending_balance: '1500.00',
        status: 'completed',
    };
}

it('counts the finalized statements of one year', () => {
    const finalized = reconciliation('december', '2026-12-01', '2026-12-31');
    const open: ReconciliationSummary = {
        ...reconciliation('january', '2027-01-01', '2027-01-31'),
        status: 'in_progress',
    };
    expect(countFinalizedInYear([finalized, open], { from: '2026-01-01', to: '2026-12-31' })).toBe(1);
    expect(countFinalizedInYear([finalized, open], { from: '2026-07-01', to: '2027-06-30' })).toBe(1);
    expect(countFinalizedInYear([finalized, open], { from: '2027-01-01', to: '2027-12-31' })).toBe(0);
});

const find = (all: ReconciliationSummary[], start: string, end: string) =>
    findReconciliationForPeriod(all, 'fa-1', start, end)?.id ?? null;

it('finds the reconciliation that an upload belongs to by its period', () => {
    const january = reconciliation('january', '2026-01-01', '2026-01-31');
    expect(find([january], '2026-01-31', '2026-02-28')).toBeNull();
    expect(find([january], '2026-01-15', '2026-02-15')).toBe('january');

    const march = reconciliation('march', '2026-03-01', '2026-03-31');
    const midMarch = reconciliation('mid-march', '2026-03-15', '2026-04-15');
    expect(find([midMarch, march], '2026-03-01', '2026-03-31')).toBe('march');
    expect(find([march, midMarch], '2026-03-10', '2026-03-31')).toBe('mid-march');
    expect(findReconciliationForPeriod([january], 'fa-2', '2026-01-01', '2026-01-31')).toBeNull();
});
