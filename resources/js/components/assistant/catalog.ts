import { z } from 'zod';
import type { DraftEditor, Snapshot } from './api';

const option = z.string().trim().min(1).max(100);
export const choice = z.strictObject({
    question: z.string().trim().min(1).max(240),
    multiple: z.boolean(),
    options: z
        .array(option)
        .min(2)
        .max(6)
        .refine((values) => new Set(values).size === values.length),
});
export const proposal = z.strictObject({
    field: z.enum(['Description', 'Reference']),
    value: z
        .string()
        .trim()
        .min(1)
        .max(120)
        .regex(/^[^\p{Cc}\p{Cf}]+$/u),
});
export const financial = z.strictObject({ index: z.int().min(0).max(11) });
const card = z.discriminatedUnion('type', [
    financial.extend({ type: z.literal('Financial') }),
    choice.extend({ type: z.literal('Choice') }),
    proposal.extend({ type: z.literal('Approval') }),
]);
export type Card = z.infer<typeof card>;

/** A card that the model did not finish is no text for the user. */
export function withoutUnfinishedCard(answer: string) {
    const start = answer.search(/^```books[ \t]*$(?![\s\S]*^```[ \t]*$)/m);
    return start === -1 ? answer : answer.slice(0, start).trimEnd();
}

export function parseReply(answer: string, context: Snapshot[], truncated = false): { text: string; card?: Card } {
    const shown = truncated ? withoutUnfinishedCard(answer) : answer;
    const match = /^```books[ \t]*\r?\n([\s\S]*?)\r?\n```[ \t]*$/m.exec(shown.trimEnd());
    if (
        !match &&
        context.length === 1 &&
        context[0].kind === 'Journal entry · account view' &&
        !answer.includes('```books')
    ) {
        return { text: answer, card: { type: 'Financial', index: 0 } };
    }
    if (!match || match[1].length > 4096 || shown.indexOf('```books', match.index + 1) !== -1) return { text: shown };
    try {
        const result = card.safeParse(JSON.parse(match[1]));
        if (!result.success) return { text: shown };
        const item = result.data;
        if (item.type === 'Financial' && !context[item.index]) return { text: shown };
        return {
            text: (shown.slice(0, match.index) + shown.slice(match.index + match[0].length)).trim(),
            card: item,
        };
    } catch {
        return { text: shown };
    }
}

export function draftApproval(
    card: Card,
    snapshots: Snapshot[],
    revisions?: (symbol | undefined)[],
    editor?: DraftEditor,
) {
    if (card.type !== 'Approval' || !editor) return;
    const { field, value } = card;
    const before = editor[field];
    if (
        before === value ||
        !snapshots.some(
            (item, index) =>
                revisions?.[index] === editor.revision &&
                item.kind === 'Draft field' &&
                item.label === field &&
                item.data.status === 'unsaved draft' &&
                item.data.value === before,
        )
    )
        return;
    return {
        title: `Change draft ${field.toLowerCase()}?`,
        detail: 'Only this unsaved transaction will change. Nothing will be posted.',
        before,
        after: value,
        run: () => editor.apply(field, value),
    };
}
