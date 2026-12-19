import { afterEach, describe, expect, it, vi } from 'vitest';
import {
    approveReconciliationMatch,
    approveReconciliationUnmatch,
    extractErrorMessage,
    previewReconciliationMatch,
    previewReconciliationUnmatch,
    reconciliationMatchPreviewSchema,
    reconciliationMatchReceiptSchema,
    reconciliationUnmatchPreviewSchema,
} from './reconciliationMatchApproval';

const samplePreview = {
    kind: 'reconciliation_match_preview' as const,
    operation: 'reconciliation.confirm_match' as const,
    mode: 'preview_only',
    writes_enabled: true,
    execution_status: 'awaiting_approval',
    reconciliation_id: 'rec-1',
    statement_end_date: '2026-12-31',
    currency: 'PHP',
    statement_line: {
        statement_line_id: 'sl-1',
        transaction_date: '2026-12-10',
        description: 'Client receipt',
        reference: 'REF-001',
        amount: '1500.00',
    },
    journal_lines: [
        {
            journal_line_id: 'jl-1',
            journal_header_id: 'jh-1',
            entry_number: 'JE-0001',
            entry_date: '2026-12-10',
            description: 'Client receipt',
            memo: null,
            signed_impact: '1500.00',
            matched_amount: '1500.00',
            href: '/w/manila/transactions/jh-1',
        },
    ],
    matched_total: '1500.00',
    cleared_balance_before: '10000.00',
    cleared_balance_after: '11500.00',
    difference_before: '1500.00',
    difference_after: '0.00',
    reconciliation_href: '/w/manila/reconciliations/rec-1',
    reversibility: {
        kind: 'unmatch_with_fresh_approval',
        requires_fresh_approval: true,
        summary: 'Unmatching requires a fresh preview and approval while the reconciliation is in progress.',
    },
    binding_hash: 'a'.repeat(64),
    review: {
        review_id: 'rev-1',
        nonce: 'nonce-123',
        expires_at: '2026-12-19T05:00:00Z',
    },
};

const sampleReceipt = {
    kind: 'reconciliation_match_receipt' as const,
    operation: 'reconciliation.confirm_match',
    status: 'matched',
    receipt_id: 'rcpt-1',
    review_id: 'rev-1',
    reconciliation_id: 'rec-1',
    statement_line_id: 'sl-1',
    journal_line_ids: ['jl-1'],
    match_ids: ['m-1'],
    currency: 'PHP',
    difference_before: '1500.00',
    difference_after: '0.00',
    replayed: false,
    can_unmatch: true,
    href: '/w/manila/reconciliations/rec-1',
};

const sampleUnmatchPreview = {
    kind: 'reconciliation_unmatch_preview' as const,
    operation: 'reconciliation.unmatch' as const,
    execution_status: 'awaiting_approval',
    original_receipt_id: 'rcpt-1',
    reconciliation_id: 'rec-1',
    statement_line_id: 'sl-1',
    journal_line_ids: ['jl-1'],
    match_ids: ['m-1'],
    currency: 'PHP',
    difference_before: '0.00',
    difference_after: '1500.00',
    binding_hash: 'b'.repeat(64),
    review: {
        review_id: 'rev-2',
        nonce: 'nonce-456',
        expires_at: '2026-12-19T05:05:00Z',
    },
    href: '/w/manila/reconciliations/rec-1',
};

afterEach(() => {
    vi.restoreAllMocks();
});

