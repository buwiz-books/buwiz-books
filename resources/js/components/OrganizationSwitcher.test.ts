import { describe, expect, it } from 'vitest';
import { getWorkspaceSubpath } from './OrganizationSwitcher';

const ID = '7f1c2d34-5a6b-4c7d-8e9f-0a1b2c3d4e5f';

describe('getWorkspaceSubpath', () => {
    it.each([
        [`/w/a/transactions/${ID}`, '/transactions'],
        [`/w/a/accounts/category/${ID.toUpperCase()}?tab=activity`, '/accounts'],
        [`/w/a/reconciliations/${ID}`, '/reconciliations'],
        [`/w/a/rules/${ID}/edit`, '/rules'],
    ])('leaves the record on %s for its list', (url, subpath) => {
        expect(getWorkspaceSubpath(url, 'a')).toBe(subpath);
    });

    it.each(['/reports/tax-summary', '/review/transactions', '/rules/new', '/financials'])('stays on %s', (page) => {
        expect(getWorkspaceSubpath(`/w/a${page}?from=2026-01-01`, 'a')).toBe(page);
    });

    it('leaves the migration page, which the other workspace may not have', () => {
        expect(getWorkspaceSubpath('/w/a/migration?batch=1', 'a')).toBe('/transactions');
    });

    it('starts with the transactions outside a workspace page', () => {
        expect(getWorkspaceSubpath('/w/a', 'a')).toBe('/transactions');
        expect(getWorkspaceSubpath('/workspaces/create', 'a')).toBe('/transactions');
    });
});
