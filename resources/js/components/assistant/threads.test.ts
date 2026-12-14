import { describe, expect, it } from 'vitest';
import { changed, type ContextItem } from './api';
import { editSingleLine, enqueue, finish, history, newThread, singleLine, stop } from './threads';
import { ledgerItem } from '@/components/transactions/assistant';
import type { LedgerRowData } from '@/types/books';

const item: ContextItem = {
    id: 'draft:jl-1:debit',
    kind: 'Field',
    label: 'Line 1 · debit',
    hint: 'Local only',
    data: { value: '1.23456789' },
};
const available = new Map([[item.id, item]]);

describe('Collapsed composer', () => {
    it('projects one line and preserves untouched breaks across edits', () => {
        const draft = 'one\ntwo\nthree';
        expect(singleLine(draft)).toBe('one two three');
        expect(editSingleLine(draft, 'one xx three', 6)).toBe('one\nxx\nthree');
        expect(editSingleLine(draft, 'onetwo three', 3)).toBe('onetwo\nthree');
        expect(editSingleLine(draft, 'a one two three', 2)).toBe('a one\ntwo\nthree');
        expect(editSingleLine(draft, '', 0)).toBe('');
    });
});

describe('Assistant snapshots', () => {
    it('blocks changed or missing values unless the user keeps the snapshot', () => {
        const draft = { ...newThread(1), items: [item], draft: 'Explain this' };
        const latest = { ...item, data: { value: '2.00' } };
        expect(changed(item, latest)).toBe(true);
        expect(enqueue(draft, new Map([[item.id, latest]]))).toBe(draft);
        expect(enqueue(draft, new Map())).toBe(draft);
        const sent = enqueue({ ...draft, items: [{ ...item, keep: true }] }, new Map());
        expect(sent.queue[0]).toEqual({
            question: 'Explain this',
            context: [{ kind: 'Field', label: 'Line 1 · debit', data: { value: '1.23456789' } }],
            images: [],
        });
        expect(sent.items).toEqual([]);
    });

    it('distinguishes account views of the same journal and preserves both currencies', () => {
        const row = {
            id: 'journal',
            entry_number: 'JE-1',
            currency_code: 'USD',
            debit: '53.50000000',
            credit: '0',
            foreign_debit: '1.00',
            line_count: 2,
        } as LedgerRowData;
        const a = ledgerItem('1', 'Cash', row, 'PHP');
        const b = ledgerItem('2', 'Sales', { ...row, debit: '0', credit: row.debit }, 'PHP');
        expect(a.id).not.toBe(b.id);
        expect(a.data).toMatchObject({
            account: 'Cash',
            currency: 'PHP',
            transaction_currency: 'USD',
            debit: row.debit,
        });
        expect(b.data).toMatchObject({ account: 'Sales', credit: row.debit });
    });
});

describe('Thread ownership', () => {
    it('preserves an oversized dictated draft and attachments until shortened', () => {
        const t = { ...newThread(1), draft: 'a'.repeat(4001), items: [item], images: ['photo'] };
        expect(enqueue(t, available)).toBe(t);
        expect(enqueue({ ...t, draft: t.draft.slice(1) }, available).queue).toHaveLength(1);
    });

    it('keeps the active request stable while queuing and typing, and ignores late or out-of-order completions', () => {
        const first = enqueue({ ...newThread(1), items: [item], draft: 'Explain' }, available);
        const second = enqueue({ ...first, draft: 'Check again' }, available);
        expect(second.queue[0]).toBe(first.queue[0]);
        expect(finish(second, second.queue[1], { answer: 'early' })).toBe(second);
        const result = finish({ ...second, draft: 'Next' }, first.queue[0], { answer: 'ok' });
        expect(result.draft).toBe('Next');
        expect(result.queue).toEqual([second.queue[1]]);
        expect(result.unread).toBe(true);
        expect(history(result)[0].context[0].data.value).toBe('1.23456789');
        const stopped = stop(second);
        expect(stopped.queue).toEqual([]);
        expect(finish(stopped, first.queue[0], { answer: 'late' })).toBe(stopped);
        expect(history(stopped)).toEqual([]);
        expect(history(newThread(2))).toEqual([]);
        expect(history(result)).toHaveLength(1);
    });

    it('sends only the latest four successful bounded turns without images or model metadata', () => {
        let t = newThread(1);
        for (let i = 0; i < 6; i++) {
            t = enqueue({ ...t, draft: `Q${i}`, images: ['image'] }, available);
            t = finish(t, t.queue[0], { answer: i === 5 ? '界'.repeat(6000) : 'A', model: 'model' });
        }
        expect(history(t)).toEqual([1, 2, 3, 4].map((i) => ({ question: `Q${i}`, context: [], answer: 'A' })));
    });
});
