/**
 * What "year" and "quarter" mean for a business: its year starts in `fiscal_year_start_month` of the workspace, and its
 * quarters are the four blocks of three months from there. Tax periods follow tax law, not this setting.
 *
 * `src/accounting/business_year.rs` is the same rule on the server. The tests of both read `businessYear.cases.json`.
 * Every date is a `YYYY-MM-DD` text, so the time zone of the browser plays no part.
 */
export interface DateRange {
    from: string;
    to: string;
}

const MONTHS = 'January February March April May June July August September October November December'.split(' ');

function parts(date: string) {
    const [year, month, day] = date.split('-').map(Number);
    return { year, day, name: MONTHS[month - 1], month: MONTHS[month - 1].slice(0, 3) };
}

/** The day `day` of the month that is `months` after the month of `date`. Day 0 is the last day of the month before. */
function monthDay(date: string, months: number, day: number): string {
    const [year, month] = date.split('-').map(Number);
    return new Date(Date.UTC(year, month - 1 + months, day)).toISOString().slice(0, 10);
}

export const monthStart = (date: string, months = 0) => monthDay(date, months, 1);
export const monthEnd = (date: string, months = 0) => monthDay(date, months + 1, 0);
export const addDays = (date: string, days: number) => monthDay(date, 0, Number(date.slice(8, 10)) + days);

function block(date: string, startMonth: number, months: number): DateRange {
    const elapsed = (Number(date.slice(5, 7)) - startMonth + 12) % months;
    return { from: monthStart(date, -elapsed), to: monthEnd(date, months - 1 - elapsed) };
}

/** The business year that holds `date`. The year before is the one that holds the day before. */
export const businessYear = (date: string, startMonth: number) => block(date, startMonth, 12);
/** The quarter that holds `date`. */
export const businessQuarter = (date: string, startMonth: number) => block(date, startMonth, 3);

/** The calendar year in which the business year that holds `date` starts. */
export const businessYearNumber = (date: string, startMonth: number) =>
    Number(businessYear(date, startMonth).from.slice(0, 4));
/** The business year that starts in the calendar year `year`. */
export const businessYearFrom = (year: number, startMonth: number) =>
    businessYear(`${year}-${String(startMonth).padStart(2, '0')}-01`, startMonth);

export const shortMonth = (date: string) => parts(date).month;

/**
 * Names a period by its months, because countries name a year that starts in July differently. Only a year that starts
 * in January is a plain number. Text that is kept, such as an answer in the chat, leaves out `startMonth` and always
 * shows the months.
 */
export function periodLabel(from: string, to: string, startMonth?: number): string {
    const [first, last] = [parts(from), parts(to)];
    const sameYear = first.year === last.year;
    const sameMonth = from.slice(0, 7) === to.slice(0, 7);
    if (from === to) return `${first.month} ${first.day}, ${first.year}`;
    if (from === monthStart(from) && to === monthEnd(to)) {
        if (sameMonth) return `${first.name} ${first.year}`;
        if (startMonth === 1 && to === businessYear(from, 1).to && from === businessYear(from, 1).from)
            return String(first.year);
        return `${first.month}${sameYear ? '' : ` ${first.year}`} to ${last.month} ${last.year}`;
    }
    if (sameMonth) return `${first.month} ${first.day} to ${last.day}, ${first.year}`;
    return `${first.month} ${first.day}${sameYear ? '' : `, ${first.year}`} to ${last.month} ${last.day}, ${last.year}`;
}
