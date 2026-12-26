import { describe, expect, it } from 'vitest';
import { computePreset, computePrevRange, formatRangeLabel, getPresetList, isNextDisabled, stepRange } from './presets';

const july = (today: string) => ({ today, startMonth: 7 });
const january = (today: string) => ({ today, startMonth: 1 });

describe('date buttons', () => {
    it.each([
        ['this_quarter', '2026-10-01', '2026-12-31'],
        ['last_quarter', '2026-07-01', '2026-09-30'],
        ['this_year', '2026-07-01', '2027-06-30'],
        ['last_year', '2025-07-01', '2026-06-30'],
        ['year_to_date', '2026-07-01', '2026-12-31'],
        ['this_month', '2026-12-01', '2026-12-31'],
        ['last_month', '2026-11-01', '2026-11-30'],
        ['last_7_days', '2026-12-19', '2026-12-25'],
        ['yesterday', '2026-12-24', '2026-12-24'],
    ] as const)('%s of a year that starts in July', (preset, from, to) => {
        expect(computePreset(preset, july('2026-12-25'))).toEqual({ from, to });
    });

    it('start a new year on the first day of the start month', () => {
        expect(computePreset('this_year', july('2026-06-30')).from).toBe('2025-07-01');
        expect(computePreset('this_year', july('2026-07-01')).from).toBe('2026-07-01');
        expect(computePreset('last_30_days', january('2028-03-01')).from).toBe('2028-02-01');
    });

    it('say which months a quarter or a year has', () => {
        const months = (calendar: ReturnType<typeof july>) =>
            Object.fromEntries(getPresetList(calendar).map(({ value, months }) => [value, months]));
        expect(months(july('2026-12-25'))).toMatchObject({
            this_quarter: 'Oct to Dec 2026',
            this_year: 'Jul 2026 to Jun 2027',
            last_year: 'Jul 2025 to Jun 2026',
            year_to_date: 'Jul to Dec 2026',
        });
        expect(months(january('2026-12-25'))).toMatchObject({ this_year: '2026', last_year: '2025' });
        expect(months(january('2026-12-25')).this_month).toBeUndefined();
    });
});

describe('the period before and after', () => {
    it('is a whole business year or quarter', () => {
        expect(stepRange('2027-07-01', '2028-06-30', 1)).toEqual({ from: '2028-07-01', to: '2029-06-30' });
        expect(stepRange('2027-03-01', '2028-02-29', 1)).toEqual({ from: '2028-03-01', to: '2029-02-28' });
        expect(stepRange('2027-01-01', '2027-03-31', -1)).toEqual({ from: '2026-10-01', to: '2026-12-31' });
        expect(stepRange('2027-01-05', '2027-01-07', -1)).toEqual({ from: '2027-01-02', to: '2027-01-04' });
    });

    it('does not exist for the year to date', () => {
        const [from, to] = ['2026-07-01', '2026-11-30'];
        expect(computePrevRange(from, to, july('2026-11-10'))).toEqual({ from, to });
        expect(computePrevRange(from, to, january('2026-11-10'))).toEqual({ from: '2026-02-01', to: '2026-06-30' });
        // The first quarter keeps its steps in its own last month.
        expect(computePrevRange('2026-07-01', '2026-09-30', july('2026-09-10')).from).toBe('2026-04-01');
    });

    it('stops at today in the time zone of the business', () => {
        expect(isNextDisabled('2025-07-01', '2026-06-30', july('2026-06-30'))).toBe(true);
        expect(isNextDisabled('2025-07-01', '2026-06-30', july('2026-07-01'))).toBe(false);
    });
});

it('asks for a range while there is none', () => {
    expect(formatRangeLabel('', '', 7)).toBe('Select date range');
    expect(formatRangeLabel('soon', '2026-12-31', 7)).toBe('soon – 2026-12-31');
});
