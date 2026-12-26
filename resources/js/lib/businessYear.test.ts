import { describe, expect, it } from 'vitest';
import {
    addDays,
    businessQuarter,
    businessYear,
    businessYearFrom,
    businessYearNumber,
    periodLabel,
} from './businessYear';
import cases from './businessYear.cases.json';

describe('business year', () => {
    it.each(cases.periods)('on $date from month $start_month', ({ start_month, date, ...expected }) => {
        const named = ({ from, to }: { from: string; to: string }) => ({
            from,
            to,
            label: periodLabel(from, to, start_month),
        });
        const year = businessYear(date, start_month);
        const quarter = businessQuarter(date, start_month);
        expect({
            year: named(year),
            last_year: named(businessYear(addDays(year.from, -1), start_month)),
            quarter: named(quarter),
            last_quarter: named(businessQuarter(addDays(quarter.from, -1), start_month)),
        }).toEqual(expected);
        expect(businessYearFrom(businessYearNumber(date, start_month), start_month)).toEqual(year);
    });

    it.each(cases.labels)('names $from to $to "$label"', ({ start_month, from, to, label }) => {
        expect(periodLabel(from, to, start_month)).toBe(label);
    });

    it('always shows the months in text that is kept', () => {
        expect(periodLabel('2026-01-01', '2026-12-31')).toBe('Jan to Dec 2026');
    });
});
