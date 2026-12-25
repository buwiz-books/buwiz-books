import { afterEach, describe, expect, it, vi } from 'vitest';
import { applyInlineEdits, describeUpdate } from './inlineEdits';

function edit(rowId: string, change: object) {
    return { rowId, line_account_id: 'supplies', ...change };
}

function answers(...results: Array<object | Error>) {
    const sent: unknown[] = [];
    vi.stubGlobal(
        'fetch',
        vi.fn(async (_url: string, init: RequestInit) => {
            sent.push(JSON.parse(init.body as string));
            const result = results.shift();
            if (result instanceof Error) throw result;
            return new Response(JSON.stringify(result));
        }),
    );
    return sent;
}

afterEach(() => vi.unstubAllGlobals());

describe('applyInlineEdits', () => {
    const edits = Object.fromEntries(
        ['one', 'two', 'three', 'four'].map((id) => [id, edit(id, { account_id: 'rent' })]),
    );

    it('keeps only the edits open that were not saved when the connection ends', async () => {
        const sent = answers({ updated_count: 1 }, { updated_count: 1 }, new TypeError('Failed to fetch'));

        await expect(applyInlineEdits('/batch', edits)).resolves.toEqual({
            updated: 2,
            unchanged: 0,
            errors: ['Could not reach the server. Check your connection and try again.'],
            remaining: { three: edits.three, four: edits.four },
        });
        expect(sent).toHaveLength(3);
    });

    it('goes on after an edit that the server refuses', async () => {
        const refused = { updated_count: 0, errors: [{ id: 'one', message: 'The period is closed' }] };
        answers(refused, { updated_count: 1 }, { updated_count: 1 }, { updated_count: 1 });

        await expect(applyInlineEdits('/batch', edits)).resolves.toEqual({
            updated: 3,
            unchanged: 0,
            errors: ['The period is closed'],
            remaining: { one: edits.one },
        });
    });

    it('counts the entries that already had the values', async () => {
        answers({ updated_count: 0, unchanged_count: 1 });

        await expect(applyInlineEdits('/batch', { one: edits.one })).resolves.toEqual({
            updated: 0,
            unchanged: 1,
            errors: [],
            remaining: {},
        });
    });

    it('sends the edits of a department before those that replace an entry', async () => {
        const sent = answers({ updated_count: 1 }, { updated_count: 1 });
        await applyInlineEdits('/batch', {
            category: edit('one', { account_id: 'rent' }),
            department: edit('one', { department_id: 'sales' }),
        });

        expect(sent).toEqual([
            { ids: ['one'], updates: { department_id: 'sales' }, line_account_id: 'supplies' },
            { ids: ['one'], updates: { account_id: 'rent' }, line_account_id: 'supplies' },
        ]);
    });
});

it('says when the entries already had the values', () => {
    expect(describeUpdate({ updated_count: 2, unchanged_count: 1 })).toBe('Updated 2 transactions.');
    expect(describeUpdate({ updated_count: 0, unchanged_count: 3 })).toBe(
        'The selected transactions already have these values.',
    );
});
