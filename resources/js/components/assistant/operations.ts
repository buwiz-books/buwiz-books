import { z } from 'zod';

const text = z.string().trim().min(1);
export const calendarSchema = z.strictObject({ today: z.iso.date(), fiscal_start: z.int().min(1).max(12) });
export type Calendar = z.infer<typeof calendarSchema>;
const control = z.strictObject({
    control: z.enum(['search', 'period', 'choice', 'view']),
    min: z.int().nonnegative(),
    max: z.int().positive().nullable(),
    repeatable: z.boolean(),
    period: z
        .strictObject({
            modes: z.tuple([z.literal('month'), z.literal('quarter'), z.literal('date'), z.literal('ranges')]),
            max_ranges: z.int().min(1).max(4),
            max_days: z.int().min(1).max(366),
        })
        .optional(),
});
export type Control = z.infer<typeof control>;
const field = z.strictObject({
    name: z.string().regex(/^[a-z][a-z0-9_]*$/),
    description: text,
    required: z.boolean(),
    default: text.optional(),
});
const parameter = z.discriminatedUnion('kind', [
    field.extend({ kind: z.literal('account'), resolver: z.literal('books:accounts') }),
    field.extend({ kind: z.literal('category'), resolver: z.literal('books:categories') }),
    field.extend({ kind: z.literal('period'), resolver: z.literal('books:periods') }),
    field.extend({ kind: z.literal('view'), resolver: z.literal('view:current') }),
    field.extend({ kind: z.literal('boolean'), default: z.enum(['true', 'false']).optional() }),
    field.extend({ kind: z.literal('string') }),
    field
        .extend({ kind: z.literal('enum'), values: z.array(text).min(1) })
        .refine((p) => !p.default || p.values.includes(p.default)),
]);
export type Field = z.infer<typeof parameter>;
const controlsByKind = {
    account: 'search',
    category: 'search',
    period: 'period',
    view: 'view',
    boolean: 'choice',
    string: 'search',
    enum: 'choice',
};

export const evidenceKind = z.enum(['parity_test', 'human_review', 'invariant_test']);
const listedOperation = z
    .object({
        id: z.string().regex(/^[a-z][a-z0-9_]*\.[a-z][a-z0-9_]*$/),
        label: text,
        slash: z.string().regex(/^\/[a-z][a-z0-9_]*$/),
        description: text,
        surface: z.enum(['sql', 'service', 'workflow', 'ui']),
        intent: z.array(text).min(1),
        parameters: z.array(parameter).refine((params) => new Set(params.map((p) => p.name)).size === params.length),
        controls: z.record(z.string(), control),
        effect: z.enum(['read_only', 'draft_write', 'staged_write', 'destructive']),
        risk: z.enum(['low', 'medium', 'high']),
        approval: z.enum(['not_required', 'recommended', 'required']),
        requires_approval: z.boolean(),
        metric_version: z.int().positive(),
        preview_only: z.boolean(),
        enabled: z.boolean(),
        verified: z.boolean(),
        evidence: z.array(evidenceKind),
    })
    .refine((op) =>
        op.preview_only
            ? !op.enabled && !op.verified && !op.evidence.length
            : op.enabled && op.verified && op.evidence.length > 0,
    )
    .refine(
        (op) =>
            Object.keys(op.controls).length === op.parameters.length &&
            op.parameters.every((p) => {
                const c = op.controls[p.name];
                return (
                    c?.control === controlsByKind[p.kind] &&
                    Boolean(c.period) === (p.kind === 'period') &&
                    c.min > 0 === p.required &&
                    (c.max === null || c.max >= c.min) &&
                    c.repeatable === (c.max !== 1)
                );
            }),
    )
    .refine(
        (op) => op.requires_approval || (op.approval !== 'required' && op.risk !== 'high' && op.effect === 'read_only'),
    );

export type TmpOperation = z.infer<typeof listedOperation>;

/** Leaves out each entry that does not fit, so one new kind of operation never empties a list. */
export function fittingEntries<T>(entries: unknown[], schema: z.ZodType<T>): T[] {
    return entries.flatMap((entry) => {
        const parsed = schema.safeParse(entry);
        if (parsed.success) return [parsed.data];
        const named = z.object({ id: z.string() }).safeParse(entry);
        console.warn(`This page can't show the Books operation "${named.data?.id ?? 'without an id'}".`);
        return [];
    });
}

const catalog = z.object({ version: z.literal(1), operations: z.array(z.unknown()) });

export function parseOperations(payload: unknown): TmpOperation[] {
    const result = catalog.safeParse(payload);
    if (!result.success) return [];
    const operations = fittingEntries(result.data.operations, listedOperation);
    if (new Set(operations.map((op) => op.id)).size !== operations.length) return [];
    if (new Set(operations.map((op) => op.slash)).size !== operations.length) return [];
    return operations;
}

/** Whether a picker can fill in every value of this operation, without a card or a query plan. */
export function startsFromPicker(op: TmpOperation): boolean {
    return op.id !== 'codemode.query' && !op.parameters.some((p) => p.kind === 'view');
}

export function formatOperationHint(op: TmpOperation): string {
    const state = op.preview_only ? 'Preview only' : op.effect === 'read_only' && 'Read only';
    return [op.slash, state, op.requires_approval && 'Approval required'].filter(Boolean).join(' · ');
}

export function operationDraft(op: TmpOperation, currentDraft: string, operations: TmpOperation[]): string {
    const draft = currentDraft.trimStart();
    const [prefix] = draft.split(/\s/, 1);
    if (operations.some((entry) => entry.slash === prefix)) {
        return op.slash + (draft.slice(prefix.length) || ' ');
    }
    return `${op.slash} ${draft}`;
}
