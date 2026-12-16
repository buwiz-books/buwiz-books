import { exceptionReviewHref, selectTopExceptions } from './ExceptionsStrip';
import { internalLink } from './Markdown';
import type { ExceptionsOverview } from './persistence';
import { describe, expect, it } from 'vitest';

describe('F13.4 approved surfaces, evidence links, and exclusion checks', () => {
    const slug = 'manila-trading';

    it('allows verified workspace evidence links and rejects cross-tenant or disallowed URLs', () => {
        expect(internalLink(slug, `/w/${slug}/transactions`)).toBe(`/w/${slug}/transactions`);
        expect(internalLink(slug, `/w/${slug}/accounts`)).toBe(`/w/${slug}/accounts`);
        expect(internalLink(slug, `/w/${slug}/reconciliations`)).toBe(`/w/${slug}/reconciliations`);
        expect(internalLink(slug, `/w/${slug}/review`)).toBe(`/w/${slug}/review`);
        expect(internalLink(slug, `/w/${slug}/review/transactions`)).toBe(`/w/${slug}/review/transactions`);
        expect(internalLink(slug, `/w/${slug}/financials?tab=profit-loss`)).toBe(
            `/w/${slug}/financials?tab=profit-loss`,
        );

        for (const blocked of [
            'javascript:alert(1)',
            'https://evil.example/phish',
            '//evil.example/transactions',
            '/w/other-workspace/transactions',
            '/admin',
            '/settings/api-keys',
            '/financials?tab=arbitrary',
            'data:text/html,<script>alert(1)</script>',
        ]) {
            expect(internalLink(slug, blocked), `Expected blocked URL to be rejected: ${blocked}`).toBeUndefined();
        }
    });

    it('builds workspace-scoped review links and enforces the <=3 Dashboard Needs review cap', () => {
        const overview: ExceptionsOverview = {
            total_count: 14,
            reports: [
                {
                    operation: 'exceptions.statement_lines',
                    title: 'Unmatched statement lines',
                    total_count: 5,
                    truncated: false,
                    groups: [
                        {
                            source_id: 'rec-1',
                            review_path: '/reconciliations/rec-1',
                            item_count: 5,
                            items: [
                                {
                                    id: 'l-1',
                                    source_id: 'rec-1',
                                    label: 'Line 1',
                                    detail: 'Unmatched debit',
                                    review_path: '/reconciliations/rec-1',
                                    date: '2026-12-01',
                                    amount: '100.00',
                                },
                            ],
                        },
                    ],
                },
                {
                    operation: 'exceptions.stale_proposals',
                    title: 'Stale proposals',
                    total_count: 9,
                    truncated: false,
                    groups: [
                        {
                            source_id: 'prop-1',
                            review_path: '/review',
                            item_count: 3,
                            items: [
                                {
                                    id: 'p-1',
                                    source_id: 'prop-1',
                                    label: 'Proposal 1',
                                    detail: 'Pending > 7d',
                                    review_path: '/review',
                                    date: '2026-12-01',
                                    amount: null,
                                },
                            ],
                        },
                        {
                            source_id: 'prop-2',
                            review_path: '/review',
                            item_count: 3,
                            items: [
                                {
                                    id: 'p-2',
                                    source_id: 'prop-2',
                                    label: 'Proposal 2',
                                    detail: 'Pending > 7d',
                                    review_path: '/review',
                                    date: '2026-12-02',
                                    amount: null,
                                },
                            ],
                        },
                        {
                            source_id: 'prop-3',
                            review_path: '/review',
                            item_count: 3,
                            items: [
                                {
                                    id: 'p-3',
                                    source_id: 'prop-3',
                                    label: 'Proposal 3',
                                    detail: 'Pending > 7d',
                                    review_path: '/review',
                                    date: '2026-12-03',
                                    amount: null,
                                },
                            ],
                        },
                    ],
                },
            ],
        };

        const entries = selectTopExceptions(overview, 3);
        expect(entries).toHaveLength(3);
        expect(exceptionReviewHref(slug, entries[0].group)).toBe(`/w/${slug}/reconciliations/rec-1`);
        expect(exceptionReviewHref(slug, entries[1].group)).toBe(`/w/${slug}/review?proposal_id=prop-1`);
    });
});
