import { safeMoneyToMinorUnits } from '@/components/transactions/helpers';
import type { DateRange } from '@/lib/businessYear';
import { getCurrencyMeta, minorUnitsToMoney, parseDecimalInput } from '@/lib/money';
import type {
    ReconciliationDetail,
    ReconciliationLedgerLine,
    ReconciliationMatchItem,
    ReconciliationStatus,
    ReconciliationSummary,
    SmartUploadCommitResult,
    StatementLineItem,
} from '@/types/books';

export const RECON_STATUS_LABELS: Record<ReconciliationStatus, string> = {
    in_progress: 'In Progress',
    completed: 'Finalized',
    cancelled: 'Cancelled',
};

export const RECON_STATUS_STYLES: Record<ReconciliationStatus, string> = {
    in_progress: 'bg-amber-100 text-amber-800 dark:bg-amber-900/40 dark:text-amber-300',
    completed: 'bg-emerald-100 text-emerald-800 dark:bg-emerald-900/40 dark:text-emerald-300',
    cancelled: 'bg-slate-200 text-slate-600 dark:bg-slate-700 dark:text-slate-300',
};

export const EDITABLE_DECIMAL_RE = /^-?\d+(?:\.\d{1,8})?$/;

/**
 * Formats a stored decimal string for balance inputs using pure string math:
 * shows 2 decimal places by default (e.g. "686900.00000000" -> "686900.00")
 * while keeping significant digits beyond 2 decimals up to 8 (e.g. "12.34500000" -> "12.345").
 */
export function formatEditableDecimal(raw: string): string {
    const trimmed = raw.trim();
    if (!trimmed || !EDITABLE_DECIMAL_RE.test(trimmed)) return trimmed;
    const [intPart, fracPart = ''] = trimmed.split('.');
    const stripped = fracPart.replace(/0+$/, '');
    const displayFrac = stripped.length >= 2 ? stripped : stripped.padEnd(2, '0');
    return `${intPart}.${displayFrac}`;
}

/** The statement details to change. A detail that is left out keeps its value. */
export interface ReconfigureReconciliationPayload {
    statement_start_date?: string;
    statement_end_date?: string;
    beginning_balance?: string | null;
    statement_ending_balance?: string;
}

/** The edited fields that differ from `saved`. An emptied opening balance is sent as null. */
export function changedStatementDetails(
    saved: Pick<
        ReconciliationDetail,
        'statement_start_date' | 'statement_end_date' | 'opening_balance' | 'statement_ending_balance'
    >,
    edited: { startDate: string; endDate: string; openingBalance: string; endingBalance: string },
): ReconfigureReconciliationPayload {
    const opening = edited.openingBalance.trim();
    const ending = edited.endingBalance.trim();
    return {
        ...(edited.startDate !== saved.statement_start_date && { statement_start_date: edited.startDate }),
        ...(edited.endDate !== saved.statement_end_date && { statement_end_date: edited.endDate }),
        ...(opening !== formatEditableDecimal(saved.opening_balance) && { beginning_balance: opening || null }),
        ...(ending !== formatEditableDecimal(saved.statement_ending_balance) && { statement_ending_balance: ending }),
    };
}

/**
 * The reconciliation that an upload for this account and period belongs to, by the rule of the
 * server: the one with exactly this period, or else the latest that shares more than a boundary day.
 */
export function findReconciliationForPeriod(
    reconciliations: ReconciliationSummary[],
    accountId: string,
    startDate: string,
    endDate: string,
): ReconciliationSummary | null {
    const ofAccount = reconciliations.filter((r) => r.financial_account_id === accountId && r.status !== 'cancelled');
    const exact = ofAccount.find((r) => r.statement_start_date === startDate && r.statement_end_date === endDate);
    if (exact) return exact;
    return ofAccount
        .filter((r) => r.statement_start_date < endDate && r.statement_end_date > startDate)
        .reduce<ReconciliationSummary | null>(
            (latest, r) => (latest && latest.statement_end_date >= r.statement_end_date ? latest : r),
            null,
        );
}

/** Counts the finalized statements that end in the business year `from` to `to`. */
export function countFinalizedInYear(reconciliations: ReconciliationSummary[], { from, to }: DateRange): number {
    return reconciliations.filter(
        (r) => r.status === 'completed' && from <= r.statement_end_date && r.statement_end_date <= to,
    ).length;
}

/** The statement lines with a voided entry. The server does not count that entry, so the line needs another one. */
export function statementLineIdsWithVoidedEntry(matches: ReconciliationMatchItem[]): Set<string> {
    return new Set(matches.filter((m) => m.entry_status === 'void').map((m) => m.statement_line_id));
}

