import { expect, it } from 'vitest';
import { changedStatementDetails } from './helpers';

const saved = {
    statement_start_date: '2026-11-01',
    statement_end_date: '2026-11-30',
    opening_balance: '1000.00000000',
    statement_ending_balance: '1500.00000000',
};
const shown = { startDate: '2026-11-01', endDate: '2026-11-30', openingBalance: '1000.00', endingBalance: '1500.00' };

it('sends only the statement details that were edited', () => {
    expect(changedStatementDetails(saved, shown)).toEqual({});
    expect(changedStatementDetails(saved, { ...shown, startDate: '2026-11-02' })).toEqual({
        statement_start_date: '2026-11-02',
    });
    expect(changedStatementDetails(saved, { ...shown, endingBalance: ' 1600 ' })).toEqual({
        statement_ending_balance: '1600',
    });
    expect(changedStatementDetails(saved, { ...shown, openingBalance: '' })).toEqual({ beginning_balance: null });
});
