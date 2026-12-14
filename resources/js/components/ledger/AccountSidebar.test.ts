import { describe, expect, it } from 'vitest';
import {
    collectVisibleAccountIds,
    filterAccountTree,
    getIdsCheckState,
    type SidebarAccount,
    toggleCheckedAccountIds,
} from '@/components/ledger/AccountSidebar';

function account(id: string, name: string, children: SidebarAccount[] = []): SidebarAccount {
    return {
        id,
        name,
        account_number: id.toUpperCase(),
        account_type: 'asset',
        children,
    };
}

const tree: SidebarAccount[] = [
    account('assets', 'Assets', [account('cash', 'Cash on Hand'), account('bank', 'Cash in Bank')]),
    account('utilities', 'Utilities & Communications', [
        account('power', 'Electricity & Power'),
        account('internet', 'Internet & Cloud Telecom'),
    ]),
];

const allIds = ['assets', 'cash', 'bank', 'utilities', 'power', 'internet'];

describe('AccountSidebar checked-account helpers', () => {
    it('collects every visible tree and descendant account id without duplicates', () => {
        expect(collectVisibleAccountIds(tree)).toEqual(allIds);
    });

    it('uses only the visible filtered branch when account search is active', () => {
        const visible = filterAccountTree(tree, 'power');
        expect(collectVisibleAccountIds(visible)).toEqual(['utilities', 'power']);
    });

    it('reports none, mixed, and all checked states', () => {
        expect(getIdsCheckState(allIds, new Set())).toBe('none');
        expect(getIdsCheckState(allIds, new Set(['cash', 'power']))).toBe('some');
        expect(getIdsCheckState(allIds, new Set(allIds))).toBe('all');
        expect(getIdsCheckState([], new Set(allIds))).toBe('none');
    });

    it('selects missing ids from a partial state and deselects them when all are checked', () => {
        const partial = toggleCheckedAccountIds(new Set(['cash']), ['cash', 'bank']);
        expect(Array.from(partial).sort()).toEqual(['bank', 'cash']);

        const cleared = toggleCheckedAccountIds(partial, ['cash', 'bank']);
        expect(cleared.has('cash')).toBe(false);
        expect(cleared.has('bank')).toBe(false);
    });

    it('preserves unrelated checked accounts while toggling the visible set', () => {
        const next = toggleCheckedAccountIds(new Set(['outside']), ['cash', 'bank']);
        expect(next.has('outside')).toBe(true);
        expect(next.has('cash')).toBe(true);
        expect(next.has('bank')).toBe(true);
    });
});
