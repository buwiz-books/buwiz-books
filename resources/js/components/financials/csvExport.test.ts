import { afterEach, describe, expect, it, vi } from 'vitest';
import type { BalanceSheetReport, ProfitLossReport, ReportAccountLine } from '@/types/books';
import { buildReportCsv, downloadCsv, reportCsvFilename } from './csvExport';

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

describe('report CSV file name', () => {
    const loaded = { from: '2026-01-01', to: '2026-01-31' };

    it('has the period of the loaded report while other dates are selected', () => {
        for (const selected of [loaded, { from: '2026-01-15', to: '2026-02-28' }]) {
            expect(reportCsvFilename('shop', 'trial-balance', { loaded, selected })).toBe(
                'shop-trial-balance-2026-01-01-to-2026-01-31.csv',
            );
        }
    });

    it('is missing while the selected start date is after the end date', () => {
        const selected = { from: '2026-02-01', to: '2026-01-31' };
        expect(reportCsvFilename('shop', 'trial-balance', { loaded, selected })).toBeNull();
    });
});

describe('downloaded CSV file', () => {
    afterEach(() => {
        vi.unstubAllGlobals();
        vi.restoreAllMocks();
    });

    it('starts with the mark by which Excel knows that the text is UTF-8', async () => {
        const createObjectURL = vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:report');
        vi.stubGlobal('window', {});
        vi.stubGlobal('document', {
            createElement: () => ({ click: vi.fn() }),
            body: { appendChild: vi.fn(), removeChild: vi.fn() },
        });
        downloadCsv('report.csv', 'Account\r\nCafé Niño');

        const file = createObjectURL.mock.calls[0][0] as Blob;
        const bytes = new Uint8Array(await file.arrayBuffer());
        expect(Array.from(bytes.slice(0, 3))).toEqual([0xef, 0xbb, 0xbf]);
        expect(new TextDecoder().decode(bytes)).toBe('Account\r\nCafé Niño');
    });
});

describe('balance sheet CSV', () => {
    it('has the profit of this business year and of the earlier years', () => {
        const balanceSheet = {
            as_of: '2027-01-31',
            assets: [line('10200', 'Cash in Bank', 'asset', '1315.00')],
            total_assets: '1315.00',
            liabilities: [],
            total_liabilities: '0.00',
            equity: [],
            year_label: 'Jul 2026 to Jun 2027',
            retained_earnings: '1300.00',
            current_period_net_income: '15.00',
            total_equity: '1315.00',
            total_liabilities_and_equity: '1315.00',
        } satisfies BalanceSheetReport;

        expect(buildReportCsv({ tab: 'balance-sheet', balanceSheet })).toContain(
            [
                'Equity,,"Retained earnings, earlier years",1300.00',
                'Equity,,Net income for Jul 2026 to Jun 2027,15.00',
                'Total Equity,,,1315.00',
            ].join('\r\n'),
        );
    });
});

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
