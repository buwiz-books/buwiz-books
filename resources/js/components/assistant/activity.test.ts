import { describe, it, expect, vi } from 'vitest';
import {
    approveDiscardDraftJournal,
    approveDraftJournalPreview,
    cancelQuestion,
    checkedActivity,
    metric,
    previewDiscardDraftJournal,
    previewDraftJournal,
    questionView,
    readActivity,
    readQuestion,
    runExploratoryQuery,
    runWorkflow,
    runnableOperations,
    sourcePath,
    submitReview,
    type ActivityRequest,
    type ServerReview,
} from './activity';
import { AI_DAY_IS_USED } from '@/types/ai';
import { parseReply } from './catalog';
import {
    newThread,
    ask,
    enqueueActivity,
    enqueue,
    finish,
    history,
    answerChoice,
    stop,
    readControl,
    reopenRead,
    respond,
} from './threads';

const id = crypto.randomUUID();
const period = { from: '2026-12-01', to: '2026-12-31' };
const req: ActivityRequest = {
    thread: crypto.randomUUID(),
    turn: crypto.randomUUID(),
    draft: {
        active: 0,
        actions: [
            {
                operation: 'ledger.account_activity',
                tags: [
                    { name: 'account', label: 'Cash', value: { id } },
                    {
                        name: 'period',
                        label: 'December',
                        value: { mode: 'month', month: 12, year: 2026 },
                        ranges: [period],
                    },
                ],
            },
        ],
    },
};
const journal = { id: crypto.randomUUID(), number: 'JE-1', date: period.from };
const row = {
    ...period,
    count: 1,
    omitted: 0,
    journals: [journal],
    net: '1.00000001',
    debit: '1.00000001',
    credit: '0',
    opening: '0',
    closing: '1.00000001',
};
const result = {
    kind: 'result',
    operation: req.draft.actions[0].operation,
    record: { id, label: 'Cash', detail: '10200' },
    scope: crypto.randomUUID(),
    currency: 'PHP',
    as_of: '2026-12-02T01:00:00Z',
    metric_version: 1,
    filter: { status: 'posted' },
    metrics: [row],
};
const response = {
    version: 2,
    thread: req.thread,
    turn: req.turn,
    invocation: crypto.randomUUID(),
    elapsed_ms: 38,
    result,
};

describe('Server review', () => {
    const card = {
        kind: 'approval_required',
        version: 1,
        action_id: crypto.randomUUID(),
        nonce: 'aB9'.repeat(16),
        operation: result.operation,
        record: result.record,
        ranges: [period],
        filter: result.filter,
        permission: 'draft_journals',
        effect: 'read_only',
        expires_at: new Date(Date.now() + 300_000).toISOString(),
    };
    const ordinary = enqueue({ ...newThread(1), draft: 'Account activity' }, new Map(), undefined, req);
    const guided = enqueueActivity({ ...newThread(1), guided: req.draft }, req.draft, 'Activity', req.thread, req.turn);
    const signal = new AbortController().signal;
    const challenge = { ...response, result: card };
    it('pauses both paths and sends only a single explicit decision in the original turn', async () => {
        using post = vi.spyOn(globalThis, 'fetch');
        for (const initial of [ordinary, guided]) {
            for (const kind of ['approve', 'revoke'] as const) {
                post.mockClear().mockResolvedValueOnce(Response.json(challenge));
                const waiting = finish(initial, initial.queue[0], await ask('demo', initial, signal));
                const turn = waiting.queue[0];
                expect(turn.review).toEqual(card);
                expect(waiting.messages).toEqual([]);
                expect((await ask('demo', waiting, signal)).error).toBeTruthy();
                expect(post).toHaveBeenCalledTimes(1);
                const sent = respond(waiting, turn, kind);
                expect(respond(sent, turn, kind)).toBe(sent);
                expect(respond(sent, sent.queue[0], 'approve')).toBe(sent);
                post.mockResolvedValueOnce(
                    Response.json(kind === 'approve' ? response : { ...response, result: { kind: 'revoked' } }),
                );
                const reply = await ask('demo', sent, signal);
                expect(post).toHaveBeenCalledTimes(2);
                expect(JSON.parse(post.mock.calls[1][1]?.body as string)).toEqual({
                    version: 2,
                    thread: req.thread,
                    turn: req.turn,
                    message: { kind, action_id: card.action_id, nonce: card.nonce },
                });
                const done = finish(sent, sent.queue[0], reply);
                if (kind === 'approve') expect(done.messages[0].readings).toEqual([result]);
                else {
                    expect(done.messages[0].decision).toContain('Denied');
                    expect(done.messages[0].readings).toBeUndefined();
                }
                expect(done.queue).toEqual([]);
                expect(JSON.stringify(done)).not.toContain(card.nonce);
                expect(history(done)).toEqual([]);
                const stopped = stop(sent);
                expect(finish(stopped, sent.queue[0], reply)).toBe(stopped);
            }
        }
    });
    it('dismisses without consent, releases the queue and ignores stale clicks', async () => {
        using post = vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(Response.json(challenge));
        const waiting = finish(ordinary, ordinary.queue[0], await ask('demo', ordinary, signal));
        const queued = enqueue({ ...waiting, draft: 'Next activity' }, new Map());
        const turn = queued.queue[0];
        post.mockResolvedValueOnce(new Response());
        cancelQuestion('demo', turn.request!);
        const dismissed = finish(queued, turn, { error: 'Dismissed without approval.' });
        expect(respond(dismissed, turn, 'approve')).toBe(dismissed);
        expect(dismissed.queue[0]).toBe(queued.queue[1]);
        expect(JSON.parse(post.mock.calls[1][1]?.body as string).message).toEqual({ kind: 'cancel' });
        expect(JSON.stringify(dismissed)).not.toContain(card.nonce);
    });
    it('rejects forged, incomplete, out-of-scope and non-read challenges', () => {
        for (const patch of [
            { user_approved: true },
            { nonce: 'a' },
            { action_id: '' },
            { permission: undefined },
            { effect: 'draft_write' },
            { operation: 'journals.update_draft' },
            { version: 2 },
            { expires_at: 'tomorrow' },
            { filter: { status: 'draft' } },
            { ranges: [] },
            { record: { ...card.record, id: crypto.randomUUID() } },
        ])
            expect(checkedActivity({ ...response, result: { ...card, ...patch } }, req)).toBeUndefined();
        expect(
            checkedActivity(challenge, {
                ...req,
                draft: { active: 0, actions: [...req.draft.actions, ...req.draft.actions] },
            }),
        ).toBeUndefined();
        expect(parseReply('```books\n' + JSON.stringify(card) + '\n```', []).card).toBeUndefined();
    });
    it('rejects expired reviews before display and again on submission', async () => {
        using post = vi.spyOn(globalThis, 'fetch');
        const expired = { ...card, expires_at: '2000-01-01T00:00:00Z' };
        post.mockResolvedValueOnce(Response.json({ ...response, result: expired }));
        expect((await ask('demo', ordinary, signal)).error).toContain('expired');
        post.mockResolvedValueOnce(Response.json(challenge));
        const waiting = finish(ordinary, ordinary.queue[0], await ask('demo', ordinary, signal));
        const sent = respond(waiting, waiting.queue[0], 'approve');
        sent.queue[0].review!.expires_at = expired.expires_at;
        expect((await ask('demo', sent, signal)).error).toContain('expired');
        expect(post).toHaveBeenCalledTimes(2);
    });
    it('never retries or displays a stale, mismatched or unconfirmed decision', async () => {
        using post = vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(Response.json(challenge));
        const waiting = finish(ordinary, ordinary.queue[0], await ask('demo', ordinary, signal));
        const sent = respond(waiting, waiting.queue[0], 'approve');
        for (const bad of [
            challenge,
            { ...response, turn: crypto.randomUUID() },
            { ...response, result: { kind: 'denied' } },
            { ...response, result: { kind: 'unavailable' } },
            { ...response, result: { kind: 'revoked' } },
            { ...response, result: { ...result, record: { ...result.record, id: crypto.randomUUID() } } },
            { ...response, result: { ...result, filter: { status: 'draft' } } },
            { ...response, result: { ...result, metrics: [{ ...row, to: '2026-12-29' }] } },
            new Response(null, { status: 403 }),
            new Response(null, { status: 503 }),
            new TypeError('offline'),
        ]) {
            if (bad instanceof Error) post.mockRejectedValueOnce(bad);
            else post.mockResolvedValueOnce(bad instanceof Response ? bad : Response.json(bad));
            const done = finish(sent, sent.queue[0], await ask('demo', sent, signal));
            expect(done.messages[0].error).toBeTruthy();
            expect(done.messages[0].readings).toBeUndefined();
            expect(readControl(done, done.messages[0], [card.operation])).toBeUndefined();
        }
    });
});

