import { describe, expect, it } from 'vitest';
import { runnableOperations } from './activity';
import { formatOperationHint, operationDraft, parseOperations, type TmpOperation } from './operations';

const sampleOp: TmpOperation = {
    id: 'ledger.account_activity',
    label: 'Account activity',
    slash: '/activity',
    description: 'Summarize inflows and outflows.',
    surface: 'service',
    intent: ['total transactions'],
    parameters: [
        { name: 'account', description: 'Account', kind: 'account', required: true, resolver: 'books:accounts' },
    ],
    controls: { account: { control: 'search', min: 1, max: 1, repeatable: false } },
    effect: 'read_only',
    risk: 'low',
    approval: 'not_required',
    metric_version: 1,
    requires_approval: false,
    preview_only: true,
    verified: false,
    enabled: false,
    evidence: [],
};
const earnings = { ...sampleOp, id: 'reports.profit_and_loss', slash: '/earnings' };
const operations = [sampleOp, earnings];

describe('TMP operations client helpers', () => {
    it('requires separate v2 evidence for runnable low-risk operations', () => {
        const pilot = {
            id: sampleOp.id,
            metric_version: 1,
            effect: 'read_only',
            evidence: ['parity_test'],
            pilot: true,
        };
        const project = (o: unknown) => runnableOperations({ version: 2, operations: [o] }, operations);
        expect(project(pilot)).toEqual([sampleOp.id]);
        expect(project({ ...pilot, pilot: false })).toEqual([]);
        expect(project({ ...pilot, evidence: [] })).toEqual([]);
        expect(project({ ...pilot, id: earnings.id })).toEqual([]);
        expect(project({ ...pilot, effect: 'draft_write' })).toEqual([]);
        expect(project({ ...pilot, metric_version: 2 })).toEqual([]);
    });
    it('only accepts an unambiguous, explicitly preview-only catalog', () => {
        expect(parseOperations(null)).toEqual([]);
        expect(parseOperations({ version: 2, operations: [sampleOp] })).toEqual([]);
        expect(parseOperations({ version: 1, operations })).toEqual(operations);
        for (const invalid of [
            { id: '' },
            { label: ' ' },
            { description: '' },
            { slash: '/' },
            { slash: '/activity extra' },
            { preview_only: false },
            { enabled: true },
            { verified: true },
            { evidence: ['parity_test'] },
            { risk: 'invalid' },
            { risk: 'high' },
            { approval: 'required' },
            { requires_approval: undefined },
            { effect: 'staged_write' },
            { intent: [] },
            { metric_version: 0 },
            { parameters: [null] },
            { controls: {} },
            { controls: { account: { control: 'search', min: 2, max: 1, repeatable: false } } },
            { parameters: [{ ...sampleOp.parameters[0], resolver: 'books:periods' }] },
            { parameters: [{ name: 'status', description: 'Filter', kind: 'enum', required: true }] },
            { id: earnings.id },
            { slash: earnings.slash },
        ]) {
            expect(parseOperations({ version: 1, operations: [{ ...sampleOp, ...invalid }, earnings] })).toEqual([]);
        }
    });

    it('shows the server approval decision, including high-risk recommended reads', () => {
        const high = { ...sampleOp, risk: 'high', approval: 'recommended', requires_approval: true };
        const [parsed] = parseOperations({ version: 1, operations: [high] });
        expect(formatOperationHint(parsed)).toBe('/activity · Preview only · Approval required');
        expect(formatOperationHint(sampleOp)).toBe('/activity · Preview only');
        expect(formatOperationHint({ ...sampleOp, requires_approval: true })).toContain('Approval required');
    });

    it('replaces just a known command and preserves arguments, multiline text and unknown prefixes', () => {
        const select = (draft: string) => operationDraft(sampleOp, draft, operations);
        expect(select('')).toBe('/activity ');
        expect(select('/earnings')).toBe('/activity ');
        expect(select('/earnings Cash in Bank December')).toBe('/activity Cash in Bank December');
        expect(select('/activity  Cash\nDecember ')).toBe('/activity  Cash\nDecember ');
        expect(select('Cash in Bank December')).toBe('/activity Cash in Bank December');
        expect(select('/earnings2025 notes')).toBe('/activity /earnings2025 notes');
    });
});
