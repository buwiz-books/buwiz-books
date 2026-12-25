import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import { UncodedTaxNotice } from './UncodedTaxNotice';

vi.mock('@inertiajs/react', () => ({
    Link: ({ href, children }: { href: string; children: React.ReactNode }) => <a href={href}>{children}</a>,
}));

const notice = (amount: string) =>
    renderToStaticMarkup(
        <UncodedTaxNotice
            accounts={[{ account_id: 'vat', account_number: '21100', account_name: 'Output VAT Payable', amount }]}
            currency="PHP"
            slug="shop"
        />,
    );

describe('UncodedTaxNotice', () => {
    it('names each account with the tax that the totals leave out', () => {
        const html = notice('120.00000000');

        expect(html).toContain('This account has tax on lines without a tax code');
        expect(html).toMatch(/href="[^"]*\/shop\/accounts\?selected=vat">21100 Output VAT Payable<\/a>/);
        expect(html).toContain('₱120.00');
    });

    it('says which entries to correct and which to leave', () => {
        const html = notice('120.00000000');

        expect(html).toContain('put the tax code on the tax line');
        expect(html).toContain('Leave an opening balance, a transfer between accounts and an entry that is already');
        expect(html).not.toContain('minus amount');
    });

    it('explains a minus amount without the advice to correct an entry', () => {
        const html = notice('-120.00000000');

        expect(html).toContain('A minus amount is the reversal of an entry from another period that had no tax code');
        expect(html).toContain('-₱120.00');
        expect(html).not.toContain('void or amend');
    });

    it('shows nothing when every tax line has a code', () => {
        expect(renderToStaticMarkup(<UncodedTaxNotice accounts={[]} currency="PHP" slug="shop" />)).toBe('');
    });
});
