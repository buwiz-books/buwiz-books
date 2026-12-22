import { describe, expect, it } from 'vitest';
import type { ProfitLossReport, ReportAccountLine } from '@/types/books';
import { buildReportCsv } from './csvExport';

const line = (
    code: string,
    name: string,
    account_type: ReportAccountLine['account_type'],
    amount: string,
): ReportAccountLine => ({
    account_id: code,
    code,
    name,
    account_type,
    amount,
});

const profitLoss = {
    from: '2026-01-01',
    to: '2026-01-31',
    revenue: [line('40100', 'Sales', 'revenue', '1000.00')],
    total_revenue: '1000.00',
    cost_of_goods_sold: [line('50100', 'Materials', 'cost_of_revenue', '200.00')],
    total_cogs: '200.00',
    gross_profit: '800.00',
    operating_expenses: [line('60100', '=Rent', 'expense', '300.00')],
    total_operating_expenses: '300.00',
    other_income_expense: [
        line('70100', 'Interest', 'other_income', '70.00'),
        line('80100', '-Bank charges', 'other_expense', '-20.00'),
    ],
    total_other: '50.00',
    net_income: '550.00',
} satisfies ProfitLossReport;

const rows = () =>
    buildReportCsv({ tab: 'profit-loss', profitLoss })
        .split('\r\n')
        .map((row) => row.split(','));

describe('profit and loss CSV', () => {
    it('has every account, so the rows add up to net income', () => {
        const costs = ['Cost of Goods Sold', 'Operating Expenses'];
        const total = rows()
            .slice(1)
            .filter(([, code]) => code)
            .reduce((sum, [section, , , amount]) => sum + Number(amount) * (costs.includes(section) ? -1 : 1), 0);
        expect(total).toBe(550);
        expect(rows()).toContainEqual(['Total Other Income / (Expense)', '', '', '50.00']);
    });

    it('does not let a name run as a formula and keeps negative amounts as numbers', () => {
        expect(rows()).toContainEqual(['Operating Expenses', '60100', "'=Rent", '300.00']);
        expect(rows()).toContainEqual(['Other Income / (Expense)', '80100', "'-Bank charges", '-20.00']);
    });
});
