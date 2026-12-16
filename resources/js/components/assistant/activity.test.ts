import { describe, it, expect, vi } from 'vitest';
import { cancelQuestion, checkedActivity, metric, questionView, sourcePath, type ActivityRequest } from './activity';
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
});
