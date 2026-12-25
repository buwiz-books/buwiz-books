import { expect, it } from 'vitest';
import { buildStatementCsv, parseStatementCsv } from './helpers';

it('writes lines that an import left out so that they can be imported again', () => {
    const rows = [
        { transaction_date: '12/04/2026', description: 'Rent, "Unit 5"', reference: null, amount: '-68500.00' },
        { transaction_date: '2026-12-05', description: 'Two\nlines', reference: 'CHK-412', amount: '10' },
    ];
    expect(parseStatementCsv(buildStatementCsv(rows))).toEqual({ rows, unreadable: [] });
});

it('keeps a row with a missing field, so that the import can name it', () => {
    const csv = 'date,description,reference,amount\n2026-12-04,,CHK-1,-15\n,,CHK-2,\n2026-12-05,Fee,,-10';
    expect(parseStatementCsv(csv).rows).toEqual([
        { transaction_date: '2026-12-04', description: '', reference: 'CHK-1', amount: '-15' },
        { transaction_date: '2026-12-05', description: 'Fee', reference: null, amount: '-10' },
    ]);
});

it('reads an amount as a person writes it, with commas only between thousands', () => {
    const amounts = ['"1,250.00"', '"-₱1,500.25"', '+100', ''];
    const csv = ['date,description,amount', ...amounts.map((amount) => `2026-12-04,Fee,${amount}`)].join('\n');
    expect(parseStatementCsv(csv).rows.map(({ amount }) => amount)).toEqual(['1250.00', '-1500.25', '100', '']);
});

it('names each line of the text that it cannot read', () => {
    const csv = [
        'date,description,reference,amount',
        '2026-12-04,"Two',
        'lines",,-10',
        '',
        '2026-12-05,Fee,,"12,50"',
        '2026-12-06,Fee,,12,50',
        '2026-12-07,Fee,,(5.00),',
    ].join('\r\n');
    const { rows, unreadable } = parseStatementCsv(csv);
    expect(rows.map(({ amount }) => amount)).toEqual(['-10']);
    expect(unreadable).toEqual([
        { line: 5, reason: '“12,50” is not an amount. Write it like 1,000.50 or -1,000.50.' },
        { line: 6, reason: 'It has more columns than the first line. Put a text with a comma in quotation marks.' },
        { line: 7, reason: '“(5.00)” is not an amount. Write it like 1,000.50 or -1,000.50.' },
    ]);
});
