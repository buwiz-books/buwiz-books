import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import type { TaxSummaryReport, UncodedTaxAccount } from '@/types/books';
import TaxSummaryPage from './Summary';

vi.mock('@inertiajs/react', () => ({
    Head: () => null,
    Link: ({ href, children }: { href: string; children: React.ReactNode }) => <a href={href}>{children}</a>,
    router: {},
    usePage: () => ({ props: { workspace: { slug: 'shop', functional_currency: 'PHP', timezone: 'Asia/Manila' } } }),
}));
vi.mock('@/layouts/AppLayout', () => ({ AppLayout: ({ children }: { children: React.ReactNode }) => children }));
vi.mock('@/hooks/useWorkspaceRealtime', () => ({ useWorkspaceRealtime: () => undefined }));
vi.mock('@/components/ui/Toast', () => ({ useToast: () => ({ showToast: () => undefined }) }));

function page(uncoded_tax_accounts: UncodedTaxAccount[]) {
    const taxSummary = {
        workspace_id: 'shop',
        workspace_name: 'Shop',
        tin: null,
        currency_code: 'PHP',
        period_start: '2026-06-01',
        period_end: '2026-06-30',
        income_sources: [],
        unlabelled_income: [],
        tax_code_aggregates: [],
        tagged_other_accounts: [],
        uncoded_tax_accounts,
        creditable_withholdings: '0',
        percentage_tax_withheld: '0',
        ewt_payable_total: '0',
        output_vat_total: '0',
        input_vat_total: '0',
        net_vat_payable: '0',
        control_account_deltas: [],
        forms_payload: null,
        export_problems: [],
    } satisfies TaxSummaryReport;
    return renderToStaticMarkup(
        <TaxSummaryPage
            auth={{ user: null }}
            workspace={null}
            workspaces={[]}
            from="2026-06-01"
            to="2026-06-30"
            taxSummary={taxSummary}
        />,
    );
}

describe('tax without a tax code', () => {
    it('is named above the totals that leave it out', () => {
        const html = page([
            { account_id: 'vat', account_number: '21100', account_name: 'Output VAT Payable', amount: '120.00' },
        ]);
        const [above, totals] = html.split('Net VAT Payable');

        expect(above).toContain('Some tax is not in the totals below');
        expect(above).toContain('₱120.00');
        expect(above.indexOf('₱120.00')).toBeLessThan(above.lastIndexOf('Output VAT<'));
        expect(totals).not.toContain('Some tax is not in the totals');
    });

    it('is not mentioned when there is none', () => {
        expect(page([])).not.toContain('Some tax is not in the totals');
    });
});