describe('Books activity', () => {
    it('edits the same verified scope without executing, copying evidence or replacing a draft', () => {
        const allowed = [result.operation];
        const ordinary = enqueue({ ...newThread(1), draft: 'Account activity' }, new Map(), undefined, req);
        const guided = enqueueActivity(
            { ...newThread(1), guided: req.draft },
            req.draft,
            'Activity',
            req.thread,
            req.turn,
        );
        for (const t of [ordinary, guided]) {
            const done = finish(t, t.queue[0], { readings: [metric.parse(result)] });
            const message = done.messages[0];
            expect(readControl(done, message, allowed)).toBe('Edit');
            expect(reopenRead(done, message, [], 'next')).toBe(done);
            expect(readControl({ ...done, draft: 'Unsent' }, message, allowed)).toBeUndefined();
            expect(readControl({ ...done, images: ['photo'] }, message, allowed)).toBeUndefined();
            const edited = reopenRead(done, message, allowed, 'next');
            expect(edited.queue).toEqual([]);
            expect(edited.draft).toBe('!');
            expect(edited.guided?.actions[0].tags.map((t) => t.value)).toEqual([
                { id },
                { mode: 'ranges', ranges: [period] },
                'posted',
            ]);
            expect(checkedActivity(response, { ...req, draft: edited.guided! })).toEqual(response);
        }
    });
    it('retries transient reads on fresh turns, not denied or malformed replies or a consumed resume', async () => {
        const allowed = [result.operation];
        const t = enqueue({ ...newThread(1), draft: 'Activity' }, new Map(), { page: 'dashboard' }, req);
        const post = vi.spyOn(globalThis, 'fetch');
        try {
            for (const [reply, expected] of [
                [new Response(null, { status: 503 }), 'Retry'],
                [Response.json({ ...response, result: { kind: 'unavailable' } }), 'Use guided chat'],
                [Response.json({ ...response, result: { kind: 'denied' } }), undefined],
                [Response.json({ answer: 'not verified' }), undefined],
                [new Response(null, { status: 403 }), undefined],
            ] as const) {
                post.mockResolvedValueOnce(reply);
                const done = finish(t, t.queue[0], await ask('demo', t, new AbortController().signal));
                const message = done.messages[0];
                expect(readControl(done, message, allowed)).toBe(expected);
                expect(readControl(done, message, [])).toBeUndefined();
                const next = reopenRead(done, message, allowed, 'next');
                if (expected === 'Retry') {
                    expect(next.queue[0]).toEqual({
                        ...t.queue[0],
                        request: { ...t.queue[0].request, turn: 'next' },
                        revisions: undefined,
                    });
                    expect(reopenRead(next, message, allowed, 'duplicate')).toBe(next);
                } else if (expected) expect(next.draft).toBe('!');
                else expect(next).toBe(done);
            }
            const resumed = finish(t, t.queue[0], {
                pending: {
                    kind: 'choose',
                    operation: 'ledger.account_activity',
                    draft: crypto.randomUUID(),
                    missing: ['account'],
                    candidates: [],
                },
            });
            const selected = answerChoice(resumed, resumed.queue[0], req.draft.actions[0].tags[0]);
            const failed = finish(selected, selected.queue[0], { error: 'Offline', retryable: true });
            expect(readControl(failed, failed.messages[0], allowed)).toBe('Use guided chat');
            expect(reopenRead(failed, failed.messages[0], allowed, 'next').queue).toEqual([]);
        } finally {
            post.mockRestore();
        }
    });
    it('carries only compatible applied fields into an operation selection', () => {
        const filter = { account_id: id, date_from: period.from, date_to: period.to, statuses: ['posted'] };
        const initial = enqueue({ ...newThread(1), draft: 'Activity' }, new Map(), { page: 'ledger', filter }, req);
        filter.account_id = crypto.randomUUID();
        const waiting = finish(initial, initial.queue[0], {
            pending: {
                kind: 'choose',
                missing: ['operation'],
                operations: ['ledger.account_activity', 'accounts.category_activity'],
                candidates: [],
            },
        });
        const select = (op: string) => answerChoice(waiting, waiting.queue[0], op).queue[0].request?.message;
        const dates = { mode: 'ranges', ranges: [period] };
        const compound = { ...waiting.queue[0], question: 'Savings account activity and Travel category activity' };
        const confirmed = answerChoice({ ...waiting, queue: [compound] }, compound, result.operation);
        expect(confirmed.queue[0].request?.message).toEqual({
            kind: 'operation',
            operation: result.operation,
            metric_version: 1,
            fields: {},
        });
        expect(select(result.operation)).toMatchObject({
            fields: { account: { id }, period: dates, status: 'posted' },
        });
        expect(select('accounts.category_activity')).toEqual({
            kind: 'operation',
            operation: 'accounts.category_activity',
            metric_version: 1,
            fields: { period: dates },
        });
    });
    it('never converts a broader Ledger view to posted-only activity', () => {
        for (const statuses of [undefined, [], ['posted', 'draft'], ['draft']]) {
            expect(questionView({ page: 'ledger', filter: { account_id: id, statuses } })).toBeNull();
            expect(
                questionView({ page: 'ledger', filter: { account_id: id, statuses } }, 'Category activity'),
            ).toBeUndefined();
        }
    });
    it('binds a typed question to the applied view, then resumes only the missing value on the same turn', async () => {
        const signal = new AbortController().signal;
        const draft = crypto.randomUUID();
        const pending = { kind: 'choose', operation: result.operation, draft, missing: ['period'], candidates: [] };
        const post = vi
            .spyOn(globalThis, 'fetch')
            .mockResolvedValueOnce(Response.json({ ...response, result: pending }))
            .mockResolvedValueOnce(Response.json(response));
        try {
            const filter = { account_id: id, statuses: ['posted'] };
            const initial = enqueue(
                { ...newThread(1), draft: 'Account activity' },
                new Map(),
                { page: 'ledger', filter },
                req,
            );
            filter.account_id = crypto.randomUUID();
            const waiting = finish(initial, initial.queue[0], await ask('demo', initial, signal));
            const turn = waiting.queue[0];
            expect(turn.pending).toEqual(pending);
            expect(answerChoice(waiting, turn, req.draft.actions[0].tags[0])).toBe(waiting);
            const resumed = answerChoice(waiting, turn, req.draft.actions[0].tags[1]);
            expect(answerChoice(resumed, turn, req.draft.actions[0].tags[1])).toBe(resumed);
            const done = finish(resumed, resumed.queue[0], await ask('demo', resumed, signal));
            expect(done.messages[0].readings).toEqual([result]);
            expect(history(done)).toEqual([]);
            const base = { thread: req.thread, turn: req.turn, version: 2 };
            expect(post.mock.calls.map((c) => JSON.parse(c[1]?.body as string))).toEqual([
                { ...base, message: { kind: 'question', question: 'Account activity', view: { account: id } } },
                { ...base, message: { kind: 'resume', draft, fields: { period: req.draft.actions[0].tags[1].value } } },
            ]);
        } finally {
            post.mockRestore();
        }
    });
    it('sends choices as operations, not prose, and refuses stale, cancelled or unverified answers', async () => {
        const signal = new AbortController().signal;
        const post = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => Response.json({}));
        try {
            const initial = enqueue({ ...newThread(1), draft: 'Activity' }, new Map(), undefined, req);
            const waiting = finish(initial, initial.queue[0], {
                pending: {
                    kind: 'choose',
                    missing: ['operation'],
                    operations: ['ledger.account_activity'],
                    candidates: [],
                },
            });
            const active = answerChoice(waiting, waiting.queue[0], result.operation);
            const turn = active.queue[0];
            expect(turn.request?.message).toEqual({
                kind: 'operation',
                operation: result.operation,
                metric_version: 1,
                fields: {},
            });
            const draft = crypto.randomUUID();
            cancelQuestion('demo', turn.request!, {
                kind: 'choose',
                operation: 'ledger.account_activity',
                draft,
                missing: ['account'],
                candidates: [],
            });
            expect(JSON.parse(post.mock.calls[0][1]?.body as string).message).toEqual({ kind: 'dismiss', draft });
            for (const reply of [
                { ...response, turn: crypto.randomUUID() },
                { ...response, thread: crypto.randomUUID() },
                { answer: '123' },
                { ...response, result: { kind: 'denied' } },
            ]) {
                post.mockResolvedValueOnce(Response.json(reply));
                expect(await ask('demo', active, signal)).toHaveProperty('error');
            }
            const stopped = stop(active);
            expect(finish(stopped, turn, { readings: [metric.parse(result)] })).toBe(stopped);
        } finally {
            post.mockRestore();
        }
    });
    it('binds typed results to the exact read and builds source links locally', () => {
        expect(checkedActivity(response, req)).toEqual(response);
        expect(checkedActivity({ ...response, thread: crypto.randomUUID() }, req)).toBeUndefined();
        for (const change of [
            { url: 'https://example.com' },
            { filter: { status: 'draft' } },
            { record: { ...result.record, id: crypto.randomUUID() } },
            { kind: 'empty' },
            { metrics: [{ ...row, net: 1 }] },
            { metrics: [{ ...row, count: 2 }] },
            { metrics: [{ ...row, to: period.from }] },
        ]) {
            expect(checkedActivity({ ...response, result: { ...result, ...change } }, req)).toBeUndefined();
        }
        expect(sourcePath('demo', metric.parse(result), 0, 0)).toBe(
            `/w/demo/transactions?account_id=${id}&date_from=2026-12-01&date_to=2026-12-31&statuses=posted#journal-${journal.id}`,
        );
        expect(
            parseReply('```books\n' + JSON.stringify({ type: 'Metric', result }) + '\n```', []).card,
        ).toBeUndefined();
    });
    it('keeps read parameters, answers and handles out of subsequent ordinary questions', async () => {
        const { draft, thread, turn } = req;
        const initial = { ...newThread(1), guided: draft, draft: '!' };
        const mixed = { ...initial, images: ['photo'] };
        expect(enqueueActivity(mixed, draft, 'Activity', thread, turn)).toBe(mixed);
        const queued = enqueueActivity(initial, draft, 'Activity', thread, turn);
        const fetch = vi
            .spyOn(globalThis, 'fetch')
            .mockResolvedValueOnce(Response.json(response))
            .mockResolvedValueOnce(Response.json({ answer: 'Hi' }));
        try {
            const signal = new AbortController().signal;
            const reply = await ask('demo', queued, signal);
            expect(reply.readings).toEqual([result]);
            const body = JSON.parse(fetch.mock.calls[0][1]?.body as string);
            expect(body.message.fields).toEqual({ account: { id }, period: { mode: 'month', month: 12, year: 2026 } });
            expect(body).not.toHaveProperty('history');
            const done = finish(queued, queued.queue[0], { ...reply, answer: 'must not replay' });
            expect(history(done)).toEqual([]);
            await ask('demo', enqueue({ ...done, draft: 'Hello' }, new Map()), signal);
            expect(JSON.parse(fetch.mock.calls[1][1]?.body as string)).toEqual({
                question: 'Hello',
                context: [],
                images: [],
                history: [],
            });
        } finally {
            fetch.mockRestore();
        }
    });
    it('sends repeated operations once, with independent filters and ordered, complete results only', async () => {
        const { thread, turn } = req;
        const first = req.draft.actions[0];
        const second = { ...first, tags: [...first.tags, { name: 'status', label: 'Draft', value: 'draft' }] };
        const draft = { active: 1, actions: [first, second] };
        const request = { ...req, draft };
        const other = { ...result, scope: crypto.randomUUID(), filter: { status: 'draft' } };
        const batch = (results: unknown[]) => ({ ...response, result: { kind: 'batch', results } });
        for (const raw of [
            response,
            batch([result]),
            batch([other, result]),
            batch([result, result]),
            batch([result, { kind: 'denied' }]),
        ])
            expect(checkedActivity(raw, request)).toBeUndefined();
        const queued = enqueueActivity(
            { ...newThread(1), draft: '!', guided: draft },
            draft,
            'Two reads',
            thread,
            turn,
        );
        const fetch = vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(Response.json(batch([result, other])));
        try {
            const reply = await ask('demo', queued, new AbortController().signal);
            expect(reply.readings).toEqual([result, other]);
            expect(fetch).toHaveBeenCalledTimes(1);
            const body = JSON.parse(fetch.mock.calls[0][1]?.body as string);
            expect(body.message.kind).toBe('batch');
            expect(body.message.actions[0].fields.status).toBeUndefined();
            expect(body.message.actions[1].fields.status).toBe('draft');
            expect(body).not.toHaveProperty('history');
            expect(history(finish(queued, queued.queue[0], reply))).toEqual([]);
        } finally {
            fetch.mockRestore();
        }
    });
    it('keeps existing guided reads runnable and preserves choices when backend adds reports.profit_and_loss', async () => {
        const release = (op: string) => ({
            id: op,
            metric_version: 1,
            effect: 'read_only',
            evidence: ['parity_test'],
            pilot: true,
        });
        const preview = (op: string) => ({
            id: op,
            label: op,
            slash: `/${op}`,
            description: op,
            surface: 'service' as const,
            intent: [op],
            parameters: [],
            controls: {},
            effect: 'read_only' as const,
            risk: 'low' as const,
            approval: 'not_required' as const,
            requires_approval: false,
            output_mode: 'metric_card' as const,
            metric_version: 1,
            preview_only: true as const,
            verified: false as const,
            enabled: false as const,
            evidence: [] as [],
        });
        expect(
            runnableOperations(
                {
                    version: 2,
                    operations: [
                        release('ledger.account_activity'),
                        release('accounts.category_activity'),
                        release('reports.profit_and_loss'),
                        release('reports.balance_sheet'),
                    ],
                },
                [
                    preview('ledger.account_activity'),
                    preview('accounts.category_activity'),
                    preview('reports.profit_and_loss'),
                    preview('reports.balance_sheet'),
                ],
            ),
        ).toEqual(['ledger.account_activity', 'accounts.category_activity', 'reports.profit_and_loss']);

        const fetch = vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(
            Response.json({
                ...response,
                result: {
                    kind: 'choose',
                    missing: ['operation'],
                    operations: [
                        'ledger.account_activity',
                        'accounts.category_activity',
                        'reports.profit_and_loss',
                        'reports.balance_sheet',
                    ],
                    candidates: [],
                },
            }),
        );
        try {
            const reply = await readQuestion(
                'demo',
                { thread: req.thread, turn: req.turn, message: { kind: 'question', question: 'total' } },
                new AbortController().signal,
            );
            expect('pending' in reply ? reply.pending : undefined).toEqual({
                kind: 'choose',
                missing: ['operation'],
                operations: ['ledger.account_activity', 'accounts.category_activity', 'reports.profit_and_loss'],
                candidates: [],
            });
        } finally {
            fetch.mockRestore();
        }
    });

    it('offers the operations it knows when the server names every eligible one', async () => {
        const known = [
            'ledger.account_activity',
            'accounts.category_activity',
            'reports.profit_and_loss',
            'ledger.largest_expense',
            'ledger.largest_journal',
            'analysis.compare',
            'analysis.breakdown',
            'codemode.query',
        ];
        const exceptions = ['statement_lines', 'duplicates', 'staged_missing', 'stale_proposals'];
        const operations = [...known, ...exceptions.map((name) => `exceptions.${name}`)];
        const read = { thread: req.thread, turn: req.turn, message: { kind: 'question' as const, question: 'total' } };
        const signal = new AbortController().signal;
        const choose = { kind: 'choose', missing: ['operation'], operations, candidates: [] };
        using fetch = vi.spyOn(globalThis, 'fetch');
        fetch.mockResolvedValueOnce(Response.json({ ...response, result: choose }));
        expect(await readQuestion('demo', read, signal)).toEqual({ pending: { ...choose, operations: known } });
    });

    it('stops a plan whose finished step holds a result this page cannot show', async () => {
        const good = { ...result, scope: crypto.randomUUID() };
        const step = { status: 'done', elapsed_ms: 5 };
        const [compare, breakdown] = ['analysis.compare', 'analysis.breakdown'];
        const request = {
            thread: req.thread,
            turn: req.turn,
            started: true,
            steps: [compare, breakdown].map((operation) => ({
                operation,
                label: operation,
                metric_version: 1 as const,
            })),
        };
        const run = async (first: unknown) => {
            using fetch = vi.spyOn(globalThis, 'fetch');
            const steps = [
                { ...step, index: 0, operation: compare, result: first },
                { ...step, index: 1, operation: breakdown, result: good },
            ];
            fetch.mockResolvedValueOnce(
                Response.json({ ...response, result: { kind: 'workflow', status: 'completed', steps } }),
            );
            return runWorkflow('demo', request, new AbortController().signal);
        };
        const stopped = await run({ ...result, forecast: '1' });
        expect(stopped.readings).toEqual([good]);
        expect(stopped.workflow?.status).toBe('failed');
        expect(stopped.workflow?.steps.map((s) => [s.status, s.reason])).toEqual([
            ['failed', 'Books returned a result this page can’t show. Reload and try again.'],
            ['done', undefined],
        ]);
        const completed = await run(result);
        expect(completed.readings).toEqual([result, good]);
        expect(completed.workflow?.status).toBe('completed');
        expect(completed.workflow?.steps.map((s) => s.status)).toEqual(['done', 'done']);
    });

    it('says where to start when no named activity can start from a picker', async () => {
        const [account, compare, breakdown] = ['ledger.account_activity', 'analysis.compare', 'analysis.breakdown'];
        const start = { error: 'Run an activity first, then press Compare or Break down on its card.', fallback: true };
        const plan = { error: 'Open Explore ledger to choose what to add up.', fallback: true };
        const message = { kind: 'question' as const, question: 'Compare periods and show breakdown' };
        using fetch = vi.spyOn(globalThis, 'fetch');
        for (const [operations, reply] of [
            [[compare, breakdown], start],
            [[compare, 'codemode.query'], start],
            [[compare, 'exceptions.duplicates'], start],
            [['codemode.query'], plan],
            [[account, compare], undefined],
        ] as const) {
            const choose = { kind: 'choose', missing: ['operation'], operations, candidates: [] };
            fetch.mockResolvedValueOnce(Response.json({ ...response, result: choose }));
            const request = { thread: req.thread, turn: req.turn, message };
            expect(await readQuestion('demo', request, new AbortController().signal)).toEqual(
                reply ?? { pending: choose },
            );
        }
    });

    it('says where to start an operation that needs a result or a query plan', async () => {
        const result = 'Run an activity first, then press Compare or Break down on its card.';
        using fetch = vi.spyOn(globalThis, 'fetch');
        for (const [operation, missing, error] of [
            ['analysis.compare', 'scope', result],
            ['analysis.breakdown', 'scope', result],
            ['codemode.query', 'plan', 'Open Explore ledger to choose what to add up.'],
        ]) {
            const choose = { kind: 'choose', operation, draft: id, missing: [missing], candidates: [] };
            for (const expected of [undefined, operation]) {
                fetch.mockResolvedValueOnce(Response.json({ ...response, result: choose }));
                const message = { kind: 'operation' as const, operation, metric_version: 1 as const, fields: {} };
                const request = { thread: req.thread, turn: req.turn, expected, message };
                expect(await readQuestion('demo', request, new AbortController().signal)).toEqual({
                    error,
                    fallback: true,
                });
            }
        }
    });

    it('says why Books has no answer, and offers guided chat', async () => {
        const plain = 'Books couldn’t verify this request.';
        const start = 'Run an activity first, then press Compare or Break down on its card.';
        const words = ['Makati branch', 'approved'];
        const named = 'Books can’t use these words: “Makati branch”, “approved”. Ask again without them.';
        const lost = { error: 'You no longer have access to this activity.' };
        const operation = 'analysis.compare';
        const typed = { kind: 'question' as const, question: 'Compare periods' };
        const chosen = { kind: 'operation' as const, operation, metric_version: 1 as const, fields: {} };
        using fetch = vi.spyOn(globalThis, 'fetch');
        for (const [refusal, reply] of [
            [{ kind: 'unavailable' }, { error: plain, fallback: true }],
            [
                { kind: 'unavailable', reason: 'needs_result' },
                { error: start, fallback: true },
            ],
            [
                { kind: 'unavailable', reason: 'not_covered', words },
                { error: named, fallback: true },
            ],
            [
                { kind: 'unavailable', reason: 'not_covered' },
                { error: plain, fallback: true },
            ],
            [
                { kind: 'unavailable', reason: 'at_capacity', words },
                { error: plain, fallback: true },
            ],
            [{ kind: 'unavailable', reason: 'needs_result', plan: 1 }, { error: plain }],
            [{ kind: 'denied' }, lost],
            [{ kind: 'denied', reason: 'not_covered', words }, lost],
        ]) {
            for (const [message, expected] of [[typed], [chosen, operation]] as const) {
                fetch.mockResolvedValueOnce(Response.json({ ...response, result: refusal }));
                const request = { thread: req.thread, turn: req.turn, message, expected };
                expect(await readQuestion('demo', request, new AbortController().signal)).toEqual(reply);
            }
        }
    });

    const general = 'The AI provider could not answer. Try again.';
    it.each([
        ['unconfigured', 'Ask an admin to set a default text model in AI settings.'],
        ['turned_off', 'AI chat is turned off for this workspace.'],
        ['auth', 'Ask an admin to check the AI connection.'],
        [
            'key_unreadable',
            'Books can’t read the saved AI key. Ask an owner or admin to enter it again in AI settings.',
        ],
        ['rate_limited', 'The AI provider is busy. Try again shortly.'],
        ['timeout', general],
        ['unreachable', general],
        ['blocked_url', general],
        ['schema_invalid', general],
        ['truncated', 'The AI model stopped before the answer was complete. Ask for a shorter answer.'],
        ['refused', 'The AI model declined this request. Try asking it in another way.'],
        ['unsupported', general],
        ['budget', 'The workspace AI budget is exhausted.'],
        ['daily_limit', AI_DAY_IS_USED],
        ['server_limit', AI_DAY_IS_USED],
        ['provider', general],
        ['planning_off', 'Books can’t work out this question here. Choose an activity in guided chat.'],
        ['not_released', 'This activity isn’t available here. Choose another one in guided chat.'],
        ['not_supported', 'Books can’t do this from a question. Ask for one total or report instead.'],
        ['not_understood', 'Books didn’t understand this question. Try asking it in another way.'],
        ['too_slow', 'This took too long. Choose a shorter period.'],
        ['needs_result', 'Run an activity first, then press Compare or Break down on its card.'],
        ['not_covered', 'Books can’t use these words: “approved”. Ask again without them.'],
    ])('says what to do next when a typed question has no answer: %s', async (reason, error) => {
        using fetch = vi.spyOn(globalThis, 'fetch');
        const words = reason === 'not_covered' ? ['approved'] : undefined;
        fetch.mockResolvedValueOnce(Response.json({ ...response, result: { kind: 'unavailable', reason, words } }));
        const message = { kind: 'question' as const, question: 'Approved activity' };
        const request = { thread: req.thread, turn: req.turn, message };
        const setup = { unconfigured: 'text', turned_off: 'turned_off' }[reason];
        expect(await readQuestion('demo', request, new AbortController().signal)).toEqual({
            error,
            fallback: true,
            setup,
        });
    });

    it('falls back cleanly when the server returns an unrendered future operation', async () => {
        const draft = crypto.randomUUID();
        const fetch = vi
            .spyOn(globalThis, 'fetch')
            .mockResolvedValueOnce(
                Response.json({
                    ...response,
                    result: {
                        kind: 'choose',
                        operation: 'reports.balance_sheet',
                        draft,
                        missing: ['period'],
                        candidates: [],
                    },
                }),
            )
            .mockResolvedValueOnce(
                Response.json({
                    ...response,
                    result: {
                        kind: 'result',
                        operation: 'reports.balance_sheet',
                        scope: crypto.randomUUID(),
                        as_of: '2026-12-16T00:00:00Z',
                        currency: 'PHP',
                        metric_version: 1,
                        filter: { status: 'posted' },
                        metrics: [],
                    },
                }),
            );
        try {
            const chooseReply = await readQuestion(
                'demo',
                { thread: req.thread, turn: req.turn, message: { kind: 'question', question: 'balance sheet' } },
                new AbortController().signal,
            );
            expect(chooseReply).toEqual({ error: 'Books couldn’t verify this request.', fallback: true });

            const resultReply = await readQuestion(
                'demo',
                { thread: req.thread, turn: req.turn, message: { kind: 'question', question: 'balance sheet' } },
                new AbortController().signal,
            );
            expect(resultReply).toEqual({ error: 'Books couldn’t verify this request.', fallback: true });
        } finally {
            fetch.mockRestore();
        }
    });

    it('validates Comparison, Breakdown, Ranking, and P&L responses and builds card action requests', () => {
        const scope = crypto.randomUUID();
        const accountId = crypto.randomUUID();
        const j1 = crypto.randomUUID();
        const j2 = crypto.randomUUID();

        const pnl = metric.parse({
            kind: 'result',
            operation: 'reports.profit_and_loss',
            metric_version: 1,
            scope,
            as_of: '2026-12-16T00:00:00Z',
            currency: 'PHP',
            filter: { status: 'posted' },
            metrics: [
                {
                    from: '2026-12-01',
                    to: '2026-12-14',
                    count: 1,
                    omitted: 0,
                    journals: [{ id: j1, number: 'INV-000010', date: '2026-12-10' }],
                    revenue: '178500',
                    cost_of_revenue: '0',
                    gross_profit: '178500',
                    expenses: '80000',
                    operating_income: '98500',
                    other_income: '0',
                    other_expenses: '0',
                    net_other_income: '0',
                    net: '98500',
                },
            ],
        });
        expect(sourcePath('manila-trading', pnl, 0)).toBe(
            '/w/manila-trading/financials?tab=profit-loss&from=2026-12-01&to=2026-12-14',
        );
        expect(sourcePath('manila-trading', pnl, 0, 0)).toBe(`/w/manila-trading/transactions/${j1}`);

        const cmp = metric.parse({
            kind: 'result',
            operation: 'analysis.compare',
            target_operation: 'ledger.account_activity',
            metric_version: 1,
            scope: crypto.randomUUID(),
            as_of: '2026-12-16T00:00:00Z',
            currency: 'PHP',
            record: { id: accountId, label: '10200 Cash in Bank', detail: 'Asset' },
            filter: { status: 'posted' },
            metrics: [
                {
                    from: '2026-12-01',
                    to: '2026-12-14',
                    prior_from: '2026-11-01',
                    prior_to: '2026-11-14',
                    count: 2,
                    omitted: 0,
                    journals: [
                        { id: j1, number: 'INV-000010', date: '2026-12-10' },
                        { id: j2, number: 'INV-000005', date: '2026-11-08' },
                    ],
                    current: {
                        from: '2026-12-01',
                        to: '2026-12-14',
                        net: '106550',
                        debit: '178500',
                        credit: '71950',
                        opening: '0',
                        closing: '106550',
                        count: 1,
                    },
                    previous: {
                        from: '2026-11-01',
                        to: '2026-11-14',
                        net: '175520',
                        debit: '200000',
                        credit: '24480',
                        opening: '0',
                        closing: '175520',
                        count: 1,
                    },
                    delta: '-68970',
                    debit_delta: '-21500',
                    credit_delta: '47470',
                    percent: '-39.29',
                    current_count: 1,
                    previous_count: 1,
                },
            ],
        });
        expect(sourcePath('manila-trading', cmp, 0, 1)).toContain('date_from=2026-11-01&date_to=2026-11-14');

        // Adjacent-period comparison slices may legitimately share a journal as current in one slice and prior in the next.
        expect(() =>
            metric.parse({
                ...cmp,
                metrics: [
                    {
                        ...cmp.metrics[0],
                        from: '2026-11-01',
                        to: '2026-11-30',
                        prior_from: '2026-10-01',
                        prior_to: '2026-10-31',
                        count: 1,
                        omitted: 0,
                        journals: [{ id: j2, number: 'INV-000005', date: '2026-11-08' }],
                    },
                    cmp.metrics[0],
                ],
            }),
        ).not.toThrow();
    });

    const filters = {
        account_types: ['expense'],
        transaction_types: ['pay_out'],
        account_filter_count: 2,
        dimension_filter_count: 0,
    };
    const named = { ...filters, account_names: ['Cash in Bank', 'Office Rent'], dimension_names: [] };
    it.each([
        ['without the filters', {}],
        ['with the filters', filters],
        ['with the names of the filters', named],
    ])('accepts free-form codemode.query query_result responses %s in readQuestion', async (_, applied) => {
        const t = enqueue(
            { ...newThread(1), draft: 'Show total debits by account type for December 2026' },
            new Map(),
            undefined,
            req,
        );
        const post = vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(
            Response.json({
                version: 2,
                thread: t.queue[0].request!.thread,
                turn: t.queue[0].request!.turn,
                invocation: crypto.randomUUID(),
                elapsed_ms: 42,
                result: {
                    kind: 'result',
                    card: 'query_result',
                    operation: 'codemode.query',
                    exploratory: true,
                    dataset: 'posted_ledger_lines',
                    measure: 'total_debit',
                    measure_label: 'Total debit',
                    group_by: ['account_type'],
                    currency_mode: 'functional',
                    functional_currency: 'PHP',
                    period_label: 'December 2026',
                    from: '2026-12-01',
                    to: '2026-12-31',
                    status_scope: 'posted',
                    exclude_reversals: true,
                    as_of: '2026-12-18T00:00:00Z',
                    duration_ms: 19,
                    returned_rows: 1,
                    rows: [
                        {
                            group_keys: ['asset'],
                            group_labels: ['Asset'],
                            measure_value: '178500.00',
                            total_debit: '178500.00',
                            total_credit: '0.00',
                            net_activity: '178500.00',
                            line_count: 5,
                            journal_count: 3,
                        },
                    ],
                    rows_truncated: false,
                    bytes_truncated: false,
                    total_matching_lines: 5,
                    total_matching_journals: 3,
                    scope_net_activity: '0.00',
                    scope_total_debit: '178500.00',
                    scope_total_credit: '178500.00',
                    source_refs: [
                        {
                            id: crypto.randomUUID(),
                            entry_number: 'JE-000010',
                            entry_date: '2026-12-05',
                            href: `/w/manila-trading/transactions/${crypto.randomUUID()}`,
                        },
                    ],
                    ...applied,
                },
            }),
        );
        try {
            const reply = await ask('manila-trading', t, new AbortController().signal);
            expect(reply.error).toBeUndefined();
            expect(reply.queryResult?.card).toBe('query_result');
            expect(reply.queryResult).toMatchObject(applied);
            expect(reply.queryResult?.rows[0]?.measure_value).toBe('178500.00');
            expect(reply.elapsed).toBe(42);
        } finally {
            post.mockRestore();
        }
    });
});

