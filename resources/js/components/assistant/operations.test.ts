import { afterEach, describe, expect, it, vi } from 'vitest';
import { runnableOperations } from './activity';
import { actionState, appliedValues, editAction } from './tokens';
import { ledgerTotal } from '../transactions/assistant';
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
const released: TmpOperation = {
    ...sampleOp,
    preview_only: false,
    enabled: true,
    verified: true,
    evidence: ['parity_test', 'human_review'],
};

afterEach(() => {
    vi.restoreAllMocks();
});

describe('TMP operations client helpers', () => {
    it('checks each action independently even when repeated, including counts and stale fields', () => {
        const tag = { name: 'account', label: 'Cash', value: { id: crypto.randomUUID() } };
        const action = { operation: sampleOp.id, tags: [tag] };
        const draft = { actions: [action, action], active: 1 };
        const removed = editAction(draft, []);
        expect(removed.actions[0]).toBe(action);
        expect(removed.actions.map((a) => actionState(a, operations).valid)).toEqual([true, false]);
        expect(actionState({ ...action, tags: [tag, tag] }, operations).valid).toBe(false);
        expect(actionState({ ...action, tags: [tag, { ...tag, name: 'total' }] }, operations).valid).toBe(false);
        expect(actionState(action, []).valid).toBe(false);
    });
    it('suggests applied values and offers Ledger totals only for expressible, committed filters', () => {
        const account = { id: crypto.randomUUID(), name: 'Bank' };
        const query = { account_id: account.id, date_from: '2026-12-01', date_to: '2026-12-31' };
        const applied = { ...query, statuses: [], types: [], q: null };
        const values = appliedValues({ page: 'ledger', filter: applied });
        expect(values.account).toEqual({ id: account.id });
        expect(values.status).toBeUndefined();
        const total = ledgerTotal(applied, query, account);
        expect(total?.label).toBe('Posted total');
        expect(total?.action.tags[1].value).toEqual(values.period);
        expect(ledgerTotal({ ...applied, statuses: ['draft'] }, { ...query, statuses: 'draft' }, account)?.label).toBe(
            'Draft total',
        );
        expect(ledgerTotal({ ...applied, types: ['payment'] }, query, account)).toBeUndefined();
        expect(ledgerTotal(applied, { ...query, q: 'text' }, account)).toBeUndefined();
        expect(ledgerTotal(applied, { ...query, date_to: '2026-12-02' }, account)).toBeUndefined();
        expect(ledgerTotal(applied, query, { ...account, id: crypto.randomUUID() })).toBeUndefined();
    });
    it('requires separate v2 evidence for runnable low-risk operations', () => {
        const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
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
        expect(project({ ...pilot, id: 'reports.balance_sheet' })).toEqual([]);
        expect(project({ ...pilot, effect: 'draft_write' })).toEqual([]);
        expect(project({ ...pilot, metric_version: 2 })).toEqual([]);
        expect(warn).toHaveBeenCalledTimes(4);
    });
    it('lists and runs a released operation next to the previews', () => {
        const listed = parseOperations({ version: 1, operations: [released, earnings] });
        expect(listed).toEqual([released, earnings]);
        const release = { id: released.id, metric_version: 1, effect: 'read_only', evidence: released.evidence };
        const catalog = { version: 2, operations: [{ ...release, pilot: false }] };
        expect(runnableOperations(catalog, listed)).toEqual([released.id]);
        expect(formatOperationHint(released)).toBe('/activity · Read only');
        const write = { ...released, effect: 'draft_write' as const, requires_approval: true };
        expect(formatOperationHint(write)).toBe('/activity · Approval required');
    });
    it('keeps the other released operations when one has evidence this page does not know', () => {
        const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
        const release = { metric_version: 1, effect: 'read_only', pilot: true };
        const project = (evidence: string[]) =>
            runnableOperations(
                {
                    version: 2,
                    operations: [
                        { ...release, id: sampleOp.id, evidence },
                        { ...release, id: earnings.id, evidence: ['parity_test'] },
                    ],
                },
                operations,
            );
        expect(project(['parity_test', 'human_review', 'invariant_test'])).toEqual([sampleOp.id, earnings.id]);
        expect(warn).not.toHaveBeenCalled();
        expect(project(['parity_test', 'field_trial'])).toEqual([earnings.id]);
        expect(warn).toHaveBeenCalledExactlyOnceWith(expect.stringContaining(sampleOp.id));
    });
    it('accepts an unambiguous catalog and leaves out an entry that is neither a preview nor released', () => {
        const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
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
            { ...released, evidence: [] },
            { ...released, enabled: false },
            { ...released, verified: false },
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
            { parameters: [{ name: 'account', description: 'Minimum', kind: 'number', required: true }] },
        ]) {
            warn.mockClear();
            const entry = { ...sampleOp, ...invalid };
            expect(parseOperations({ version: 1, operations: [entry, earnings] })).toEqual([earnings]);
            expect(warn).toHaveBeenCalledExactlyOnceWith(expect.stringContaining(entry.id));
        }
        for (const repeated of [{ id: earnings.id }, { slash: earnings.slash }])
            expect(parseOperations({ version: 1, operations: [{ ...sampleOp, ...repeated }, earnings] })).toEqual([]);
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
