import { afterEach, describe, expect, it, vi } from 'vitest';
import type { JournalEntryDetail } from '@/types/books';
import {
    arePayloadLinesFunctionalBalanced,
    buildDraftUpdate,
    buildJournalPayloadLines,
    buildPayJournalLines,
    buildTransferJournalLines,
    computeJournalBalance,
    incompleteJournalLine,
    incompletePaySplit,
    normalizeDecimalString,
    reversalDate,
    type JournalDraftLine,
    type PaySplitLine,
} from './helpers';

function draftLine(overrides: Partial<JournalDraftLine> = {}): JournalDraftLine {
    return {
        key: 'jl-1',
        account_id: '',
        description: '',
        debit: '',
        credit: '',
        party_id: '',
        tax_code_id: '',
        dimension_id: '',
        ...overrides,
    };
}

function split(overrides: Partial<PaySplitLine> = {}): PaySplitLine {
    return {
        key: 'sp-1',
        account_id: '',
        description: '',
        amount: '',
        tax_code_id: '',
        dimension_id: '',
        ...overrides,
    };
}

const RENT = draftLine({ account_id: 'rent', debit: '800' });
const CASH = draftLine({ key: 'jl-2', account_id: 'cash', credit: '800' });

describe('buildDraftUpdate', () => {
    const entry: JournalEntryDetail = {
        id: 'entry-1',
        entry_number: 'JV-0001',
        entry_date: '2026-06-30',
        transaction_type: 'journal',
        status: 'draft',
        description: 'Rent',
        currency_code: 'PHP',
        party_id: 'meralco',
        total_debit: '800.00',
        total_credit: '800.00',
        line_count: 2,
        updated_at: '2026-06-30T08:00:00Z',
        lines: [],
    };
    const update = (stored: Partial<JournalEntryDetail>) =>
        buildDraftUpdate({
            entry: { ...entry, ...stored },
            entryDate: '2026-07-01',
            description: ' July rent ',
            reference: '',
            lines: [RENT, CASH],
            functionalCurrency: 'PHP',
        });

    it('sends the edited fields together with the stored party and the time of the draft', () => {
        expect(update({})).toMatchObject({
            expected_updated_at: '2026-06-30T08:00:00Z',
            entry_date: '2026-07-01',
            description: 'July rent',
            reference: null,
            party_id: 'meralco',
            lines: [{ debit: '800.00' }, { credit: '800.00' }],
        });
        expect(update({ party_id: undefined }).party_id).toBeNull();
    });

    it('names the stored line of each line, also after a line was removed, copied or added', () => {
        const rent = { ...RENT, line_id: 'line-2', debit: '400' };
        const lines = [rent, { ...rent, key: 'copy' }, { ...RENT, key: 'new' }, { ...CASH, line_id: 'line-3' }];

        expect(
            buildJournalPayloadLines({
                lines,
                entryCurrency: 'PHP',
                functionalCurrency: 'PHP',
                exchangeRate: '1',
            }).map((line) => line.id),
        ).toEqual(['line-2', 'line-2', undefined, 'line-3']);
    });
});

describe('incomplete lines', () => {
    const complete = split({ account_id: 'rent', amount: '100' });

    it('names the split that would not be saved', () => {
        const cases: Array<[Partial<PaySplitLine>, string | null]> = [
            [{ amount: '50' }, 'Split 3 has no category. Complete the split or remove it.'],
            [{ account_id: 'rent' }, 'Split 3 has no amount. Complete the split or remove it.'],
            [{ account_id: 'rent', amount: '0.00' }, 'Split 3 has no amount. Complete the split or remove it.'],
            [{ dimension_id: 'cebu' }, 'Split 3 has no category. Complete the split or remove it.'],
            [{ account_id: 'rent', amount: '12,50' }, 'Split 3: Enter a positive number, such as 1,000.50.'],
            [{}, null],
        ];
        for (const [last, expected] of cases) {
            expect(incompletePaySplit([complete, complete, split(last)], 'PHP')).toBe(expected);
        }
    });

    it('names the journal line that would not be saved', () => {
        const cases: Array<[Partial<JournalDraftLine>, string | null]> = [
            [{ debit: '50' }, 'Line 2 has no account. Complete the line or remove it.'],
            [{ party_id: 'meralco' }, 'Line 2 has no account. Complete the line or remove it.'],
            [{ account_id: 'rent', credit: '-500' }, 'Line 2: Enter a positive number, such as 1,000.50.'],
            [{ account_id: 'rent' }, 'Line 2 needs either a debit or a credit. Complete the line or remove it.'],
            [
                { account_id: 'rent', debit: '50', credit: '50' },
                'Line 2 needs either a debit or a credit. Complete the line or remove it.',
            ],
            [{}, null],
        ];
        for (const [second, expected] of cases) {
            expect(incompleteJournalLine([RENT, draftLine(second), CASH], 'PHP')).toBe(expected);
        }
    });
});

describe('typed amounts', () => {
    it('are cleaned only when they are one clear number', () => {
        expect(['1,000.50', '12.', '-.5', '', '12,50'].map(normalizeDecimalString)).toEqual([
            '1000.50',
            '12',
            '-0.5',
            '0',
            '12,50',
        ]);
    });

    it('keep an entry from being balanced while one of them is not a number', () => {
        expect(computeJournalBalance([RENT, CASH], 'PHP').isBalanced).toBe(true);
        expect(computeJournalBalance([RENT, CASH, draftLine({ debit: '12,50' })], 'PHP').isBalanced).toBe(false);
    });
});

