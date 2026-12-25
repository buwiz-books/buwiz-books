import { describe, expect, it, vi } from 'vitest';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import {
    deleteSavedThread,
    fetchExceptionsOverview,
    hydrateSavedThread,
    listBackgroundRuns,
    listSavedThreads,
} from './persistence';
import { ExceptionsStripView, selectTopExceptions } from './ExceptionsStrip';
import { BooksCard, RememberCard } from './Cards';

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
                    tokens: { fields: { account: '10200' }, amount: '106,550.00' },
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

    it('accepts that a thread is not on the server, and reports any other failed delete', async () => {
        const reply = vi.spyOn(globalThis, 'fetch');
        const remove = (status: number, body: unknown) => {
            reply.mockResolvedValueOnce(Response.json(body, { status }));
            return deleteSavedThread('demo', '11111111-1111-4111-8111-111111111111');
        };
        try {
            expect(await remove(200, { deleted: true })).toBe(true);
            expect(await remove(404, { message: 'Thread not found' })).toBe(false);
            const failed = 'Could not delete the saved thread. Try again.';
            await expect(remove(500, { message: 'Server Error' })).rejects.toThrow(failed);
            await expect(remove(401, { message: 'Authentication required' })).rejects.toThrow(failed);
            reply.mockRejectedValueOnce(new TypeError('Failed to fetch'));
            await expect(deleteSavedThread('demo', '11111111-1111-4111-8111-111111111111')).rejects.toThrow(failed);
        } finally {
            reply.mockRestore();
        }
    });

    it('says to sign in again or to wait, and keeps the reason of the server for any other refusal', async () => {
        const reply = vi.spyOn(globalThis, 'fetch');
        const load = (status: number, message: string, headers = {}) => {
            reply.mockResolvedValueOnce(Response.json({ message }, { status, headers }));
            return listSavedThreads('demo');
        };
        try {
            const signedOut = { message: 'You are signed out. Sign in again.', status: 401 };
            await expect(load(401, 'Authentication required')).rejects.toMatchObject(signedOut);
            await expect(load(403, 'CSRF token mismatch', { 'X-CSRF-Error': 'token-mismatch' })).rejects.toThrow(
                signedOut.message,
            );
            await expect(load(429, 'Too Many Attempts')).rejects.toThrow('Too many requests. Try again in a minute.');
            await expect(load(422, 'The title is too long.')).rejects.toThrow('The title is too long.');
        } finally {
            reply.mockRestore();
        }
    });

    it('says when the items to review could not be checked, and stays away when there are none', () => {
        const strip = (overview: Parameters<typeof ExceptionsStripView>[0]['overview']) =>
            renderToStaticMarkup(createElement(ExceptionsStripView, { slug: 'demo', overview }));
        expect(strip('failed')).toContain('Could not check for items to review');
        expect(strip({ total_count: 0, reports: [] })).toBe('');
        expect(strip(null)).toBe('');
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

    it('parses exceptions overview grouped by source_id, caps dashboard strip at 3, and renders Exceptions card', async () => {
        const fetchSpy = vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(
            new Response(
                JSON.stringify({
                    total_count: 31,
                    reports: [
                        {
                            operation: 'exceptions.statement_lines',
                            title: 'Unmatched statement lines',
                            total_count: 28,
                            truncated: true,
                            groups: [
                                {
                                    source_id: 'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa',
                                    review_path: '/reconciliations/aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa',
                                    item_count: 20,
                                    items: [
                                        {
                                            id: '11111111-1111-4111-8111-111111111111',
                                            source_id: 'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa',
                                            label: 'Unmatched line 1',
                                            detail: 'Unmatched statement line',
                                            date: '2026-12-10',
                                            amount: '-250.00',
                                            review_path: '/reconciliations/aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa',
                                        },
                                    ],
                                },
                                {
                                    source_id: 'bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb',
                                    review_path: '/reconciliations/bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb',
                                    item_count: 5,
                                    items: [],
                                },
                            ],
                        },
                        {
                            operation: 'exceptions.stale_proposals',
                            title: 'Stale or expired proposals',
                            total_count: 3,
                            truncated: false,
                            groups: [
                                {
                                    source_id: 'cccccccc-cccc-4ccc-8ccc-cccccccccccc',
                                    review_path: '/approvals',
                                    item_count: 1,
                                    items: [],
                                },
                                {
                                    source_id: 'dddddddd-dddd-4ddd-8ddd-dddddddddddd',
                                    review_path: '/approvals',
                                    item_count: 2,
                                    items: [],
                                },
                            ],
                        },
                    ],
                }),
                { status: 200, headers: { 'Content-Type': 'application/json' } },
            ),
        );
        try {
            const overview = await fetchExceptionsOverview('manila-trading');
            expect(overview.total_count).toBe(31);
            expect(overview.reports[0].truncated).toBe(true);
            const top = selectTopExceptions(overview, 3);
            expect(top).toHaveLength(3);
            expect(top.map((e) => e.group.source_id)).toEqual([
                'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa',
                'bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb',
                'cccccccc-cccc-4ccc-8ccc-cccccccccccc',
            ]);
            const html = renderToStaticMarkup(
                createElement(BooksCard, {
                    card: { type: 'Exceptions', report: overview.reports[0] },
                    source: { slug: 'manila-trading', navigate: () => {} },
                    decide: () => {},
                }),
            );
            expect(html).toContain('Unmatched statement lines');
            expect(html).toContain('28 total');
            expect(html).toContain('Showing top 25 items of 28 on server.');
            expect(html).toContain('Source aaaaaaaa');
            expect(html).toContain('/w/manila-trading/reconciliations/aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa');
        } finally {
            fetchSpy.mockRestore();
        }
    });

    const staged = (id: string) => ({
        id,
        source_id: '11111111-1111-4111-8111-111111111111',
        label: `Item ${id}`,
        detail: 'Staged item',
        review_path: '/review/transactions?envelope_id=11111111-1111-4111-8111-111111111111',
    });

    it('shows for each source its own count, and the total only in the heading', () => {
        const source = (id: string, item_count: number, loaded: number) => ({
            source_id: id,
            review_path: `/reconciliations/${id}`,
            item_count,
            items: Array.from({ length: loaded }, (_, i) => ({ ...staged(`${id}-${i}`), source_id: id })),
        });
        const overview = {
            total_count: 230,
            reports: [
                {
                    operation: 'exceptions.statement_lines' as const,
                    title: 'Unmatched statement lines',
                    total_count: 230,
                    truncated: true,
                    groups: [source('a', 200, 13), source('b', 30, 12)],
                },
            ],
        };
        const html = renderToStaticMarkup(createElement(ExceptionsStripView, { slug: 'demo', overview }));
        for (const count of ['230 open', '200', '30']) expect(html).toContain(`>${count}</span>`);
    });

    it('counts an item once when two categories name it', () => {
        const report = (
            operation: 'exceptions.duplicates' | 'exceptions.staged_missing',
            item_count: number,
            items: string[],
        ) => ({
            operation,
            title: operation,
            total_count: item_count,
            truncated: item_count > items.length,
            groups: [
                {
                    source_id: '11111111-1111-4111-8111-111111111111',
                    review_path: '/review/transactions?envelope_id=11111111-1111-4111-8111-111111111111',
                    item_count,
                    items: items.map(staged),
                },
            ],
        });
        const count = (duplicates: number, missing: number, first: string[], second: string[]) =>
            selectTopExceptions({
                total_count: duplicates + missing,
                reports: [
                    report('exceptions.duplicates', duplicates, first),
                    report('exceptions.staged_missing', missing, second),
                ],
            })[0].group.item_count;
        expect(count(2, 2, ['a', 'b'], ['a', 'b'])).toBe(2);
        expect(count(2, 2, ['a', 'b'], ['b', 'c'])).toBe(3);
        expect(count(40, 200, ['a', 'b'], ['a', 'b'])).toBe(200);
    });

    it('deduplicates repeated source_ids across exception categories so one upload cannot crowd out other sources', () => {
        const top = selectTopExceptions(
            {
                total_count: 6,
                reports: [
                    {
                        operation: 'exceptions.duplicates',
                        title: 'Duplicate staged items',
                        total_count: 2,
                        truncated: false,
                        groups: [
                            {
                                source_id: '11111111-1111-4111-8111-111111111111',
                                review_path: '/review/transactions?envelope_id=11111111-1111-4111-8111-111111111111',
                                item_count: 2,
                                items: [staged('a'), staged('b')],
                            },
                        ],
                    },
                    {
                        operation: 'exceptions.staged_missing',
                        title: 'Staged items missing details',
                        total_count: 3,
                        truncated: false,
                        groups: [
                            {
                                source_id: '11111111-1111-4111-8111-111111111111',
                                review_path: '/review/transactions?envelope_id=11111111-1111-4111-8111-111111111111',
                                item_count: 2,
                                items: [staged('c'), staged('d')],
                            },
                            {
                                source_id: '22222222-2222-4222-8222-222222222222',
                                review_path: '/review/transactions?envelope_id=22222222-2222-4222-8222-222222222222',
                                item_count: 1,
                                items: [],
                            },
                        ],
                    },
                    {
                        operation: 'exceptions.stale_proposals',
                        title: 'Stale or expired proposals',
                        total_count: 1,
                        truncated: false,
                        groups: [
                            {
                                source_id: '33333333-3333-4333-8333-333333333333',
                                review_path: '/review',
                                item_count: 1,
                                items: [],
                            },
                        ],
                    },
                ],
            },
            3,
        );
        expect(top).toHaveLength(3);
        expect(top.map((e) => e.group.source_id)).toEqual([
            '11111111-1111-4111-8111-111111111111',
            '22222222-2222-4222-8222-222222222222',
            '33333333-3333-4333-8333-333333333333',
        ]);
        expect(top[0].group.item_count).toBe(4);
    });
});
