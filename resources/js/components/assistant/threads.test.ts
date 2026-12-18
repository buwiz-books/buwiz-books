import { describe, expect, it, vi } from 'vitest';
import { changed, type ContextItem } from './api';
import {
    ask,
    assistantBadgeSummary,
    canSend,
    chooseRead,
    chooseSource,
    enqueue,
    finish,
    history,
    newThread,
    stop,
} from './threads';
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
            revisions: [undefined],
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
    it('preserves the original unsaved Reference revision for draft proposals only', () => {
        const field = {
            ...item,
            kind: 'Draft field',
            label: 'Reference',
            revision: Symbol(),
            data: { status: 'unsaved draft', value: 'Old' },
        };
        for (const draft of ['Change the draft reference', 'Please suggest a new reference']) {
            const queued = enqueue({ ...newThread(1), draft, items: [field] }, new Map([[field.id, field]]));
            const t = chooseSource(queued, queued.queue[0], 'attachment');
            const answer = '```books\n{"type":"Approval","field":"Reference","value":"New"}\n```';
            const message = finish(t, t.queue[0], { answer }).messages[0];
            expect(message.card).toEqual({ type: 'Approval', field: 'Reference', value: 'New' });
            expect(message.revisions).toEqual([field.revision]);
        }
    });
    it('does not treat an unsaved description as a request for draft activity', async () => {
        const field = {
            ...item,
            kind: 'Draft field',
            label: 'Description',
            revision: Symbol(),
            data: { status: 'unsaved draft', value: 'Rent' },
        };
        const post = vi
            .spyOn(globalThis, 'fetch')
            .mockImplementation(async () => Response.json({ answer: 'Suggestion' }));
        const send = (draft: string) =>
            ask(
                'demo',
                enqueue({ ...newThread(1), draft, items: [field] }, new Map([[field.id, field]])),
                new AbortController().signal,
            );
        try {
            expect(await send('Change the draft description')).toHaveProperty('answer');
            expect(await send('Find typos in this draft description and suggest a replacement.')).toHaveProperty(
                'answer',
            );
            expect(await send('Show draft activity')).toHaveProperty('error');
            expect(await send('Find drafts for Cash')).toHaveProperty('error');
            expect(post).toHaveBeenCalledTimes(2);
        } finally {
            post.mockRestore();
        }
    });
    it('sends only document-local comparisons of invoice totals and lines to vision', async () => {
        const post = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => Response.json({ answer: 'Invoice' }));
        const send = (draft: string) =>
            ask(
                'demo',
                enqueue({ ...newThread(1), draft, images: ['photo'] }, available),
                new AbortController().signal,
            );
        try {
            for (const question of [
                'Does the total shown on this invoice match the line items?',
                'Do the line items match the printed invoice total?',
                'Compare the invoice total against its line items.',
            ]) {
                expect(await send(question)).toHaveProperty('answer', 'Invoice');
                const body = post.mock.lastCall?.[1]?.body;
                expect(typeof body === 'string' && JSON.parse(body)).toEqual({
                    question,
                    images: ['photo'],
                    context: [],
                    history: [],
                });
            }
            post.mockClear();
            for (const question of [
                'Does the total shown on this invoice match the line items in Cash?',
                'Does the invoice total match the posted line items?',
                'Compare the invoice total against its line items and the account balance.',
                'Do the line items in the ledger match the invoice total?',
                'Check the invoice total against the bank balance',
                'Does this receipt match a transaction in Checking?',
                'Reconcile this statement using transactions from my checking account',
                'Match this invoice with payments recorded in Savings',
                'Compare the attached invoice with my checking account transactions',
                'Does this receipt match any transactions?',
                'Compare the statement to the journal entries',
                'Check if the attached statement balance equals my checking account balance',
                'Does my checking account balance equal the amount on this statement?',
                'Is the statement balance the same as my account balance?',
                'As of December 31, did I pay the total shown on this invoice?',
                'Have we already paid this invoice?',
                'Was this invoice settled?',
                'Do I need to pay this invoice again?',
                'Has the payment for this invoice marked as paid cleared?',
            ]) {
                expect(await send(question)).toEqual({ error: 'Ask for activity separately from attachments.' });
            }
            expect(post).not.toHaveBeenCalled();
        } finally {
            post.mockRestore();
        }
    });
    it('holds unclear sources on the original turn and strips all context before a Books read', async () => {
        const post = vi
            .spyOn(globalThis, 'fetch')
            .mockImplementation(async () => Response.json({ answer: 'Unverified' }));
        const operation = 'ledger.account_activity';
        try {
            for (const draft of [
                'Which deposits are marked as cleared in the bank account?',
                'As of December 31, what is the balance on this statement?',
                'As of the month on this statement, what balance did Cash have?',
                'Which transactions are listed in this register screenshot?',
                'What is the balance?',
                'Did it go through?',
                'Compare the cash and card payments on this receipt',
                'Compare debit and credit transactions on the attached statement',
                'Does this statement show more than 10 transactions?',
                'Compare the transactions from this statement by date',
                'Compare transactions on page 1 with transactions on page 2 of this statement',
                'Verify my checking account balance using only the attached statement',
                'Using just this statement, verify the checking account balance',
                'Compare the transactions shown on this statement with each other',
                'Compare the account numbers printed on these statements',
                'What did we earn in March?',
            ]) {
                const thread = enqueue({ ...newThread(1), draft, images: ['photo'], items: [item] }, available);
                const turn = thread.queue[0];
                expect(turn.source?.kind).toBe('choose');
                expect(await ask('demo', thread, new AbortController().signal)).toHaveProperty('error');
                expect(chooseSource(stop(thread), turn, 'attachment').queue).toEqual([]);
                expect(chooseSource(newThread(2), turn, 'books').queue).toEqual([]);
                expect(post).not.toHaveBeenCalled();

                const books = chooseSource(thread, turn, 'books');
                expect(chooseRead(books, books.queue[0], operation, [])).toBe(books);
                expect(chooseSource(books, turn, 'attachment')).toBe(books);
                const ready = chooseRead(books, books.queue[0], operation, [operation]);
                expect(ready.queue[0]).toMatchObject({ context: [], images: [] });
                await ask('demo', ready, new AbortController().signal);
                expect(JSON.parse(post.mock.calls[0][1]?.body as string)).toEqual({
                    version: 2,
                    thread: thread.reference,
                    turn: turn.source?.id,
                    message: { kind: 'operation', operation, metric_version: 1, fields: {} },
                });
                post.mockClear();

                const attachment = chooseSource(thread, turn, 'attachment');
                const reply = await ask('demo', attachment, new AbortController().signal);
                expect(JSON.parse(post.mock.calls[0][1]?.body as string)).toEqual({
                    question: draft,
                    context: turn.context,
                    images: ['photo'],
                    history: [],
                });
                const done = finish(attachment, attachment.queue[0], reply);
                expect(done.messages[0].card).toBeUndefined();
                expect(history(done)).toEqual([]);
                post.mockClear();
            }
        } finally {
            post.mockRestore();
        }
    });
    it('permits reading printed amounts but keeps verified activity separate from vision', async () => {
        const post = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => Response.json({ answer: 'Invoice' }));
        const send = (draft: string, readAttachment = false) => {
            const t = enqueue({ ...newThread(1), draft, images: ['photo'] }, available);
            return ask(
                'demo',
                readAttachment ? chooseSource(t, t.queue[0], 'attachment') : t,
                new AbortController().signal,
            );
        };
        try {
            expect(await send('What total is printed on this invoice?')).toHaveProperty('answer');
            expect(await send('Compare the printed total to account activity')).toHaveProperty('error');
            expect(await send('Compare these two invoices')).toHaveProperty('answer');
            expect(await send('Read the January closing balance for Cash')).toHaveProperty('error');
            expect(await send('List draft transactions for Cash')).toHaveProperty('error');
            expect(await send('Find the draft for this invoice.')).toHaveProperty('error');
            expect(await send('Read the account balance shown on this statement', true)).toHaveProperty('answer');
            expect(await send('Compare this invoice with what we spent last month')).toHaveProperty('error');
            expect(await send('Does the balance on this statement match the Cash account balance?')).toHaveProperty(
                'error',
            );
            expect(await send('Show posted account activity on this statement')).toHaveProperty('error');
            for (const question of [
                'What is the total on the invoice I attached?',
                'What is the total with tax on this invoice?',
                'What is the total for parts on this invoice?',
                'What is the total balance shown on this statement?',
                'What balance does this statement show as of December 31?',
                'As of December 31 what balance does this statement show?',
                'As of December 31, what balance does this statement show?',
                'What is the balance this statement shows as of December 31?',
                'Is this invoice marked paid?',
                'What balance does this statement show as of 31 December 2025?',
                'Is this invoice marked as paid?',
                'What date do I need to pay this invoice by?',
                'What is this invoice’s total?',
                'What is the printed total excluding VAT on this invoice?',
                'On this statement as of December 31, 2025, what balance is shown?',
                'When do we need to pay this invoice?',
                'Which checks are marked as cleared on this statement?',
                'As of month-end, what balance does this statement show?',
            ])
                expect(await send(question, true)).toHaveProperty('answer');
            expect(await send('What is the closing balance for Cash as of the date on this invoice?')).toHaveProperty(
                'error',
            );
            expect(await send('What is the balance as of the date on this statement?')).toHaveProperty('error');
            expect(await send('What is the balance as of the date printed on this invoice?')).toHaveProperty('error');
            expect(await send('What was the Cash balance as of the date this statement shows?')).toHaveProperty(
                'error',
            );
            expect(await send('As of the date this statement shows, what is the Cash balance?')).toHaveProperty(
                'error',
            );
            expect(await send('What was the Cash balance as of December 31 excluding this invoice?')).toHaveProperty(
                'error',
            );
            expect(await send('Is this invoice marked as paid and did I pay it?')).toHaveProperty('error');
            expect(
                await send('Read the balance on this statement as of December 31, find it in the register.'),
            ).toHaveProperty('error');
            expect(post).toHaveBeenCalledTimes(21);
        } finally {
            post.mockRestore();
        }
    });
    it('keeps navigation help in chat, never falling back to chat for a calculation', () => {
        const route = (draft: string) => enqueue({ ...newThread(1), draft }, available).queue[0].request;
        expect(route('Where do I find the trial balance?')).toBeUndefined();
        expect(route('Where do I find transactions for Cash?')).toBeUndefined();
        expect(route('Where do I find transactions for Cash and show the balance?')).toBeDefined();
        expect(route('How do I export a report?')).toBeUndefined();
        expect(route('How do I export a report, please?')).toBeUndefined();
        expect(route('Explain what the account activity for Cash was in January, please')).toBeDefined();
        expect(route('Explain what the account activity for Cash in January is')).toBeDefined();
        expect(route('Explain what account activity means')).toBeUndefined();
        expect(route('Explain what a trial balance is')).toBeUndefined();
        expect(route('Explain how the trial balance works')).toBeUndefined();
        expect(route('What is our trial balance?')).toBeDefined();
        expect(route('Where do I find the ledger and how much was spent?')).toBeDefined();
        expect(route('Where can I find account activity, can you show category activity for Travel?')).toBeDefined();
    });
    it('keeps slash drafts and attachments local, even without a catalog', async () => {
        const request = vi.spyOn(globalThis, 'fetch').mockRejectedValue(new Error('unexpected chat request'));
        try {
            for (const draft of ['/activity Cash', '  /migration', '/unknown', '!category', '  !']) {
                const t = { ...newThread(1), draft, items: [item], images: ['photo'] };
                expect(canSend(draft)).toBe(false);
                expect(enqueue(t, available)).toBe(t);
                const queue = [{ question: draft, context: [item], images: t.images }];
                expect(await ask('demo', { ...t, queue }, new AbortController().signal)).toHaveProperty('error');
            }
            expect(request).not.toHaveBeenCalled();
            expect(canSend('Explain /activity')).toBe(true);
        } finally {
            request.mockRestore();
        }
    });

    it('captures applied scope per turn, never forwarding it to ordinary chat or history', async () => {
        const filter = { q: 'original' };
        const t = enqueue({ ...newThread(1), draft: 'Hi' }, available, { page: 'ledger', filter });
        filter.q = 'pending';
        expect(t.queue[0].view).toEqual({ page: 'ledger', filter: { q: 'original' } });
        const request = vi.spyOn(globalThis, 'fetch').mockResolvedValue(Response.json({ answer: 'Hello' }));
        try {
            const result = await ask('demo', t, new AbortController().signal);
            expect(JSON.parse(request.mock.calls[0][1]?.body as string)).not.toHaveProperty('view');
            expect(history(finish(t, t.queue[0], result))[0]).not.toHaveProperty('view');
        } finally {
            request.mockRestore();
        }
    });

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

    it('summarizes navbar running/ready counts without revealing answer text', () => {
        expect(assistantBadgeSummary(0, 0)).toBeNull();
        expect(assistantBadgeSummary(-1, 0)).toBeNull();
        expect(assistantBadgeSummary(1, 0)).toEqual({ count: '1', state: 'running', label: '1 running' });
        expect(assistantBadgeSummary(0, 2)).toEqual({ count: '2', state: 'ready', label: '2 ready' });
        expect(assistantBadgeSummary(2, 3)).toEqual({ count: '2', state: 'running', label: '2 running, 3 ready' });
        expect(assistantBadgeSummary(12, 0)).toEqual({ count: '9+', state: 'running', label: '12 running' });
    });
});