export function matchedStatementLineIds(matches: ReconciliationMatchItem[]): Set<string> {
    const open = statementLineIdsWithVoidedEntry(matches);
    return new Set(matches.map((m) => m.statement_line_id).filter((id) => !open.has(id)));
}

export interface ReconComputedSummary {
    bankDeposits: string;
    bankWithdrawals: string;
    ledgerDeposits: string;
    ledgerWithdrawals: string;
    clearedEndingBalance: string;
    statementEndingBalance: string;
    difference: string;
    differenceMinor: bigint;
    isBalanced: boolean;
    matchedStatementCount: number;
    matchedLedgerCount: number;
}

export function computeReconciliationSummary(params: {
    openingBalance: string;
    statementEndingBalance: string;
    statementLines: StatementLineItem[];
    ledgerLines: ReconciliationLedgerLine[];
    matches: ReconciliationMatchItem[];
    currency: string;
}): ReconComputedSummary {
    const { openingBalance, statementEndingBalance, statementLines, ledgerLines, matches, currency } = params;
    const minor = getCurrencyMeta(currency).minorUnits;

    let bankDepMinor = 0n;
    let bankWithMinor = 0n;
    for (const sl of statementLines) {
        if (sl.status === 'ignored') continue;
        const amt = safeMoneyToMinorUnits(sl.amount, minor);
        if (amt > 0n) bankDepMinor += amt;
        else if (amt < 0n) bankWithMinor += -amt;
    }

    const matchedStatementIds = matchedStatementLineIds(matches);
    const matchedLedgerIds = new Set(matches.map((m) => m.journal_line_id));

    let ledgerDepMinor = 0n;
    let ledgerWithMinor = 0n;
    let clearedNetMinor = 0n;
    for (const ll of ledgerLines) {
        if (!matchedLedgerIds.has(ll.journal_line_id)) continue;
        const amt = safeMoneyToMinorUnits(ll.signed_amount, minor);
        clearedNetMinor += amt;
        if (amt > 0n) ledgerDepMinor += amt;
        else if (amt < 0n) ledgerWithMinor += -amt;
    }

    const openingMinor = safeMoneyToMinorUnits(openingBalance, minor);
    const statementEndMinor = safeMoneyToMinorUnits(statementEndingBalance, minor);
    const clearedEndMinor = openingMinor + clearedNetMinor;
    const diffMinor = statementEndMinor - clearedEndMinor;

    return {
        bankDeposits: minorUnitsToMoney(bankDepMinor, minor),
        bankWithdrawals: minorUnitsToMoney(bankWithMinor, minor),
        ledgerDeposits: minorUnitsToMoney(ledgerDepMinor, minor),
        ledgerWithdrawals: minorUnitsToMoney(ledgerWithMinor, minor),
        clearedEndingBalance: minorUnitsToMoney(clearedEndMinor, minor),
        statementEndingBalance: minorUnitsToMoney(statementEndMinor, minor),
        difference: minorUnitsToMoney(diffMinor, minor),
        differenceMinor: diffMinor,
        isBalanced: diffMinor === 0n,
        matchedStatementCount: matchedStatementIds.size,
        matchedLedgerCount: matchedLedgerIds.size,
    };
}

export function canPairLines(
    statementLine: StatementLineItem,
    ledgerLine: ReconciliationLedgerLine,
    currency: string,
): { ok: boolean; reason?: string; matchedAmount?: string } {
    if (statementLine.status === 'ignored') {
        return { ok: false, reason: 'Cannot match an ignored statement line.' };
    }
    const minor = getCurrencyMeta(currency).minorUnits;
    const slMinor = safeMoneyToMinorUnits(statementLine.amount, minor);
    const llMinor = safeMoneyToMinorUnits(ledgerLine.signed_amount, minor);

    if (slMinor === 0n || llMinor === 0n) {
        return { ok: false, reason: 'Cannot match zero-amount lines.' };
    }
    if ((slMinor > 0n && llMinor < 0n) || (slMinor < 0n && llMinor > 0n)) {
        return { ok: false, reason: 'Cannot match opposite signs (deposit vs withdrawal).' };
    }
    const absSl = slMinor < 0n ? -slMinor : slMinor;
    const absLl = llMinor < 0n ? -llMinor : llMinor;
    const matched = absSl <= absLl ? absSl : absLl;
    return {
        ok: true,
        matchedAmount: minorUnitsToMoney(matched, minor),
    };
}

export interface ParsedStatementCsvRow {
    transaction_date: string;
    description: string;
    reference: string | null;
    amount: string;
}

export interface UnreadableStatementCsvLine {
    /** The line of the text where the row starts, counted from 1. */
    line: number;
    reason: string;
}

interface ParsedStatementCsv {
    rows: ParsedStatementCsvRow[];
    unreadable: UnreadableStatementCsvLine[];
}

