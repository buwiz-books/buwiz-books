import { describe, it, expect, vi } from 'vitest';
import { checkedActivity, metric, sourcePath, type ActivityRequest } from './activity';
import { parseReply } from './catalog';
import { newThread, ask, enqueueActivity, enqueue, finish, history } from './threads';

const id = crypto.randomUUID();
const period = { from: '2026-12-01', to: '2026-12-31' };
const req: ActivityRequest = {
    thread: crypto.randomUUID(),
    turn: crypto.randomUUID(),
    draft: {
        operation: 'ledger.account_activity',
        tags: [
            { name: 'account', label: 'Cash', value: { id } },
            { name: 'period', label: 'December', value: { mode: 'month', month: 12, year: 2026 }, ranges: [period] },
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
    operation: req.draft.operation,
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
            expect(reply.metric).toEqual(result);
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
});
