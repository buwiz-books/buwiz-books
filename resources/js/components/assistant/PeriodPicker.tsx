import { useState } from 'react';
import { ChevronLeft, ChevronRight, Plus, X } from 'lucide-react';
import { businessQuarter, businessYearFrom, businessYearNumber, monthStart, periodLabel } from '@/lib/businessYear';
import type { Calendar, Control } from './operations';
import { rangeError, rank, type Period } from './tokens';

const months = 'January February March April May June July August September October November December'.split(' ');
const modes = { month: 'Monthly', quarter: 'Quarterly', date: 'Date', ranges: 'Custom range' };
type Mode = Period['mode'];
const blank = () => ({ from: '', to: '' });

function quarterMonths(year: number, quarter: number, startMonth: number) {
    const { from, to } = businessQuarter(monthStart(businessYearFrom(year, startMonth).from, quarter * 3), startMonth);
    return periodLabel(from, to);
}

export function periodChoices(year: number, mode: Mode, query: string, startMonth: number) {
    const labels = mode === 'month' ? months : mode === 'quarter' ? ['Q1', 'Q2', 'Q3', 'Q4'] : [];
    return labels
        .map((label, i) => ({
            label,
            detail: mode === 'quarter' ? quarterMonths(year, i, startMonth) : '',
            score: rank(label, query),
            value:
                mode === 'month'
                    ? ({ mode, year, month: i + 1 } as const)
                    : ({ mode: 'quarter', year, quarter: i + 1 } as const),
        }))
        .filter((c) => Number.isFinite(c.score))
        .sort((a, b) => a.score - b.score);
}

/** A quarter belongs to the business year that starts in the shown year. */
export function defaultYear({ today, fiscal_start }: Calendar, mode: Mode) {
    return businessYearNumber(today, mode === 'quarter' ? fiscal_start : 1);
}

interface Props {
    calendar: Calendar;
    limits: NonNullable<Control['period']>;
    initial?: Period;
    query: string;
    index: number;
    reset: () => void;
    pick: (period: Period) => void;
    busy: boolean;
}

export function PeriodPicker({ calendar, limits, initial, query, index, reset, pick, busy }: Props) {
    const current = Number(calendar.today.slice(0, 4));
    const [mode, setMode] = useState<Mode>(initial?.mode ?? 'month');
    // A chosen year stays in every mode; without one, the year follows the mode.
    const [chosenYear, setChosenYear] = useState(() => {
        const edited =
            initial && 'year' in initial
                ? initial.year
                : initial?.mode === 'date'
                  ? Number(initial.date.slice(0, 4))
                  : undefined;
        return edited === defaultYear(calendar, mode) ? undefined : edited;
    });
    const year = chosenYear ?? defaultYear(calendar, mode);
    const shownYear = businessYearFrom(year, calendar.fiscal_start);
    const [date, setDate] = useState(initial?.mode === 'date' ? initial.date : '');
    const [ranges, setRanges] = useState(initial?.mode === 'ranges' ? initial.ranges : [blank()]);
    const choices = periodChoices(year, mode, query, calendar.fiscal_start);
    const initialOffset =
        !query && initial && initial.mode === mode && 'year' in initial && initial.year === year
            ? initial.mode === 'month'
                ? initial.month - 1
                : initial.mode === 'quarter'
                  ? initial.quarter - 1
                  : 0
            : 0;
    const selectedIndex = choices.length ? (index + initialOffset) % choices.length : 0;
    const error = rangeError(ranges, limits);
    function changeYear(next: number) {
        if (next < 1000 || next > 9998) return;
        setChosenYear(next);
        setDate('');
        reset();
    }
    return (
        <fieldset disabled={busy} className="ba-period" aria-label="Period">
            <div className="ba-strip">
                {mode !== 'ranges' && (
                    <>
                        <button aria-label="Previous year" onClick={() => changeYear(year - 1)}>
                            <ChevronLeft size={16} />
                        </button>
                        <select aria-label="Year" value={year} onChange={(e) => changeYear(Number(e.target.value))}>
                            {Array.from({ length: 151 }, (_, i) => current + 25 - i)
                                .concat(year)
                                .filter((v, i, all) => all.indexOf(v) === i)
                                .map((y) => (
                                    <option key={y}>{y}</option>
                                ))}
                        </select>
                        <button aria-label="Next year" onClick={() => changeYear(year + 1)}>
                            <ChevronRight size={16} />
                        </button>
                    </>
                )}
                {limits.modes.map((key) => (
                    <button
                        key={key}
                        aria-pressed={mode === key}
                        onClick={() => {
                            setMode(key);
                            reset();
                        }}
                    >
                        {modes[key]}
                    </button>
                ))}
            </div>
            {mode === 'quarter' && <small>Year: {periodLabel(shownYear.from, shownYear.to)}</small>}
            {(mode === 'month' || mode === 'quarter') && (
                <div className="ba-strip" role="listbox" aria-label={modes[mode]}>
                    {choices.map(({ label, detail, value }, i) => (
                        <button
                            key={label}
                            role="option"
                            id={`ba-period-${i}`}
                            aria-selected={i === selectedIndex}
                            data-picker-choice
                            onClick={() => pick(value)}
                        >
                            {label}
                            {detail && <small className="ml-1">{detail}</small>}
                        </button>
                    ))}
                    {!choices.length && <small>No matches</small>}
                </div>
            )}
            {mode === 'date' && (
                <div className="ba-strip">
                    <input
                        type="date"
                        aria-label="Date"
                        min={`${year}-01-01`}
                        max={`${year}-12-31`}
                        value={date}
                        onChange={(e) => setDate(e.target.value)}
                    />
                    <button
                        className="ba-apply"
                        disabled={!date || Number(date.slice(0, 4)) !== year}
                        onClick={() => pick({ mode, date })}
                    >
                        Apply
                    </button>
                </div>
            )}
            {mode === 'ranges' && (
                <>
                    {ranges.map((pair, i) => (
                        <div className="ba-strip" key={i}>
                            {(['from', 'to'] as const).map((side) => (
                                <label key={side}>
                                    {side === 'from' ? 'From' : 'To'}
                                    <input
                                        type="date"
                                        aria-label={`Range ${i + 1} ${side}`}
                                        value={pair[side]}
                                        onChange={(e) =>
                                            setRanges(
                                                ranges.map((r, j) => (j === i ? { ...r, [side]: e.target.value } : r)),
                                            )
                                        }
                                    />
                                </label>
                            ))}
                            <button
                                aria-label={`Remove range ${i + 1}`}
                                disabled={ranges.length === 1}
                                onClick={() => setRanges(ranges.filter((_, j) => j !== i))}
                            >
                                <X size={15} />
                            </button>
                        </div>
                    ))}
                    <div className="ba-strip">
                        {limits.max_ranges > 1 && (
                            <button
                                disabled={ranges.length >= limits.max_ranges}
                                onClick={() => setRanges([...ranges, blank()])}
                            >
                                <Plus size={14} />
                                Add range
                            </button>
                        )}
                        <small role="status" className={error ? 'ba-invalid' : ''}>
                            {ranges.length}/{limits.max_ranges} {error}
                        </small>
                        <button className="ba-apply" disabled={Boolean(error)} onClick={() => pick({ mode, ranges })}>
                            Apply
                        </button>
                    </div>
                </>
            )}
        </fieldset>
    );
}
