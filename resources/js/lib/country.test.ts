import { describe, expect, it } from 'vitest';
import { COMMON_TIMEZONES, SUPPORTED_CURRENCIES } from '@/lib/constants';
import { countryOptions, isPhilippineWorkspace, startValuesForCountry } from './country';

describe('country', () => {
    it('shows the BIR screens only for a workspace in the Philippines', () => {
        expect(isPhilippineWorkspace({ country_code: 'PH' })).toBe(true);
        expect(isPhilippineWorkspace({ country_code: 'US' })).toBe(false);
        expect(isPhilippineWorkspace({ country_code: null })).toBe(false);
        expect(isPhilippineWorkspace(null)).toBe(false);
    });

    it('lists countries by name', () => {
        expect(countryOptions(['US', 'PH', 'CA']).map((o) => o.label)).toEqual([
            'Canada',
            'Philippines',
            'United States',
        ]);
    });

    it('starts only with values the form can show, and never keeps PHP for another country', () => {
        const currencies = SUPPORTED_CURRENCIES.map((c) => c.code);
        const timezones = COMMON_TIMEZONES.map((t) => t.value);
        for (const code of ['PH', 'US', 'CA', 'GB', 'IE', 'DE', 'FR', 'ES', 'IT', 'NL', 'SG', 'MY', 'HK', 'JP', 'AU']) {
            const start = startValuesForCountry(code);
            expect(currencies).toContain(start.currency);
            expect(timezones).toContain(start.timezone);
        }
        expect(startValuesForCountry('IN')).toEqual({ currency: '', timezone: 'UTC' });
    });
});
