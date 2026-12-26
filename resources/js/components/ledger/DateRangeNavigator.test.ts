import { expect, it } from 'vitest';
import { buildPeriodTabs } from './DateRangeNavigator';

const tabs = (granularity: 'month' | 'quarter' | 'year', startMonth: number, date = '2027-02-10') =>
    buildPeriodTabs(granularity, date, startMonth, '2026-12-31');

it('shows the months, quarters and years of a business year that starts in July', () => {
    const months = tabs('month', 7);
    expect(months.map((tab) => tab.label).slice(0, 7)).toEqual([
        'Jul 2026',
        'Aug',
        'Sep',
        'Oct',
        'Nov',
        'Dec',
        'Jan 2027',
    ]);
    expect(months[7]).toEqual({
        id: '2027-02',
        label: 'Feb',
        from: '2027-02-01',
        to: '2027-02-28',
        isClosed: false,
    });
    expect(tabs('quarter', 7).map((tab) => [tab.label, tab.isClosed])).toEqual([
        ['Jul to Sep 2026', true],
        ['Oct to Dec 2026', true],
        ['Jan to Mar 2027', false],
        ['Apr to Jun 2027', false],
    ]);
    expect(tabs('year', 7).map((tab) => tab.label)).toEqual([
        'Jul 2024 to Jun 2025',
        'Jul 2025 to Jun 2026',
        'Jul 2026 to Jun 2027',
        'Jul 2027 to Jun 2028',
    ]);
});

it('shows plain months and years for a year that starts in January', () => {
    expect(
        tabs('month', 1)
            .map((tab) => tab.label)
            .slice(0, 2),
    ).toEqual(['Jan', 'Feb']);
    expect(tabs('year', 1).map((tab) => tab.label)).toEqual(['2025', '2026', '2027', '2028']);
});