describe('computeJournalBalance', () => {
    it('adds both sides and tells how far they are apart', () => {
        const lines = [RENT, draftLine({ account_id: 'power', debit: '0.10' }), CASH];

        expect(computeJournalBalance(lines, 'PHP')).toMatchObject({
            totalDebit: '800.10',
            totalCredit: '800.00',
            difference: '0.10',
            differenceMinor: 10n,
            validLineCount: 3,
            isBalanced: false,
        });
    });

    it('is not balanced with a line that cannot be saved', () => {
        for (const line of [{ debit: '0.004' }, { account_id: 'rent', debit: '5', credit: '5' }]) {
            const balance = computeJournalBalance([RENT, CASH, draftLine(line)], 'PHP');

            expect(balance).toMatchObject({ hasIncompleteLine: true, isBalanced: false });
        }
    });
});

describe('the lines that are sent', () => {
    const dollars = { currency: 'USD', functionalCurrency: 'PHP', exchangeRate: '56.25' };
    const amounts = (lines: ReturnType<typeof buildJournalPayloadLines>) =>
        lines.map((line) => [line.account_id, line.debit, line.credit, line.foreign_debit, line.foreign_credit]);

    it('of a journal are the complete ones, in the currency of the books', () => {
        const lines = buildJournalPayloadLines({
            lines: [
                draftLine({ account_id: 'rent', debit: '100.50' }),
                draftLine({ account_id: 'power' }),
                draftLine({ debit: '5' }),
                draftLine({
                    account_id: 'cash',
                    credit: '100.50',
                    foreign_credit: '100.50000000',
                    original_credit: '5653.12',
                }),
            ],
            entryCurrency: 'USD',
            functionalCurrency: 'PHP',
            exchangeRate: '56.25',
        });

        expect(amounts(lines)).toEqual([
            ['rent', '5653.13', '0.00', '100.50', '0.00'],
            ['cash', '0.00', '5653.12', '0.00', '100.50'],
        ]);
        expect(lines.map((line) => [line.line_number, line.exchange_rate])).toEqual([
            [1, '56.25'],
            [2, '56.25'],
        ]);
        expect(arePayloadLinesFunctionalBalanced(lines, 'PHP')).toBe(false);
    });

    it('of a payment are the complete splits against the bank, which gets their exact sum', () => {
        const splits = [
            split({ account_id: 'rent', amount: '10.01' }),
            split({ amount: '5' }),
            split({ account_id: 'rent', amount: '0' }),
            split({ account_id: 'power', amount: '10.01' }),
        ];
        const pay = { bankAccountId: 'bank', partyId: 'meralco', description: 'June', splits };
        const paidOut = buildPayJournalLines({ ...pay, ...dollars, mode: 'pay_out' });
        const paidIn = buildPayJournalLines({
            ...pay,
            mode: 'pay_in',
            currency: 'PHP',
            functionalCurrency: 'PHP',
            exchangeRate: '1',
        });

        expect(amounts(paidOut)).toEqual([
            ['bank', '0.00', '1126.12', '0.00', '20.02'],
            ['rent', '563.06', '0.00', '10.01', '0.00'],
            ['power', '563.06', '0.00', '10.01', '0.00'],
        ]);
        expect(amounts(paidIn)).toEqual([
            ['bank', '20.02', '0.00', '0.00', '0.00'],
            ['rent', '0.00', '10.01', '0.00', '0.00'],
            ['power', '0.00', '10.01', '0.00', '0.00'],
        ]);
        expect(paidOut.every((line) => line.party_id === 'meralco')).toBe(true);
        expect(arePayloadLinesFunctionalBalanced(paidOut, 'PHP')).toBe(true);
    });

    it('of a transfer move the amount from one account to the other', () => {
        const transfer = { fromAccountId: 'bank', toAccountId: 'cash', amount: '1,000.50', description: '' };

        expect(amounts(buildTransferJournalLines({ ...transfer, ...dollars }))).toEqual([
            ['cash', '56278.13', '0.00', '1000.50', '0.00'],
            ['bank', '0.00', '56278.13', '0.00', '1000.50'],
        ]);
    });

    it('are balanced only when both sides are equal and each line has one side', () => {
        const [debit, credit] = buildTransferJournalLines({
            fromAccountId: 'bank',
            toAccountId: 'cash',
            amount: '100',
            description: '',
            currency: 'PHP',
            functionalCurrency: 'PHP',
            exchangeRate: '1',
        });

        expect(arePayloadLinesFunctionalBalanced([debit, credit], 'PHP')).toBe(true);
        expect(arePayloadLinesFunctionalBalanced([debit, { ...credit, credit: '99.99' }], 'PHP')).toBe(false);
        expect(arePayloadLinesFunctionalBalanced([debit, credit, { ...credit, credit: '0' }], 'PHP')).toBe(false);
        expect(arePayloadLinesFunctionalBalanced([debit], 'PHP')).toBe(false);
    });
});

describe('reversalDate', () => {
    afterEach(() => vi.useRealTimers());

    it('is today, or the date of an entry that is dated later', () => {
        vi.useFakeTimers({ now: new Date('2026-06-30T20:00:00Z') });

        expect(reversalDate('2026-06-15', 'Asia/Manila')).toBe('2026-07-01');
        expect(reversalDate('2026-07-31', 'Asia/Manila')).toBe('2026-07-31');
    });
});
