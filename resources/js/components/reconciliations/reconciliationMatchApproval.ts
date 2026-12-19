import { z } from 'zod';
import { getJsonHeaders } from '@/lib/csrf';
import { workspacePath } from '@/types/books';

const reviewSchema = z.object({
    review_id: z.string().min(1),
    nonce: z.string().min(1),
    expires_at: z.string().min(1),
});

const reversibilitySchema = z.object({
    kind: z.string().min(1),
    requires_fresh_approval: z.boolean(),
    summary: z.string().min(1),
});

export const reconciliationStatementLinePreviewSchema = z.object({
    statement_line_id: z.string().min(1),
    transaction_date: z.string().min(1),
    description: z.string(),
    reference: z.string().nullable(),
    amount: z.string().min(1),
});

export const reconciliationJournalLinePreviewSchema = z.object({
    journal_line_id: z.string().min(1),
    journal_header_id: z.string().min(1),
    entry_number: z.string().min(1),
    entry_date: z.string().min(1),
    description: z.string(),
    memo: z.string().nullable(),
    signed_impact: z.string().min(1),
    matched_amount: z.string().min(1),
    href: z.string().min(1),
});

export const reconciliationMatchPreviewSchema = z.object({
    kind: z.literal('reconciliation_match_preview'),
    operation: z.literal('reconciliation.confirm_match'),
    mode: z.string().min(1),
    writes_enabled: z.boolean(),
    execution_status: z.string().min(1),
    reconciliation_id: z.string().min(1),
    statement_end_date: z.string().min(1),
    currency: z.string().min(1),
    statement_line: reconciliationStatementLinePreviewSchema,
    journal_lines: z.array(reconciliationJournalLinePreviewSchema).min(1),
    matched_total: z.string().min(1),
    cleared_balance_before: z.string().min(1),
    cleared_balance_after: z.string().min(1),
    difference_before: z.string().min(1),
    difference_after: z.string().min(1),
    reconciliation_href: z.string().min(1),
    reversibility: reversibilitySchema,
    binding_hash: z.string().min(1),
    review: reviewSchema.optional(),
});

export const reconciliationMatchReceiptSchema = z.object({
    kind: z.literal('reconciliation_match_receipt'),
    operation: z.string().min(1),
    status: z.string().min(1),
    receipt_id: z.string().min(1),
    review_id: z.string().min(1),
    reconciliation_id: z.string().min(1),
    statement_line_id: z.string().min(1),
    journal_line_ids: z.array(z.string().min(1)),
    match_ids: z.array(z.string().min(1)),
    currency: z.string().min(1),
    difference_before: z.string().min(1),
    difference_after: z.string().min(1),
    replayed: z.boolean(),
    can_unmatch: z.boolean(),
    href: z.string().min(1),
});

export const reconciliationUnmatchPreviewSchema = z.object({
    kind: z.literal('reconciliation_unmatch_preview'),
    operation: z.literal('reconciliation.unmatch'),
    execution_status: z.string().min(1),
    original_receipt_id: z.string().min(1),
    reconciliation_id: z.string().min(1),
    statement_line_id: z.string().min(1),
    journal_line_ids: z.array(z.string().min(1)),
    match_ids: z.array(z.string().min(1)),
    currency: z.string().min(1),
    difference_before: z.string().min(1),
    difference_after: z.string().min(1),
    binding_hash: z.string().min(1),
    review: reviewSchema.optional(),
    href: z.string().min(1),
});

export type ReconciliationMatchPreview = z.infer<typeof reconciliationMatchPreviewSchema>;
export type ReconciliationMatchReceipt = z.infer<typeof reconciliationMatchReceiptSchema>;
export type ReconciliationUnmatchPreview = z.infer<typeof reconciliationUnmatchPreviewSchema>;

export interface ReconciliationMatchPreviewPayload {
    reconciliation_id: string;
    statement_line_id: string;
    journal_line_ids: string[];
}

export function extractErrorMessage(raw: string, fallback: string): string {
    const trimmed = raw.trim();
    if (!trimmed) return fallback;
    try {
        const parsed = JSON.parse(trimmed) as { message?: unknown; error?: unknown };
        if (typeof parsed.message === 'string' && parsed.message.trim()) return parsed.message.trim();
        if (typeof parsed.error === 'string' && parsed.error.trim()) return parsed.error.trim();
    } catch {
        // Plain-text response body
    }
    if (trimmed.startsWith('<')) return fallback;
    return trimmed;
}

