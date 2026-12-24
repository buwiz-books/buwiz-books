import { expect, it } from 'vitest';
import { buildStatementCsv, parseStatementCsv } from './helpers';

it('writes lines that an import left out so that they can be imported again', () => {
    const rows = [
        { transaction_date: '12/04/2026', description: 'Rent, "Unit 5"', reference: null, amount: '-68500.00' },
        { transaction_date: '2026-12-05', description: 'Two\nlines', reference: 'CHK-412', amount: '10' },
    ];
    expect(parseStatementCsv(buildStatementCsv(rows))).toEqual(rows);
});
