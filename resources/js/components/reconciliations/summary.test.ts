import { describe, expect, it } from 'vitest';
import type { ReconciliationLedgerLine, StatementLineItem } from '@/types/books';
import { canPairLines, computeReconciliationSummary } from './helpers';

function bankLine(id: string, amount: string, status = 'unmatched'): StatementLineItem {
    return { id, amount, status, reconciliation_id: 'rec-1', transaction_date: '2026-06-30', description: '' };
}

function ledgerLine(id: string, amount: string): ReconciliationLedgerLine {
    return {
        journal_line_id: id,
        journal_id: 'je-1',
        entry_number: 'JE-1',
        entry_date: '2026-06-30',
        description: '',
        debit: '0',
        credit: '0',
        signed_amount: amount,
    };
}

function match(statementLineId: string, ledgerLineId: string) {
    return {
        id: `${statementLineId}-${ledgerLineId}`,
        reconciliation_id: 'rec-1',
        statement_line_id: statementLineId,
        journal_line_id: ledgerLineId,
        matched_amount: '0',
    };
}

describe('computeReconciliationSummary', () => {
    const summary = (statementEndingBalance: string) =>
        computeReconciliationSummary({
            openingBalance: '1000.00000000',
            statementEndingBalance,
            statementLines: [bankLine('s1', '500.25'), bankLine('s2', '-200'), bankLine('s3', '999', 'ignored')],
            ledgerLines: [ledgerLine('l1', '500.25'), ledgerLine('l2', '-200'), ledgerLine('l3', '75')],
            matches: [match('s1', 'l1'), match('s2', 'l2')],
            currency: 'PHP',
        });

    it('adds the matched ledger lines to the opening balance', () => {
        expect(summary('1300.25')).toEqual({
            bankDeposits: '500.25',
            bankWithdrawals: '200.00',
            ledgerDeposits: '500.25',
            ledgerWithdrawals: '200.00',
            clearedEndingBalance: '1300.25',
            statementEndingBalance: '1300.25',
            difference: '0.00',
            differenceMinor: 0n,
            isBalanced: true,
            matchedStatementCount: 2,
            matchedLedgerCount: 2,
        });
    });

    it('is not balanced one centavo away from the statement', () => {
        expect(summary('1300.24')).toMatchObject({ difference: '-0.01', differenceMinor: -1n, isBalanced: false });
    });
});

describe('canPairLines', () => {
    it.each([
        [bankLine('s', '100'), '100', { ok: true, matchedAmount: '100.00' }],
        [bankLine('s', '-100'), '-60.50', { ok: true, matchedAmount: '60.50' }],
        [bankLine('s', '100'), '-100', { ok: false, reason: 'Cannot match opposite signs (deposit vs withdrawal).' }],
        [bankLine('s', '100'), '0.004', { ok: false, reason: 'Cannot match zero-amount lines.' }],
        [bankLine('s', '100', 'ignored'), '100', { ok: false, reason: 'Cannot match an ignored statement line.' }],
    ])('pairs only money that moves the same way (%#)', (statementLine, amount, expected) => {
        expect(canPairLines(statementLine, ledgerLine('l', amount), 'PHP')).toEqual(expected);
    });
});