describe('reconciliationMatchApproval', () => {
    it('parses preview, receipt, and unmatch preview payloads', () => {
        expect(reconciliationMatchPreviewSchema.parse(samplePreview).difference_after).toBe('0.00');
        const previewOnly = { ...samplePreview, writes_enabled: false, review: undefined };
        expect(reconciliationMatchPreviewSchema.parse(previewOnly).review).toBeUndefined();
        expect(reconciliationMatchReceiptSchema.parse(sampleReceipt).can_unmatch).toBe(true);
        expect(reconciliationUnmatchPreviewSchema.parse(sampleUnmatchPreview).original_receipt_id).toBe('rcpt-1');
    });

    it('extracts JSON or plain error messages and ignores HTML error pages', () => {
        expect(extractErrorMessage('{"message":"Preview is stale"}', 'fallback')).toBe('Preview is stale');
        expect(extractErrorMessage('{"error":"Forbidden"}', 'fallback')).toBe('Forbidden');
        expect(extractErrorMessage('Statement line already matched', 'fallback')).toBe(
            'Statement line already matched',
        );
        expect(extractErrorMessage('<html>500</html>', 'fallback')).toBe('fallback');
        expect(extractErrorMessage('   ', 'fallback')).toBe('fallback');
    });

    it('calls the four P7 routes with expected paths and payloads', async () => {
        const fetchMock = vi
            .fn()
            .mockResolvedValueOnce(new Response(JSON.stringify(samplePreview), { status: 200 }))
            .mockResolvedValueOnce(new Response(JSON.stringify(sampleReceipt), { status: 200 }))
            .mockResolvedValueOnce(new Response(JSON.stringify(sampleUnmatchPreview), { status: 200 }))
            .mockResolvedValueOnce(
                new Response(
                    JSON.stringify({
                        ...sampleReceipt,
                        operation: 'reconciliation.unmatch',
                        status: 'unmatched',
                        can_unmatch: false,
                    }),
                    { status: 200 },
                ),
            );
        vi.stubGlobal('fetch', fetchMock);

        const p1 = await previewReconciliationMatch('manila', {
            reconciliation_id: 'rec-1',
            statement_line_id: 'sl-1',
            journal_line_ids: ['jl-1'],
        });
        expect(p1.preview?.binding_hash).toBe(samplePreview.binding_hash);
        expect(fetchMock).toHaveBeenNthCalledWith(
            1,
            '/w/manila/assistant/reconciliation-match-preview',
            expect.objectContaining({ method: 'POST' }),
        );

        const r1 = await approveReconciliationMatch('manila', 'rev-1', 'nonce-123');
        expect(r1.receipt?.status).toBe('matched');
        expect(fetchMock).toHaveBeenNthCalledWith(
            2,
            '/w/manila/assistant/reconciliation-match-preview/rev-1/approve',
            expect.objectContaining({
                method: 'POST',
                body: JSON.stringify({ nonce: 'nonce-123' }),
            }),
        );

        const p2 = await previewReconciliationUnmatch('manila', 'rcpt-1');
        expect(p2.preview?.review?.review_id).toBe('rev-2');
        expect(fetchMock).toHaveBeenNthCalledWith(
            3,
            '/w/manila/assistant/reconciliation-match-receipts/rcpt-1/unmatch-preview',
            expect.objectContaining({ method: 'POST' }),
        );

        const r2 = await approveReconciliationUnmatch('manila', 'rev-2', 'nonce-456');
        expect(r2.receipt?.status).toBe('unmatched');
        expect(fetchMock).toHaveBeenNthCalledWith(
            4,
            '/w/manila/assistant/reconciliation-unmatch/rev-2/approve',
            expect.objectContaining({
                method: 'POST',
                body: JSON.stringify({ nonce: 'nonce-456' }),
            }),
        );
    });

    it('surfaces 403 and 409 error responses cleanly', async () => {
        const fetchMock = vi
            .fn()
            .mockResolvedValueOnce(new Response('{"message":"Kill switch disabled"}', { status: 403 }))
            .mockResolvedValueOnce(new Response('{"message":"Match preview is stale"}', { status: 409 }));
        vi.stubGlobal('fetch', fetchMock);

        const forbidden = await approveReconciliationMatch('manila', 'rev-1', 'nonce-123');
        expect(forbidden.error).toBe('Kill switch disabled');

        const stale = await approveReconciliationUnmatch('manila', 'rev-2', 'nonce-456');
        expect(stale.error).toBe('Match preview is stale');
    });
});
