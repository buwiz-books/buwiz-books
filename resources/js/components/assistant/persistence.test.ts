import { describe, expect, it, vi } from 'vitest';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { hydrateSavedThread, listBackgroundRuns } from './persistence';
import { RememberCard } from './Cards';

describe('F9.4-F9.5 thread & memory persistence UI helpers', () => {
    it('hydrates saved threads with non-financial metadata and flags expired scopes', () => {
        const thread = hydrateSavedThread(7, {
            thread: {
                id: '11111111-1111-4111-8111-111111111111',
                title: 'December Cash Review',
                created_at: '2026-12-16T00:00:00Z',
                updated_at: '2026-12-16T00:05:00Z',
                expires_at: '2027-01-15T00:05:00Z',
            },
            turns: [
                {
                    id: '22222222-2222-4222-8222-222222222222',
                    invocation_id: null,
                    question: 'Cash in Bank December 2026',
                    operation: 'ledger.account_activity',
                    result_kind: 'result',
                    tokens: { fields: { account: '10200' } },
                    scope_ref: '33333333-3333-4333-8333-333333333333',
                    scope_expires_at: '2026-12-16T00:10:00Z',
                    scope_expired: true,
                    elapsed_ms: 14,
                    created_at: '2026-12-16T00:05:00Z',
                },
            ],
        });

        expect(thread.id).toBe(7);
        expect(thread.reference).toBe('11111111-1111-4111-8111-111111111111');
        expect(thread.customTitle).toBe('December Cash Review');
        expect(thread.messages).toHaveLength(1);
        expect(thread.messages[0].text).toContain('scope expired');
        expect(thread.messages[0].text).not.toContain('106,550');
    });

    it('renders the Remember this? card with Save memory and Dismiss actions', () => {
        const html = renderToStaticMarkup(
            createElement(RememberCard, {
                proposal: {
                    proposal_id: '44444444-4444-4444-8444-444444444444',
                    nonce: 'abc123',
                    key: 'reporting_period',
                    value: 'Prefer monthly PHP summaries',
                    kind: 'preference',
                    expires_in_secs: 300,
                },
                onApprove: () => {},
                onDismiss: () => {},
            }),
        );

        expect(html).toContain('Remember this?');
        expect(html).toContain('reporting_period');
        expect(html).toContain('Prefer monthly PHP summaries');
        expect(html).toContain('Save memory');
        expect(html).toContain('Dismiss');
        expect(html).toContain('never override verified Books numbers');
    });

    it('parses background runs with linked child_thread_id and step status', async () => {
        const fetchSpy = vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(
            new Response(
                JSON.stringify({
                    runs: [
                        {
                            id: '55555555-5555-4555-8555-555555555555',
                            parent_thread_id: '11111111-1111-4111-8111-111111111111',
                            parent_turn_id: null,
                            child_thread_id: '66666666-6666-4666-8666-666666666666',
                            kind: 'month_end_check',
                            title: 'Month-end check (2026-12)',
                            status: 'completed',
                            params: { year: 2026, month: 12 },
                            steps: [
                                {
                                    index: 0,
                                    label: 'Profit & Loss summary',
                                    operation: 'reports.profit_and_loss',
                                    status: 'done',
                                    elapsed_ms: 12,
                                },
                            ],
                            error: null,
                            attempt_count: 1,
                            max_attempts: 3,
                            cancel_requested_at: null,
                            started_at: '2026-12-16T00:00:00Z',
                            finished_at: '2026-12-16T00:00:01Z',
                            created_at: '2026-12-16T00:00:00Z',
                            updated_at: '2026-12-16T00:00:01Z',
                        },
                    ],
                }),
                { status: 200, headers: { 'Content-Type': 'application/json' } },
            ),
        );
        try {
            const runs = await listBackgroundRuns('manila-trading');
            expect(runs).toHaveLength(1);
            expect(runs[0].status).toBe('completed');
            expect(runs[0].child_thread_id).toBe('66666666-6666-4666-8666-666666666666');
            expect(runs[0].parent_thread_id).toBe('11111111-1111-4111-8111-111111111111');
            expect(runs[0].steps[0].status).toBe('done');
        } finally {
            fetchSpy.mockRestore();
        }
    });
});
