import { describe, expect, it } from 'vitest';
import { formatOperationHint, operationDraft, parseOperations, type TmpOperation } from './api';

const sampleOp: TmpOperation = {
    id: 'ledger.account_activity',
    label: 'Account activity',
    slash: '/activity',
    description: 'Summarize inflows and outflows.',
    surface: 'service',
    intent: ['total transactions'],
    parameters: [],
    effect: 'read_only',
    risk: 'low',
    approval: 'not_required',
    metric_version: 1,
    verified: true,
    enabled: true,
};

describe('TMP operations client helpers', () => {
    it('accepts verified enabled operations and drops drafts, disabled ops and bad envelopes', () => {
        expect(parseOperations(null)).toEqual([]);
        expect(parseOperations({ version: 2, operations: [sampleOp] })).toEqual([]);
        expect(
            parseOperations({
                version: 1,
                operations: [
                    sampleOp,
                    { ...sampleOp, id: 'ledger.draft', verified: false },
                    { ...sampleOp, id: 'ledger.disabled', enabled: false },
                    { ...sampleOp, id: 'ledger.bad_slash', slash: 'activity' },
                ],
            }),
        ).toEqual([sampleOp]);
    });

    it('formats operation hints and pre-fills slash drafts without dropping existing questions', () => {
        expect(formatOperationHint(sampleOp)).toBe('/activity · Operation');
        expect(formatOperationHint({ ...sampleOp, effect: 'staged_write', approval: 'required' })).toBe(
            '/activity · Approval required',
        );
        expect(operationDraft(sampleOp, '')).toBe('/activity ');
        expect(operationDraft(sampleOp, '/earnings')).toBe('/activity ');
        expect(operationDraft(sampleOp, 'Cash in Bank December')).toBe('/activity Cash in Bank December');
    });
});
