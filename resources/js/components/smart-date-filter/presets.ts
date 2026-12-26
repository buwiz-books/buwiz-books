import type { DatePreset, PresetOption } from '@/components/smart-date-filter/types';
import type { BusinessCalendar } from '@/hooks/useBusinessCalendar';
import {
    addDays,
    businessQuarter,
    businessYear,
    monthEnd,
    monthStart,
    periodLabel,
    type DateRange,
} from '@/lib/businessYear';

const isDate = (date: string) => !Number.isNaN(Date.parse(date));

/** The quarter and year buttons also say which months they mean. */
export function getPresetList(calendar: BusinessCalendar): PresetOption[] {
    const months = (value: DatePreset, label: string): PresetOption => {
        const { from, to } = computePreset(value, calendar);
        return { value, label, months: periodLabel(from, to, calendar.startMonth) };
    };
    return [
        { value: 'today', label: 'Today' },
        { value: 'yesterday', label: 'Yesterday' },
        { value: 'last_7_days', label: 'Last 7 Days' },
        { value: 'last_30_days', label: 'Last 30 Days' },
        { value: 'this_month', label: 'This Month' },
        { value: 'last_month', label: 'Last Month' },
        months('this_quarter', 'This Quarter'),
        months('last_quarter', 'Last Quarter'),
        months('this_year', 'This Year'),
        months('last_year', 'Last Year'),
        months('year_to_date', 'Year to Date'),
    ];
}

export function computePreset(preset: DatePreset, { today, startMonth }: BusinessCalendar): DateRange {
    switch (preset) {
        case 'today':
        case 'custom':
            return { from: today, to: today };
        case 'yesterday':
            return { from: addDays(today, -1), to: addDays(today, -1) };
        case 'last_7_days':
            return { from: addDays(today, -6), to: today };
        case 'last_30_days':
            return { from: addDays(today, -29), to: today };
        case 'this_month':
            return { from: monthStart(today), to: monthEnd(today) };
        case 'last_month':
            return { from: monthStart(today, -1), to: monthEnd(today, -1) };
        case 'this_quarter':
            return businessQuarter(today, startMonth);
        case 'last_quarter':
            return businessQuarter(addDays(businessQuarter(today, startMonth).from, -1), startMonth);
        case 'this_year':
            return businessYear(today, startMonth);
        case 'last_year':
            return businessYear(addDays(businessYear(today, startMonth).from, -1), startMonth);
        case 'year_to_date':
            return { from: businessYear(today, startMonth).from, to: monthEnd(today) };
    }
}

function monthsBetween(from: string, to: string): number {
    const [[y1, m1], [y2, m2]] = [from, to].map((date) => date.split('-').map(Number));
    return (y2 - y1) * 12 + m2 - m1;
}

export function stepRange(from: string, to: string, direction: -1 | 1): DateRange {
    if (!isDate(from) || !isDate(to)) return { from, to };

    if (from === monthStart(from) && to === monthEnd(to)) {
        const step = direction * (monthsBetween(from, to) + 1);
        return { from: monthStart(from, step), to: monthEnd(to, step) };
    }

    const days = direction * (Math.round((Date.parse(to) - Date.parse(from)) / 86_400_000) + 1);
    return { from: addDays(from, days), to: addDays(to, days) };
}

export function formatRangeLabel(from: string, to: string, startMonth: number): string {
    if (!from || !to) return 'Select date range';
    if (!isDate(from) || !isDate(to)) return `${from} – ${to}`;
    return periodLabel(from, to, startMonth);
}

function isYearToDate(from: string, to: string, calendar: BusinessCalendar, preset?: DatePreset): boolean {
    if (preset === 'year_to_date') return true;
    if (preset || !isDate(from) || !isDate(to)) return false;

    const { today } = calendar;
    if (from !== businessYear(today, calendar.startMonth).from) return false;

    // The first month, the first quarter and the full year are periods of their own.
    if (to === monthEnd(to) && [0, 2, 11].includes(monthsBetween(from, to))) return false;

    return (addDays(today, -1) <= to && to <= addDays(today, 1)) || to === monthEnd(today);
}

export function computePrevRange(from: string, to: string, calendar: BusinessCalendar, preset?: DatePreset): DateRange {
    if (isYearToDate(from, to, calendar, preset)) return { from, to };
    return stepRange(from, to, -1);
}

export function computeNextRange(from: string, to: string, calendar: BusinessCalendar, preset?: DatePreset): DateRange {
    if (isYearToDate(from, to, calendar, preset)) return { from, to };
    return stepRange(from, to, 1);
}

export function isPrevDisabled(from: string, to: string, calendar: BusinessCalendar, preset?: DatePreset): boolean {
    if (!isDate(from) || !isDate(to)) return true;
    if (isYearToDate(from, to, calendar, preset)) return true;
    return Number(from.slice(0, 4)) <= 1990;
}

export function isNextDisabled(from: string, to: string, calendar: BusinessCalendar, preset?: DatePreset): boolean {
    if (!isDate(from) || !isDate(to)) return true;
    if (isYearToDate(from, to, calendar, preset)) return true;
    return stepRange(from, to, 1).from > calendar.today;
}
