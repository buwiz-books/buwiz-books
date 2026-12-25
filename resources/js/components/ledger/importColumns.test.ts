import { describe, expect, it } from 'vitest';
import { detectBankColumns, detectJournalColumns } from './importColumns';

describe('import column detection', () => {
    it('takes a name column for the party only when it is called name', () => {
        const journal = ['Reference', 'Date', 'Account Name', 'Debit', 'Credit', 'Description'];
        expect(detectJournalColumns(journal)).toMatchObject({ category_name: 'Account Name', party: '' });
        expect(detectJournalColumns(['Reference', 'Date', 'Category Name', 'Debit', 'Credit']).party).toBe('');
        expect(detectJournalColumns([...journal, 'Name']).party).toBe('Name');
        expect(detectJournalColumns([...journal, 'Vendor Name']).party).toBe('Vendor Name');

        const bank = ['Date', 'Account Name', 'Amount', 'Description'];
        expect(detectBankColumns(bank).party).toBe('');
        expect(detectBankColumns([...bank, 'Name']).party).toBe('Name');
        expect(detectBankColumns([...bank, 'Payee Name']).party).toBe('Payee Name');
    });

    it('takes a code column for the account number only when it is called code or account code', () => {
        const journal = ['Reference', 'Date', 'Account', 'Debit', 'Credit'];
        for (const other of ['Currency Code', 'Department Code', 'Tax Code']) {
            const columns = detectJournalColumns([...journal, other]);
            expect(columns).toMatchObject({ category_name: 'Account', category_number: '' });
        }
        for (const number of ['Code', 'GL Account Code', 'Account Number', 'Category Number (GL)']) {
            expect(detectJournalColumns([...journal, number]).category_number).toBe(number);
        }
    });
});
