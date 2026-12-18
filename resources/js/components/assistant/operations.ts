import { z } from 'zod';

const text = z.string().trim().min(1);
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
    field
        .extend({ kind: z.literal('enum'), values: z.array(text).min(1) })
        .refine((p) => !p.default || p.values.includes(p.default)),
]);

const preview = z
    .object({
        id: z.string().regex(/^[a-z][a-z0-9_]*\.[a-z][a-z0-9_]*$/),
        label: text,
        slash: z.string().regex(/^\/[a-z][a-z0-9_]*$/),
        description: text,
        surface: z.enum(['sql', 'service', 'workflow', 'ui']),
        intent: z.array(text).min(1),
        parameters: z.array(parameter).refine((params) => new Set(params.map((p) => p.name)).size === params.length),
        effect: z.enum(['read_only', 'draft_write', 'staged_write', 'destructive']),
        risk: z.enum(['low', 'medium', 'high']),
        approval: z.enum(['not_required', 'recommended', 'required']),
        requires_approval: z.boolean(),
        metric_version: z.int().positive(),
        preview_only: z.literal(true),
        enabled: z.literal(false),
        verified: z.literal(false),
        evidence: z.tuple([]),
    })
    .refine(
        (op) => op.requires_approval || (op.approval !== 'required' && op.risk !== 'high' && op.effect === 'read_only'),
    );

export type TmpOperation = z.infer<typeof preview>;

const catalog = z.object({ version: z.literal(1), operations: z.array(preview) });

export function parseOperations(payload: unknown): TmpOperation[] {
    const result = catalog.safeParse(payload);
    if (!result.success) return [];
    const { operations } = result.data;
    if (new Set(operations.map((op) => op.id)).size !== operations.length) return [];
    if (new Set(operations.map((op) => op.slash)).size !== operations.length) return [];
    return operations;
}

export function formatOperationHint(op: TmpOperation): string {
    return `${op.slash} · Preview only${op.requires_approval ? ' · Approval required' : ''}`;
}

export function operationDraft(op: TmpOperation, currentDraft: string, operations: TmpOperation[]): string {
    const draft = currentDraft.trimStart();
    const [prefix] = draft.split(/\s/, 1);
    if (operations.some((entry) => entry.slash === prefix)) {
        return op.slash + (draft.slice(prefix.length) || ' ');
    }
    return `${op.slash} ${draft}`;
}
