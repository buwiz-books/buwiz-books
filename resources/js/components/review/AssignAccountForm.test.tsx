import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import type { FinancialAccountOption } from '@/types/books';
import { AssignAccountForm } from './AssignAccountForm';

function account(name: string, currency: string): FinancialAccountOption {
    return { id: name, account_id: name, name, account_kind: 'bank', currency_code: currency };
}

function render(financialAccounts: FinancialAccountOption[] | null): string {
    return renderToStaticMarkup(
        <AssignAccountForm
            slug="demo"
            envelopeId="envelope-1"
            currencyCode="PHP"
            financialAccounts={financialAccounts}
            onAssigned={vi.fn()}
        />,
    );
}

describe('AssignAccountForm', () => {
    it('lists only the accounts with the currency of the upload', () => {
        const html = render([account('Peso bank', 'PHP'), account('Dollar bank', 'USD')]);
        expect(html).toContain('Peso bank');
        expect(html).not.toContain('Dollar bank');
        expect(html).not.toContain('There is no financial account');
    });

    it('says so when no account has the currency of the upload', () => {
        expect(render([account('Dollar bank', 'USD')])).toContain('There is no financial account in PHP');
        expect(render(null)).not.toContain('There is no financial account');
    });
});
