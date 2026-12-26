import { describe, expect, it, vi } from 'vitest';
import { defaultYear, periodChoices } from './PeriodPicker';
import { candidates, countInfo, pickerField, rank, rangeError } from './tokens';
import type { Control, Field } from './operations';

describe('TMP input controls', () => {
    const limits: NonNullable<Control['period']> = {
        max_days: 366,
        max_ranges: 4,
        modes: ['month', 'quarter', 'date', 'ranges'],
    };
    it('ranks exact matches, then prefixes, then substrings', () => {
        expect(rank('Cat', 'cat')).toBeLessThan(rank('Category', 'cat'));
        expect(rank('Category', 'cat')).toBeLessThan(rank('Subcategory', 'cat'));
        expect(rank('Status', 'cat')).toBe(Infinity);
        expect(periodChoices(2026, 'month', 'dec', 1)[0].value).toEqual({ mode: 'month', year: 2026, month: 12 });
        expect(periodChoices(2024, 'quarter', 'q3', 7)[0]).toMatchObject({
            detail: 'Jan to Mar 2025',
            value: { mode: 'quarter', year: 2024, quarter: 3 },
        });
    });
    it('opens quarters on the business year that has started, and the other modes on the calendar year', () => {
        const calendar = { today: '2027-02-10', fiscal_start: 7 };
        expect(defaultYear(calendar, 'quarter')).toBe(2026);
        for (const mode of ['month', 'date', 'ranges'] as const) expect(defaultYear(calendar, mode)).toBe(2027);
        expect(defaultYear({ ...calendar, today: '2027-06-30' }, 'quarter')).toBe(2026);
        expect(defaultYear({ ...calendar, today: '2027-07-01' }, 'quarter')).toBe(2027);
        expect(defaultYear({ ...calendar, fiscal_start: 1 }, 'quarter')).toBe(2027);
    });
    it('shows either field suggestions or one value picker, never both', () => {
        const category: Field = {
            name: 'category',
            kind: 'category',
            description: 'Category',
            required: true,
            resolver: 'books:categories',
        };
        const period: Field = {
            name: 'period',
            kind: 'period',
            description: 'Period',
            required: true,
            resolver: 'books:periods',
        };
        const control: Control = { control: 'search', min: 1, max: 1, repeatable: false };
        const fields = [
            { field: category, control },
            { field: period, control: { ...control, control: 'period' as const, period: limits } },
        ];
        expect(pickerField(fields, 'cat')).toBeUndefined();
        expect(pickerField(fields, 'period')).toBeUndefined();
        expect(pickerField(fields, 'util')).toBe(category);
        expect(pickerField(fields, 'cat', period)).toBe(period);
        expect(pickerField([], '', period)).toBe(period);
        expect(pickerField(fields, '')).toBeUndefined();
    });
    it('says why a lookup was refused', async () => {
        const field: Field = {
            name: 'account',
            kind: 'account',
            description: 'Account',
            required: true,
            resolver: 'books:accounts',
        };
        const reply = vi.spyOn(globalThis, 'fetch');
        const lookup = (status: number, headers = {}) => {
            reply.mockResolvedValueOnce(Response.json({}, { status, headers }));
            const target = { slug: 'demo', operation: 'ledger.account_activity', field };
            return candidates(target, 'cash', new AbortController().signal);
        };
        try {
            const signedOut = 'You are signed out. Sign in again.';
            await expect(lookup(401)).rejects.toThrow(signedOut);
            await expect(lookup(403, { 'X-CSRF-Error': 'token-mismatch' })).rejects.toThrow(signedOut);
            await expect(lookup(429)).rejects.toThrow('Too many requests. Try again in a minute.');
            await expect(lookup(403)).rejects.toThrow('Access denied');
            await expect(lookup(422)).rejects.toThrow('Invalid selection. Check the filters.');
            await expect(lookup(500)).rejects.toThrow('Lookup unavailable. Try again.');
        } finally {
            reply.mockRestore();
        }
    });
    it('hides filled single fields and distinguishes minimums, caps and unlimited lists', () => {
        const c: Control = { control: 'search', min: 2, max: 4, repeatable: true };
        expect(countInfo(c, 1)).toEqual({ invalid: true, full: false, counter: '1/4' });
        expect(countInfo(c, 4)).toEqual({ invalid: false, full: true, counter: '4/4' });
        expect(countInfo(c, 5).invalid).toBe(true);
        expect(countInfo({ ...c, max: null }, 6)).toEqual({ invalid: false, full: false, counter: '6' });
        expect(countInfo({ ...c, min: 0, max: 1, repeatable: false }, 0).invalid).toBe(false);
        expect(countInfo({ ...c, min: 1, max: 1, repeatable: false }, 1).full).toBe(true);
    });
    it('counts inclusive days and rejects malformed, repeated and overlapping ranges', () => {
        const first = { from: '2024-01-01', to: '2024-12-31' },
            next = { from: '2025-01-01', to: '2025-01-01' };
        expect(rangeError([first], limits)).toBe('');
        expect(rangeError([first, next], limits)).toContain('366');
        expect(rangeError([first, first], limits)).toContain('overlap');
        expect(rangeError([{ ...next, from: first.to }, first], limits)).toContain('overlap');
        expect(rangeError([{ ...first, to: '' }], limits)).toBeTruthy();
        expect(rangeError([{ ...first, to: '2023-02-29' }], limits)).toBeTruthy();
        expect(rangeError([{ ...first, from: next.from }], limits)).toBeTruthy();
        expect(rangeError([next, { ...first, from: '2024-01-02' }], limits)).toBe('');
    });
});
