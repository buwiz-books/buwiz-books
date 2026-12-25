import type { ComponentProps } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
import { CategoryDetail } from './CategoryDetail';

function detail(changes: Partial<ComponentProps<typeof CategoryDetail>> = {}): string {
    return renderToStaticMarkup(
        <CategoryDetail
            name="Power"
            accountNumber="60410"
            accountType="expense"
            showTaxLabels
            onDelete={vi.fn()}
            {...changes}
        />,
    );
}

it('offers Delete for every category that is not a system category', () => {
    expect(detail({ parentName: null })).toContain('aria-label="Delete category"');
    expect(detail({ parentName: 'Utilities' })).toContain('aria-label="Delete category"');
    expect(detail({ isSystem: true })).not.toContain('aria-label="Delete category"');
});

it('links to the activity of the category page and offers no Delete for a used category', () => {
    const html = detail({ hasTransactions: true, detailHref: '/w/acme/accounts/category/power' });
    expect(html).not.toContain('No Activity');
    expect(html).toMatch(/<a href="\/w\/acme\/accounts\/category\/power"[^>]*>View activity<\/a>/);
    expect(html).toMatch(/<button[^>]*title="Deactivate it instead: it has transactions"[^>]*disabled=""/);
});
