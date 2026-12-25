import type { ComponentProps } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
import LedgerFilters from './LedgerFilters';

function filters(amounts: { amountMin: string; amountMax: string }) {
    const props: ComponentProps<typeof LedgerFilters> = {
        isOpen: true,
        onClose: vi.fn(),
        typeFilter: [],
        onTypeFilterChange: vi.fn(),
        statusFilter: [],
        onStatusFilterChange: vi.fn(),
        sourceFilter: [],
        onSourceFilterChange: vi.fn(),
        matchedFilter: [],
        onMatchedFilterChange: vi.fn(),
        onAmountMinChange: vi.fn(),
        onAmountMaxChange: vi.fn(),
        partyFilter: [],
        onPartyFilterChange: vi.fn(),
        partyOptions: [],
        departmentFilter: [],
        onDepartmentFilterChange: vi.fn(),
        departmentOptions: [],
        locationFilter: [],
        onLocationFilterChange: vi.fn(),
        locationOptions: [],
        onClearAll: vi.fn(),
        ...amounts,
    };
    return renderToStaticMarkup(<LedgerFilters {...props} />);
}

it('counts an amount as a filter only when it is a number, and gives a hint when it is not', () => {
    for (const [amountMin, amountMax, count, hints] of [
        ['', '', 0, 0],
        ['-1,000', '2000', 2, 0],
        ['12,50', '2000', 1, 1],
        ['12,50', 'abc', 0, 2],
    ] as const) {
        const page = filters({ amountMin, amountMax });

        // The counts of the drawer and of the section.
        expect(page.match(/<span class="rounded-full[^>]*>(\d+)<\/span>/g) ?? []).toHaveLength(count ? 2 : 0);
        expect(page.includes(`>${count}</span>`)).toBe(count > 0);
        expect(page.match(/Enter a number, such as 1,000\.50\./g) ?? []).toHaveLength(hints);
    }
});
