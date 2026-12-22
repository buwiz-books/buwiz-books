import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
import type { AccountTreeNode } from '@/types/books';
import { NestedSubcategoryTree } from './NestedSubcategoryTree';

it('keeps the minus sign of a month that only holds a reversal', () => {
    const html = renderToStaticMarkup(
        <NestedSubcategoryTree
            slug="demo"
            nodes={[
                { id: 'repairs', name: 'Repairs', account_number: '60110', children: [] } as unknown as AccountTreeNode,
            ]}
            childStats={{ repairs: { count: 3, balance: '-950.00' } }}
            timeSeriesData={{}}
            currency="PHP"
        />,
    );
    expect(html).toMatch(/-[^0-9]*950\.00/);
});
