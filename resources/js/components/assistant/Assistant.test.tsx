import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { Elapsed, MonthEndCheck } from './Assistant';

describe('Running time', () => {
    it('shows the seconds without announcing each one', () => {
        expect(renderToStaticMarkup(createElement(Elapsed))).toMatch(/^<span aria-hidden="true"[^>]*>0s<\/span>$/);
    });
});

describe('Month-end check', () => {
    it('is offered only where the catalog has all of its reads', () => {
        const reads = ['reports.profit_and_loss', 'ledger.largest_expense', 'ledger.largest_journal'];
        const form = (runnable: string[]) =>
            renderToStaticMarkup(
                createElement(MonthEndCheck, {
                    runnable,
                    busy: false,
                    form: { runYear: 2027, runMonth: 2 },
                    enter: () => {},
                    start: () => {},
                }),
            );
        expect(form(['ledger.account_activity', ...reads])).toContain('Run month-end check');
        for (const missing of reads) expect(form(reads.filter((id) => id !== missing))).toBe('');
        expect(form([])).toBe('');
    });
});