describe('Draft journals and ledger queries', () => {
    const review = crypto.randomUUID();
    const query = { thread: req.thread, turn: req.turn, ...period, measure: 'net_activity' as const };
    const explore = () => runExploratoryQuery('demo', { ...query, groupBy: ['account'] }, new AbortController().signal);
    const preview = () => previewDraftJournal('demo', { entry_date: period.from, description: 'Rent', lines: [] });
    const create = () => approveDraftJournalPreview('demo', review, 'nonce');
    const previewDiscard = () => previewDiscardDraftJournal('demo', review);
    const discard = () => approveDiscardDraftJournal('demo', review, 'nonce');

    it('says when Books is busy or away in guided chat and Explore ledger', async () => {
        using fetch = vi.spyOn(globalThis, 'fetch');
        const guided = () => readActivity('demo', req, new AbortController().signal);
        for (const send of [guided, explore]) {
            fetch.mockResolvedValueOnce(Response.json({ message: 'Too Many Attempts.' }, { status: 429 }));
            expect(await send()).toEqual({ error: 'Too many requests. Try again in a minute.' });
            fetch.mockResolvedValueOnce(new Response(null, { status: 503 }));
            expect((await send()).error).toBe('Books is temporarily unavailable.');
        }
    });
    it('reads a refusal that carries a reason in guided chat and Explore ledger', async () => {
        using fetch = vi.spyOn(globalThis, 'fetch');
        const guided = () => readActivity('demo', req, new AbortController().signal);
        const because = { reason: 'not_covered', words: ['approved'] };
        for (const [send, kind, error] of [
            [guided, 'denied', 'You no longer have access to this activity.'],
            [guided, 'unavailable', 'Books couldn’t verify this activity. Check the filters and try again.'],
            [explore, 'denied', 'You do not have access to exploratory ledger queries.'],
            [explore, 'unavailable', 'Exploratory ledger queries are currently unavailable.'],
        ] as const) {
            for (const refusal of [{ kind }, { kind, ...because }]) {
                fetch.mockResolvedValueOnce(Response.json({ ...response, result: refusal }));
                expect(await send()).toEqual({ error });
            }
        }
    });
    it('asks for a shorter period, without a retry, when a read was stopped at its limit', async () => {
        using fetch = vi.spyOn(globalThis, 'fetch');
        const stopped = { ...response, result: { kind: 'unavailable', reason: 'too_slow' } };
        for (const send of [() => readActivity('demo', req, new AbortController().signal), explore]) {
            fetch.mockResolvedValueOnce(Response.json(stopped));
            expect(await send()).toEqual({ error: 'This took too long. Choose a shorter period.' });
        }
    });
    it('shows the reason that Books gives for a refusal as plain words', async () => {
        using fetch = vi.spyOn(globalThis, 'fetch');
        for (const [send, status, fallback] of [
            [preview, 422, 'Draft journal preview failed validation.'],
            [create, 409, 'Preview is stale or already consumed. Request a new preview.'],
            [create, 403, 'Assistant draft writes are disabled or unauthorized.'],
            [create, 422, 'Books could not create this draft journal.'],
            [previewDiscard, 409, 'Draft can no longer be discarded via assistant.'],
            [previewDiscard, 422, 'Books could not prepare a discard preview.'],
            [discard, 409, 'Discard review is stale or draft was modified.'],
            [discard, 403, 'Assistant draft writes are disabled or unauthorized.'],
            [discard, 422, 'Books could not discard this draft journal.'],
        ] as const) {
            fetch.mockResolvedValueOnce(Response.json({ message: 'Period locked' }, { status }));
            expect(await send()).toEqual({ error: 'Period locked' });
            fetch.mockResolvedValueOnce(new Response('', { status }));
            expect(await send()).toEqual({ error: fallback });
        }
    });
    it('keeps its own words when Books fails on a draft request', async () => {
        using fetch = vi.spyOn(globalThis, 'fetch');
        for (const [send, error] of [
            [preview, 'Books could not validate this draft journal preview.'],
            [create, 'Books could not create this draft journal.'],
            [previewDiscard, 'Books could not prepare a discard preview.'],
            [discard, 'Books could not discard this draft journal.'],
        ] as const) {
            for (const status of [500, 503]) {
                fetch.mockResolvedValueOnce(Response.json({ message: 'Server Error' }, { status }));
                expect(await send()).toEqual({ error });
            }
        }
    });
    it('names a lost connection and shows the same receipt when an approval is pressed again', async () => {
        using fetch = vi.spyOn(globalThis, 'fetch');
        const lost = 'Connection lost. Try again.';
        const cases = [
            [explore, lost],
            [preview, lost],
            [previewDiscard, lost],
            [create, 'Connection lost. Press again to check; Books will not create it twice.'],
            [discard, 'Connection lost. Press again to check; Books will not discard it twice.'],
        ] as const;
        for (const [send, error] of cases) {
            fetch.mockRejectedValueOnce(new TypeError('Failed to fetch'));
            expect(await send()).toEqual({ error });
        }
        for (const [send, error] of cases.slice(1)) {
            fetch.mockResolvedValueOnce(new Response('{"kind":"draft_jour'));
            expect(await send()).toEqual({ error });
        }
        const receipt = {
            kind: 'draft_journal_receipt',
            operation: 'journals.create_draft',
            status: 'created_draft',
            receipt_id: crypto.randomUUID(),
            review_id: review,
            journal_id: crypto.randomUUID(),
            posted_impact: '0.00',
            currency: 'PHP',
            replayed: true,
            can_discard: true,
            href: '/w/demo/transactions/1',
        };
        fetch.mockResolvedValueOnce(Response.json(receipt));
        expect(await create()).toEqual({ receipt });
    });
});