const NO_ROWS: ParsedStatementCsv = { rows: [], unreadable: [] };

/** A person's way to write a number, and the plus sign that some banks put before a deposit. */
function readCsvAmount(cell: string): string | null {
    return parseDecimalInput(cell.replace(/^\+(?!\s*-)/, ''), { allowNegative: true });
}

/**
 * Quote-aware RFC-4180 CSV parser for bank statement uploads.
 * Expected headers (case-insensitive): date / transaction_date, description / memo, reference (optional), amount.
 */
export function parseStatementCsv(csvText: string): ParsedStatementCsv {
    const records: Array<{ line: number; cols: string[] }> = [];
    let currentRecord: string[] = [];
    let currentField = '';
    let inQuotes = false;
    let line = 1;
    let recordLine = 1;

    const endRecord = () => {
        currentRecord.push(currentField.trim());
        if (currentRecord.some((c) => c !== '')) records.push({ line: recordLine, cols: currentRecord });
        currentRecord = [];
        currentField = '';
        recordLine = line;
    };

    for (let i = 0; i < csvText.length; i++) {
        const ch = csvText[i];
        if (ch === '\n' || (ch === '\r' && csvText[i + 1] !== '\n')) line++;
        if (inQuotes) {
            if (ch === '"') {
                if (csvText[i + 1] === '"') {
                    currentField += '"';
                    i++;
                } else {
                    inQuotes = false;
                }
            } else {
                currentField += ch;
            }
        } else if (ch === '"') {
            inQuotes = true;
        } else if (ch === ',') {
            currentRecord.push(currentField.trim());
            currentField = '';
        } else if (ch === '\n' || (ch === '\r' && csvText[i + 1] !== '\n')) {
            endRecord();
        } else {
            currentField += ch;
        }
    }
    endRecord();

    if (records.length < 2) return NO_ROWS;
    const headers = records[0].cols.map((h) => h.toLowerCase().replace(/[^a-z0-9_]/g, ''));
    const dateIdx = headers.findIndex((h) => h === 'date' || h === 'transaction_date' || h === 'txndate');
    const descIdx = headers.findIndex((h) => h === 'description' || h === 'memo' || h === 'details');
    const refIdx = headers.findIndex((h) => h === 'reference' || h === 'ref' || h === 'checkno');
    const amtIdx = headers.findIndex((h) => h === 'amount' || h === 'netamount');

    if (dateIdx === -1 || descIdx === -1 || amtIdx === -1) return NO_ROWS;

    const rows: ParsedStatementCsvRow[] = [];
    const unreadable: UnreadableStatementCsvLine[] = [];
    for (const { line, cols } of records.slice(1)) {
        const date = cols[dateIdx] ?? '';
        const desc = cols[descIdx] ?? '';
        const amt = cols[amtIdx] ?? '';
        if (!date && !desc && !amt) continue;
        // Without quotation marks, a decimal comma cuts an amount in two.
        if (cols.slice(headers.length).some(Boolean)) {
            unreadable.push({
                line,
                reason: 'It has more columns than the first line. Put a text with a comma in quotation marks.',
            });
            continue;
        }
        const amount = readCsvAmount(amt);
        if (amount === null) {
            unreadable.push({ line, reason: `“${amt}” is not an amount. Write it like 1,000.50 or -1,000.50.` });
            continue;
        }
        rows.push({
            transaction_date: date,
            description: desc,
            reference: refIdx !== -1 && cols[refIdx] ? cols[refIdx] : null,
            amount,
        });
    }
    return { rows, unreadable };
}

/** What an upload did to the reconciliation. An open one takes only the lines that it does not have yet. */
export function uploadSummary(result: SmartUploadCommitResult): string {
    const lines = (count: number) => `${count} ${count === 1 ? 'line' : 'lines'}`;
    const parts = ['Statement uploaded'];
    if (!result.created && result.lines_added !== undefined) {
        parts.push(result.lines_added === 0 ? 'No new lines were added' : `Added ${lines(result.lines_added)}`);
    }
    if (result.matched_count > 0) parts.push(`Auto-matched ${lines(result.matched_count)}`);
    return parts.length === 1 ? 'Statement uploaded and ready for matching' : parts.join(' · ');
}

/** The reverse of `parseStatementCsv`. */
export function buildStatementCsv(rows: ParsedStatementCsvRow[]): string {
    const quote = (value: string) => (/[",\r\n]/.test(value) ? `"${value.replaceAll('"', '""')}"` : value);
    const records = rows.map((row) => [row.transaction_date, row.description, row.reference ?? '', row.amount]);
    return [['date', 'description', 'reference', 'amount'], ...records]
        .map((record) => record.map(quote).join(','))
        .join('\n');
}
