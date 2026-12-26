import type {
    BalanceSheetReport,
    CashFlowReport,
    FinancialReportTab,
    GeneralLedgerReport,
    ProfitLossReport,
    TrialBalanceReport,
} from '@/types/books';

function csvCell(value: string | number | null | undefined): string {
    const text = String(value ?? '');
    // Spreadsheets run a cell that starts like a formula. Same rule as the server export.
    const formula = /^[\t\r]|^[ \t]*[=+@]/.test(text) || (/^[ \t]*-/.test(text) && !/^\s*-\d+(\.\d+)?\s*$/.test(text));
    const raw = formula ? `'${text}` : text;
    if (/[",\r\n]/.test(raw)) {
        return `"${raw.replace(/"/g, '""')}"`;
    }
    return raw;
}

function toCsv(rows: Array<Array<string | number | null | undefined>>): string {
    return rows.map((row) => row.map(csvCell).join(',')).join('\r\n');
}

export function buildReportCsv(params: {
    tab: FinancialReportTab;
    trialBalance?: TrialBalanceReport;
    profitLoss?: ProfitLossReport;
    balanceSheet?: BalanceSheetReport;
    generalLedger?: GeneralLedgerReport;
    cashFlow?: CashFlowReport;
}): string {
    const { tab, trialBalance, profitLoss, balanceSheet, generalLedger, cashFlow } = params;

    if (tab === 'trial-balance' && trialBalance) {
        return toCsv([
            ['Code', 'Account', 'Type', 'Debit', 'Credit', 'Net Balance'],
            ...trialBalance.rows.map((r) => [r.code, r.name, r.account_type, r.debit, r.credit, r.net_balance]),
            ['', 'TOTAL', '', trialBalance.total_debit, trialBalance.total_credit, ''],
        ]);
    }

    if (tab === 'profit-loss' && profitLoss) {
        return toCsv([
            ['Section', 'Code', 'Account', 'Amount'],
            ...profitLoss.revenue.map((r) => ['Revenue', r.code, r.name, r.amount]),
            ['Total Revenue', '', '', profitLoss.total_revenue],
            ...profitLoss.cost_of_goods_sold.map((r) => ['Cost of Goods Sold', r.code, r.name, r.amount]),
            ['Total COGS', '', '', profitLoss.total_cogs],
            ['Gross Profit', '', '', profitLoss.gross_profit],
            ...profitLoss.operating_expenses.map((r) => ['Operating Expenses', r.code, r.name, r.amount]),
            ['Total Operating Expenses', '', '', profitLoss.total_operating_expenses],
            ...(profitLoss.other_income_expense ?? []).map((r) => [
                'Other Income / (Expense)',
                r.code,
                r.name,
                r.amount,
            ]),
            ['Total Other Income / (Expense)', '', '', profitLoss.total_other ?? '0'],
            ['Net Income', '', '', profitLoss.net_income],
        ]);
    }

    if (tab === 'balance-sheet' && balanceSheet) {
        const rows: Array<Array<string>> = [
            ['Section', 'Code', 'Account', 'Balance'],
            ...balanceSheet.assets.map((r) => ['Assets', r.code, r.name, r.amount]),
            ['Total Assets', '', '', balanceSheet.total_assets],
            ...balanceSheet.liabilities.map((r) => ['Liabilities', r.code, r.name, r.amount]),
            ['Total Liabilities', '', '', balanceSheet.total_liabilities],
            ...balanceSheet.equity.map((r) => ['Equity', r.code, r.name, r.amount]),
        ];
        if (balanceSheet.retained_earnings !== undefined) {
            rows.push(['Equity', '', 'Retained earnings, earlier years', balanceSheet.retained_earnings]);
        }
        if (balanceSheet.current_period_net_income !== undefined) {
            rows.push([
                'Equity',
                '',
                `Net income for ${balanceSheet.year_label}`,
                balanceSheet.current_period_net_income,
            ]);
        }
        rows.push(['Total Equity', '', '', balanceSheet.total_equity]);
        rows.push(['Total Liabilities & Equity', '', '', balanceSheet.total_liabilities_and_equity]);
        return toCsv(rows);
    }

    if (tab === 'general-ledger' && generalLedger) {
        const rows: Array<Array<string>> = [
            ['Account Code', 'Account Name', 'Date', 'Entry #', 'Description', 'Debit', 'Credit', 'Running Balance'],
        ];
        for (const acc of generalLedger.accounts) {
            rows.push([acc.code, acc.name, '', 'OPENING', 'Opening Balance', '', '', acc.opening_balance]);
            for (const entry of acc.entries) {
                rows.push([
                    acc.code,
                    acc.name,
                    entry.entry_date,
                    entry.entry_number,
                    entry.description,
                    entry.debit,
                    entry.credit,
                    entry.running_balance,
                ]);
            }
            rows.push([acc.code, acc.name, '', 'CLOSING', 'Closing Balance', '', '', acc.closing_balance]);
        }
        return toCsv(rows);
    }

    if (tab === 'cash-flow' && cashFlow) {
        return toCsv([
            ['Section', 'Line Item', 'Amount'],
            ...cashFlow.operating.items.map((i) => [cashFlow.operating.label, i.label, i.amount]),
            ['Net Cash from Operating Activities', '', cashFlow.operating.total],
            ...cashFlow.investing.items.map((i) => [cashFlow.investing.label, i.label, i.amount]),
            ['Net Cash from Investing Activities', '', cashFlow.investing.total],
            ...cashFlow.financing.items.map((i) => [cashFlow.financing.label, i.label, i.amount]),
            ['Net Cash from Financing Activities', '', cashFlow.financing.total],
            ['Net Change in Cash', '', cashFlow.net_change_in_cash],
            ['Beginning Cash Balance', '', cashFlow.beginning_cash],
            ['Ending Cash Balance', '', cashFlow.ending_cash],
        ]);
    }

    return '';
}

interface Period {
    from: string;
    to: string;
}

/**
 * The CSV itself does not say its period, so its name has the period of the loaded report, not the selected one.
 * There is no file while the selected start date is after the end date.
 */
export function reportCsvFilename(
    slug: string,
    tab: FinancialReportTab,
    { loaded, selected }: { loaded: Period; selected: Period },
): string | null {
    if (selected.from && selected.to && selected.from > selected.to) return null;
    return `${slug}-${tab}-${loaded.from}-to-${loaded.to}.csv`;
}

export function downloadCsv(filename: string, csvContent: string): void {
    if (typeof window === 'undefined' || !csvContent) return;
    // Without this mark, Excel reads the UTF-8 text in the encoding of the computer.
    const blob = new Blob(['\uFEFF', csvContent], { type: 'text/csv;charset=utf-8;' });
    const url = URL.createObjectURL(blob);
    const link = document.createElement('a');
    link.href = url;
    link.download = filename;
    document.body.appendChild(link);
    link.click();
    document.body.removeChild(link);
    URL.revokeObjectURL(url);
}