export async function previewReconciliationMatch(
    slug: string,
    payload: ReconciliationMatchPreviewPayload,
    signal?: AbortSignal,
): Promise<{ preview?: ReconciliationMatchPreview; error?: string }> {
    const response = await fetch(workspacePath(slug, '/assistant/reconciliation-match-preview'), {
        method: 'POST',
        signal,
        headers: getJsonHeaders(),
        cache: 'no-store',
        body: JSON.stringify(payload),
    });
    if (!response.ok) {
        const raw = await response.text().catch(() => '');
        if (response.status === 403) {
            return { error: extractErrorMessage(raw, 'You are not permitted to preview reconciliation matches.') };
        }
        if (response.status === 404) {
            return { error: extractErrorMessage(raw, 'Reconciliation or statement line was not found.') };
        }
        if (response.status === 422 || response.status === 409) {
            return { error: extractErrorMessage(raw, 'Match preview failed validation.') };
        }
        return { error: extractErrorMessage(raw, 'Books could not validate this reconciliation match preview.') };
    }
    const parsed = reconciliationMatchPreviewSchema.safeParse(await response.json());
    if (!parsed.success) {
        return { error: 'Books returned an unexpected reconciliation match preview response.' };
    }
    return { preview: parsed.data };
}

export async function approveReconciliationMatch(
    slug: string,
    reviewId: string,
    nonce: string,
    signal?: AbortSignal,
): Promise<{ receipt?: ReconciliationMatchReceipt; error?: string }> {
    const response = await fetch(workspacePath(slug, `/assistant/reconciliation-match-preview/${reviewId}/approve`), {
        method: 'POST',
        signal,
        headers: getJsonHeaders(),
        cache: 'no-store',
        body: JSON.stringify({ nonce }),
    });
    if (!response.ok) {
        const raw = await response.text().catch(() => '');
        if (response.status === 403) {
            return {
                error: extractErrorMessage(raw, 'Assistant reconciliation writes are disabled or unauthorized.'),
            };
        }
        if (response.status === 409) {
            return {
                error: extractErrorMessage(raw, 'Preview is stale or already consumed. Request a fresh preview.'),
            };
        }
        return { error: extractErrorMessage(raw, 'Books could not confirm this reconciliation match.') };
    }
    const parsed = reconciliationMatchReceiptSchema.safeParse(await response.json());
    if (!parsed.success) {
        return { error: 'Books returned an unexpected reconciliation match receipt response.' };
    }
    return { receipt: parsed.data };
}

export async function previewReconciliationUnmatch(
    slug: string,
    receiptId: string,
    signal?: AbortSignal,
): Promise<{ preview?: ReconciliationUnmatchPreview; error?: string }> {
    const response = await fetch(
        workspacePath(slug, `/assistant/reconciliation-match-receipts/${receiptId}/unmatch-preview`),
        {
            method: 'POST',
            signal,
            headers: getJsonHeaders(),
            cache: 'no-store',
        },
    );
    if (!response.ok) {
        const raw = await response.text().catch(() => '');
        if (response.status === 403) {
            return { error: extractErrorMessage(raw, 'Assistant reconciliation writes are disabled or unauthorized.') };
        }
        if (response.status === 409) {
            return {
                error: extractErrorMessage(raw, 'Match can no longer be unmatched via assistant preview.'),
            };
        }
        return { error: extractErrorMessage(raw, 'Books could not prepare an unmatch preview.') };
    }
    const parsed = reconciliationUnmatchPreviewSchema.safeParse(await response.json());
    if (!parsed.success) {
        return { error: 'Books returned an unexpected unmatch preview response.' };
    }
    return { preview: parsed.data };
}

export async function approveReconciliationUnmatch(
    slug: string,
    reviewId: string,
    nonce: string,
    signal?: AbortSignal,
): Promise<{ receipt?: ReconciliationMatchReceipt; error?: string }> {
    const response = await fetch(workspacePath(slug, `/assistant/reconciliation-unmatch/${reviewId}/approve`), {
        method: 'POST',
        signal,
        headers: getJsonHeaders(),
        cache: 'no-store',
        body: JSON.stringify({ nonce }),
    });
    if (!response.ok) {
        const raw = await response.text().catch(() => '');
        if (response.status === 403) {
            return { error: extractErrorMessage(raw, 'Assistant reconciliation writes are disabled or unauthorized.') };
        }
        if (response.status === 409) {
            return {
                error: extractErrorMessage(
                    raw,
                    'Unmatch preview is stale or already consumed. Request a fresh preview.',
                ),
            };
        }
        return { error: extractErrorMessage(raw, 'Books could not unmatch this statement line.') };
    }
    const parsed = reconciliationMatchReceiptSchema.safeParse(await response.json());
    if (!parsed.success) {
        return { error: 'Books returned an unexpected unmatch receipt response.' };
    }
    return { receipt: parsed.data };
}