describe('Signed out or over the limit', () => {
    const { thread, turn } = req;
    const { signal } = new AbortController();
    const question = { thread, turn, message: { kind: 'question' as const, question: 'Activity' } };
    const plan = { thread, turn, started: true, steps: [] };
    const review = { action_id: id, nonce: 'nonce', expires_at: new Date(Date.now() + 300_000).toISOString() };
    const query = { thread, turn, ...period, measure: 'net_activity' as const, groupBy: [] };
    const draft = { entry_date: period.from, description: 'Rent', lines: [] };

    it.each([
        ['a question', () => readQuestion('demo', question, signal), 'You no longer have access to this activity.'],
        ['guided chat', () => readActivity('demo', req, signal), 'You no longer have access to this activity.'],
        ['a plan', () => runWorkflow('demo', plan, signal), 'You don’t have access to run this workflow.'],
        [
            'a decision',
            () => submitReview('demo', req, review as ServerReview, 'approve', signal),
            'Books couldn’t confirm this decision. Ask again for a new review.',
        ],
        [
            'Explore ledger',
            () => runExploratoryQuery('demo', query, signal),
            'You do not have access to exploratory ledger queries.',
        ],
        [
            'a draft preview',
            () => previewDraftJournal('demo', draft, signal),
            'You are not permitted to preview draft journals.',
        ],
        ['a draft approval', () => approveDraftJournalPreview('demo', id, 'nonce', signal), 'Server words'],
        ['a discard preview', () => previewDiscardDraftJournal('demo', id, signal), 'Server words'],
        ['a discard approval', () => approveDiscardDraftJournal('demo', id, 'nonce', signal), 'Server words'],
    ])('is told apart from a missing permission by %s', async (_, send, forbidden) => {
        using fetch = vi.spyOn(globalThis, 'fetch');
        const refused = (status: number, headers?: HeadersInit) => {
            fetch.mockResolvedValueOnce(Response.json({ message: 'Server words' }, { status, headers }));
            return send();
        };
        const signedOut = { error: 'You are signed out. Sign in again.' };
        expect(await refused(401)).toEqual(signedOut);
        expect(await refused(403, { 'X-CSRF-Error': 'token-mismatch' })).toEqual(signedOut);
        expect(await refused(429)).toEqual({ error: 'Too many requests. Try again in a minute.' });
        expect(await refused(403)).toEqual({ error: forbidden });
    });
});
