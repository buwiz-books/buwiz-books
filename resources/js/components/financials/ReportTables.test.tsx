import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import type { AccountType, BalanceSheetReport, ProfitLossReport, ReportAccountLine } from '@/types/books';
import { BalanceSheetView, ProfitLossView } from './ReportTables';

const line = (code: string, name: string, account_type: AccountType, amount: string): ReportAccountLine => ({
    account_id: code,
    code,
    name,
    account_type,
    amount,
});

const profitLoss: ProfitLossReport = {
    from: '2026-01-01',
    to: '2026-01-31',
    revenue: [line('40100', 'Sales', 'revenue', '1000.00')],
    total_revenue: '1000.00',
    cost_of_goods_sold: [],
    total_cogs: '0.00',
    gross_profit: '1000.00',
    operating_expenses: [line('60100', 'Rent', 'expense', '100.00')],
    total_operating_expenses: '100.00',
    other_income_expense: [
        line('70100', 'Exchange gain', 'other_income', '70.00'),
        line('80100', 'Loan interest', 'other_expense', '-20.00'),
    ],
    total_other: '50.00',
    net_income: '950.00',
};

const balanceSheet: BalanceSheetReport = {
    as_of: '2027-01-31',
    assets: [line('10200', 'Cash in Bank', 'asset', '1415.00')],
    total_assets: '1415.00',
    liabilities: [],
    total_liabilities: '0.00',
    equity: [
        line('30100', "Owner's Capital", 'equity', '60.00'),
        line('30200', 'Retained Earnings', 'equity', '40.00'),
    ],
    retained_earnings: '1300.00',
    year_label: 'Jul 2026 to Jun 2027',
    current_period_net_income: '15.00',
    total_equity: '1415.00',
    total_liabilities_and_equity: '1415.00',
};

/** The text of a statement, one entry for each piece of text on the page. */
const texts = (html: string) => html.split(/<[^>]+>/).filter(Boolean);

const amountAfter = (page: string[], label: string) => {
    const amount = page.slice(page.indexOf(label) + 1).find((text) => /^-?₱/.test(text));
    return Number(amount?.replace(/[₱,]/g, ''));
};

describe('Profit & Loss', () => {
    it('shows other income and other expenses, so the lines add up to net income', () => {
        const page = texts(renderToStaticMarkup(<ProfitLossView report={profitLoss} currency="PHP" />));

        expect(amountAfter(page, 'Exchange gain')).toBe(70);
        expect(amountAfter(page, 'Loan interest')).toBe(-20);
        const total = amountAfter(page, 'Total Other Income / (Expense)');
        expect(total).toBe(50);
        expect(amountAfter(page, 'Gross Profit') - amountAfter(page, 'Total Operating Expenses') + total).toBe(
            amountAfter(page, 'Net Income'),
        );
    });

    it('has no such section without other income and expenses', () => {
        const report = { ...profitLoss, other_income_expense: [], total_other: '0', net_income: '900.00' };
        const html = renderToStaticMarkup(<ProfitLossView report={report} currency="PHP" />);

        expect(html).not.toContain('Other Income');
        expect(amountAfter(texts(html), 'Net Income')).toBe(900);
    });
});

describe('Balance Sheet', () => {
    it('shows the profit of this business year apart from earlier years and from the Retained Earnings account', () => {
        const page = texts(renderToStaticMarkup(<BalanceSheetView report={balanceSheet} currency="PHP" />));

        const equity = [
            'Owner&#x27;s Capital',
            'Retained Earnings',
            'Retained earnings, earlier years',
            'Net income for Jul 2026 to Jun 2027',
        ].map((name) => amountAfter(page, name));
        expect(equity).toEqual([60, 40, 1300, 15]);
        expect(equity.reduce((sum, amount) => sum + amount)).toBe(amountAfter(page, 'Total Equity'));
    });
});
