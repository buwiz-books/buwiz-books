import { z } from 'zod';
import { getJsonHeaders } from '@/lib/csrf';
import { workspacePath } from '@/types/books';
import { refusal } from './api';
import type { Control, Field, TmpOperation } from './operations';

export type Pair = { from: string; to: string };
export type Period =
    | { mode: 'month'; month: number; year: number }
    | { mode: 'quarter'; quarter: number; year: number }
    | { mode: 'date'; date: string }
    | { mode: 'ranges'; ranges: Pair[] };
export type AppliedView =
    | { page: 'dashboard' }
    | { page: 'category'; id: string; period: Pair; include_children: boolean; tab: string }
    | { page: 'ledger'; filter: Record<string, unknown> }
    | { page: 'accounts'; id: string | null; search: string; status: string[]; types: string[]; subtypes: string[] }
    | { page: 'financials'; report: string; period: Pair };
export type Literal = Period | { id: string } | string | boolean | AppliedView;
export interface Tag {
    name: string;
    label: string;
    value: Literal;
    ranges?: Pair[];
}
export interface GuidedAction {
    operation: string;
    tags: Tag[];
}
export interface GuidedDraft {
    actions: GuidedAction[];
    active: number;
    review?: boolean;
}

export const maxActions = 4;

export function editAction(draft: GuidedDraft, tags: Tag[]): GuidedDraft {
    const { actions, active } = draft;
    return { active, actions: actions.map((action, i) => (i === active ? { ...action, tags } : action)) };
}

export function actionState(action: GuidedAction, operations: TmpOperation[], view?: AppliedView) {
    const op = operations.find((o) => o.id === action.operation);
    const tags = action.tags.filter(
        (t) => typeof t.value !== 'object' || !('page' in t.value) || JSON.stringify(t.value) === JSON.stringify(view),
    );
    const states = op ? fieldState(op, tags) : [];
    const valid =
        !!op &&
        tags.length === action.tags.length &&
        tags.every((t) => !!op.controls[t.name]) &&
        states.every((s) => !s.invalid);
    return { op, tags, states, valid };
}

export function appliedValues(view?: AppliedView): Partial<Record<string, Literal>> {
    if (!view) return {};
    const values: Partial<Record<string, Literal>> = {};
    let period: Pair | undefined;
    if (view.page === 'ledger') {
        const { account_id, date_from, date_to, statuses } = view.filter;
        if (typeof account_id === 'string') values.account = { id: account_id };
        if (typeof date_from === 'string' && typeof date_to === 'string') period = { from: date_from, to: date_to };
        if (Array.isArray(statuses) && statuses.length === 1 && ['posted', 'draft'].includes(statuses[0]))
            values.status = statuses[0];
    } else if (view.page === 'category') {
        values.category = { id: view.id };
        values.include_children = view.include_children;
        period = view.period;
    } else if (view.page === 'financials') period = view.period;
    else if (view.page === 'accounts' && view.id) values.account = { id: view.id };
    if (period && !rangeError([period], { max_ranges: 1, max_days: 366 }))
        values.period = { mode: 'ranges', ranges: [period] };
    return values;
}

export function rank(label: string, query: string) {
    const key = label.toLowerCase(),
        q = query.trim().toLowerCase();
    return !q ? 0 : key === q ? 0 : key.startsWith(q) ? 1 : key.includes(q) ? 2 : Infinity;
}
export function fieldLabel(p: Field) {
    return p.name[0].toUpperCase() + p.name.slice(1).replaceAll('_', ' ');
}
export function pickerField(remaining: { field: Field; control: Control }[], query: string, active?: Field) {
    if (active || !query) return active;
    if (remaining.some(({ field }) => Number.isFinite(rank(fieldLabel(field), query)))) return;
    return remaining.find(({ control }) => control.control === 'search')?.field;
}
export function countInfo(c: Control, n: number) {
    return {
        invalid: n < c.min || (c.max !== null && n > c.max),
        full: c.max !== null && n >= c.max,
        counter: c.max === null ? String(n) : `${n}/${c.max}`,
    };
}
export function fieldState(op: TmpOperation, tags: Tag[]) {
    return op.parameters.map((field) => {
        const control = op.controls[field.name];
        return { field, control, ...countInfo(control, tags.filter((t) => t.name === field.name).length) };
    });
}
export function rangeError(ranges: Pair[], limits: Pick<NonNullable<Control['period']>, 'max_ranges' | 'max_days'>) {
    if (!ranges.length || ranges.length > limits.max_ranges) return `Choose 1–${limits.max_ranges} ranges`;
    let days = 0;
    for (const [i, { from, to }] of ranges.entries()) {
        if (!z.iso.date().safeParse(from).success || !z.iso.date().safeParse(to).success) return 'Fill in both dates';
        if (from > to) return 'Start must be on or before end';
        if (ranges.slice(0, i).some((r) => r.from <= to && from <= r.to)) return 'Ranges cannot overlap';
        days += (Date.parse(to) - Date.parse(from)) / 86400000 + 1;
    }
    return days > limits.max_days ? `Choose at most ${limits.max_days} days in total` : '';
}

