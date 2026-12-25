import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import type { AccountItem } from '@/types/books';
import type { JournalDraftLine, PaySplitLine } from './helpers';
import { JournalForm } from './JournalForm';
import { PayForm } from './PayForm';

const OPTIONS = {
    accounts: [{ id: 'cash', name: 'Cash', account_type: 'asset' } as AccountItem],
    parties: [{ id: 'meralco', name: 'Meralco', party_type: 'vendor' }],
    taxCodes: [{ id: 'vat', code: 'VAT', name: 'VAT', tax_type: 'vat', rate: '12' }],
    dimensions: [{ id: 'cebu', code: 'CEB', name: 'Cebu', dimension_type: 'location' }],
};
const TAGS = { tax_code_id: 'vat', dimension_id: 'cebu' };

function journalForm(line: Partial<JournalDraftLine> = {}) {
    return renderToStaticMarkup(
        <JournalForm
            {...OPTIONS}
            lines={[
                {
                    key: 'jl-1',
                    account_id: 'cash',
                    description: '',
                    debit: '',
                    credit: '',
                    party_id: 'meralco',
                    ...TAGS,
                    ...line,
                },
            ]}
            currency="PHP"
            onUpdateLine={vi.fn()}
            onAddLine={vi.fn()}
            onCopyLine={vi.fn()}
            onRemoveLine={vi.fn()}
        />,
    );
}

function payForm(split: Partial<PaySplitLine> = {}) {
    return renderToStaticMarkup(
        <PayForm
            {...OPTIONS}
            mode="pay_out"
            currency="PHP"
            bankAccountId="cash"
            partyId="meralco"
            splits={[{ key: 'sp-1', account_id: 'cash', description: '', amount: '', ...TAGS, ...split }]}
            onBankAccountChange={vi.fn()}
            onPartyChange={vi.fn()}
            onUpdateSplit={vi.fn()}
            onAddSplit={vi.fn()}
            onRemoveSplit={vi.fn()}
        />,
    );
}

describe('the party, tax code and dimension of an entry', () => {
    it('can be cleared', () => {
        for (const form of [journalForm(), payForm()]) {
            expect(form.match(/aria-label="Clear selection"/g)).toHaveLength(3);
        }
    });
});

describe('an amount field', () => {
    it('keeps what was typed and shows a hint when it is not a number', () => {
        for (const form of [journalForm({ debit: '12,50' }), payForm({ amount: '12,50' })]) {
            expect(form).toContain('value="12,50"');
            expect(form).toContain('Enter a positive number, such as 1,000.50.');
        }
        for (const form of [journalForm({ debit: '1,000.50' }), payForm()]) {
            expect(form).not.toContain('Enter a positive number');
        }
    });
});
