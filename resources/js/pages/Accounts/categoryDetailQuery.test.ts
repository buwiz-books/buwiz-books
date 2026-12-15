import { describe, expect, it } from 'vitest';
import { buildCategoryDetailDateQuery, explicitIncludeChildrenParam } from '@/pages/Accounts/categoryDetailQuery';

describe('categoryDetailQuery', () => {
    it('preserves explicit child inclusion and exclusion through date navigation', () => {
        expect(
            buildCategoryDetailDateQuery(
                '/w/manila/accounts/category/60400?from=2026-07-01&to=2026-09-30&include_children=0',
                '2026-06-01',
                '2026-06-30',
            ),
        ).toEqual({ from: '2026-06-01', to: '2026-06-30', include_children: '0' });
        expect(
            buildCategoryDetailDateQuery(
                '/w/manila/accounts/category/60400?from=2026-07-01&to=2026-09-30&include_children=1',
                '2026-10-01',
                '2026-12-31',
            ),
        ).toEqual({ from: '2026-10-01', to: '2026-12-31', include_children: '1' });
    });

    it('omits the parameter when absent or malformed so server defaults apply', () => {
        expect(buildCategoryDetailDateQuery('/w/manila/accounts/category/60400', '2026-07-01', '2026-09-30')).toEqual({
            from: '2026-07-01',
            to: '2026-09-30',
        });
        expect(explicitIncludeChildrenParam('/w/manila/accounts/category/60400?include_children=yes')).toBeNull();
        expect(explicitIncludeChildrenParam('/w/manila/accounts/category/60400?include_children=TRUE')).toBeNull();
        expect(explicitIncludeChildrenParam('/w/manila/accounts/category/60400?include_children=')).toBeNull();
        expect(explicitIncludeChildrenParam('/w/manila/accounts/category/60400?include_children=%74rue')).toBeNull();
        expect(explicitIncludeChildrenParam('/w/manila/accounts/category/60400?include_children=%30')).toBeNull();
    });

    it('preserves the true/false spellings the server also accepts', () => {
        expect(
            buildCategoryDetailDateQuery(
                '/w/manila/accounts/category/60400?from=2026-07-01&to=2026-09-30&include_children=false',
                '2026-06-01',
                '2026-06-30',
            ),
        ).toEqual({ from: '2026-06-01', to: '2026-06-30', include_children: '0' });
        expect(
            buildCategoryDetailDateQuery(
                '/w/manila/accounts/category/60400?include_children=true',
                '2026-10-01',
                '2026-12-31',
            ),
        ).toEqual({ from: '2026-10-01', to: '2026-12-31', include_children: '1' });
    });

    it('uses the first non-empty value, like the server', () => {
        expect(
            explicitIncludeChildrenParam('/w/manila/accounts/category/60400?include_children=&include_children=0'),
        ).toBe('0');
        expect(
            explicitIncludeChildrenParam('/w/manila/accounts/category/60400?include_children=1&include_children=0'),
        ).toBe('1');
    });
});