const candidate = z.strictObject({
    value: z.uuid(),
    label: z.string().min(1),
    detail: z.string(),
    version: z.string().min(1),
});
const results = z.strictObject({ candidates: z.array(candidate).max(20) });
const resolution = z.discriminatedUnion('status', [
    z.strictObject({
        status: z.literal('resolved'),
        kind: z.string(),
        label: z.string().min(1),
        data: z.unknown(),
        provenance: z.enum(['catalog', 'workspace_record', 'workspace_calendar', 'validated_input']),
    }),
    z.strictObject({ status: z.literal('ambiguous'), candidates: z.array(candidate).min(2).max(20) }),
    z.strictObject({ status: z.enum(['not_mapped', 'denied']) }),
]);

export interface Target {
    slug: string;
    operation: string;
    field: Field;
}
async function tokenRequest(
    { slug, operation, field }: Target,
    input: { query: string } | { value: Literal },
    signal: AbortSignal,
) {
    const binding = { operation, field: field.name };
    const response = await fetch(workspacePath(slug, `/assistant/tokens${'value' in input ? '/resolve' : ''}`), {
        method: 'POST',
        signal,
        headers: getJsonHeaders(),
        cache: 'no-store',
        body: JSON.stringify({ binding, token: { kind: field.kind, ...input } }),
    });
    if (!response.ok)
        throw new Error(
            refusal(response) ??
                (response.status === 403
                    ? 'Access denied'
                    : response.status === 422
                      ? 'Invalid selection. Check the filters.'
                      : 'Lookup unavailable. Try again.'),
        );
    const payload = z
        .strictObject({
            version: z.literal(1),
            binding: z.strictObject({ operation: z.literal(operation), field: z.literal(field.name) }),
            result: z.unknown(),
        })
        .parse(await response.json());
    return payload.result;
}
export async function candidates(target: Target, query: string, signal: AbortSignal) {
    return results.parse(await tokenRequest(target, { query }, signal)).candidates;
}
export async function resolveTag(target: Target, value: Literal, signal: AbortSignal): Promise<Tag> {
    const result = resolution.parse(await tokenRequest(target, { value }, signal));
    if (result.status === 'ambiguous') throw new Error('Multiple matches. Choose a specific record.');
    if (result.status !== 'resolved')
        throw new Error(result.status === 'denied' ? 'Access denied' : 'No matching record');
    if (result.kind !== target.field.kind) throw new Error('Unexpected field. Try again.');
    let label = result.label;
    if (target.field.kind === 'period') {
        const { ranges } = z
            .object({
                ranges: z
                    .array(z.strictObject({ from: z.iso.date(), to: z.iso.date() }))
                    .min(1)
                    .max(4),
            })
            .parse(result.data);
        return { name: target.field.name, label, value, ranges };
    }
    if (target.field.kind === 'category' || target.field.kind === 'account') {
        const record = candidate.parse(result.data);
        if (typeof value !== 'object' || !('id' in value) || record.value !== value.id)
            throw new Error('Record changed. Try again.');
        label = `${record.label} · ${record.detail.split(' · ')[0]}`;
    }
    return { name: target.field.name, label, value };
}
