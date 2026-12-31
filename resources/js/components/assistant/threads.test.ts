import { describe, expect, it, vi } from 'vitest';
import { changed, type ContextItem } from './api';
import {
    addReply,
    ask,
    assistantBadgeSummary,
    canPutBack,
    canRename,
    canSend,
    chooseRead,
    chooseSource,
    decide,
    dropThread,
    enqueue,
    finish,
    formDefaults,
    history,
    newThread,
    openThread,
    pickThread,
    previewReply,
    putBack,
    queryReply,
    readControl,
    shownError,
    readStatus,
    removeSaved,
    replyToRead,
    sourceNote,
    spokenProblem,
    spokenProblems,
    spokenReply,
    stop,
    updateThread,
    type Thread,
} from './threads';
import type { Metric, QueryResult } from './activity';
import contract from './contract.json';
import { parseOperations } from './operations';
import { ledgerItem } from '@/components/transactions/assistant';
import { AI_DAY_IS_USED } from '@/types/ai';
import type { LedgerRowData } from '@/types/books';

const item: ContextItem = {
    id: 'draft:jl-1:debit',
    kind: 'Field',
    label: 'Line 1 · debit',
    hint: 'Local only',
    data: { value: '1.23456789' },
};
const available = new Map([[item.id, item]]);
const operations = parseOperations(contract.listed);
const accountActivity = operations.find((op) => op.id === 'ledger.account_activity')!;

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
            items: [{ ...item, keep: true }],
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
                expect(chooseRead(books, books.queue[0], accountActivity, [])).toBe(books);
                expect(chooseSource(books, turn, 'attachment')).toBe(books);
                const ready = chooseRead(books, books.queue[0], accountActivity, [operation]);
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

    it('puts a failed attachment question back in an empty composer, never over new text', () => {
        const queued = enqueue({ ...newThread(1), draft: 'Explain', items: [item], images: ['photo'] }, available);
        const sent = chooseSource(queued, queued.queue[0], 'attachment');
        const failed = finish(sent, sent.queue[0], { error: 'The AI provider is busy.' });
        expect(failed).toMatchObject({ draft: 'Explain', items: [item], images: ['photo'], queue: [] });
        expect(failed.messages[0]).toMatchObject({ question: 'Explain', imageCount: 1 });
        expect(finish({ ...sent, draft: 'Next' }, sent.queue[0], { error: 'Busy' })).toMatchObject({
            draft: 'Next',
            items: [],
            images: [],
        });
        expect(finish({ ...sent, images: ['new'] }, sent.queue[0], { error: 'Busy' })).toMatchObject({
            draft: '',
            images: ['new'],
        });
        expect(finish(sent, sent.queue[0], { answer: 'Rent' })).toMatchObject({ draft: '', items: [], images: [] });
        const plain = enqueue({ ...newThread(1), draft: 'Hi' }, available);
        expect(finish(plain, plain.queue[0], { error: 'Busy' }).draft).toBe('');
    });

    it('starts no read that needs an earlier result or a query plan', () => {
        const asked = enqueue({ ...newThread(1), draft: 'What is the balance?', images: ['photo'] }, available);
        const books = chooseSource(asked, asked.queue[0], 'books');
        const runnable = operations.map((op) => op.id);
        const started = operations.filter((op) => chooseRead(books, books.queue[0], op, runnable) !== books);
        const ids = started.map((op) => op.id);
        expect(ids).toContain('reports.profit_and_loss');
        for (const id of ['analysis.compare', 'analysis.breakdown', 'codemode.query']) expect(ids).not.toContain(id);
    });

    it('puts attachments that were set aside for a Books read back when it fails, and never sends them', async () => {
        const operation = 'ledger.account_activity';
        const asked = enqueue(
            { ...newThread(1), draft: 'What is the balance?', items: [item], images: ['a', 'b'] },
            available,
        );
        const books = chooseSource(asked, asked.queue[0], 'books');
        const whole = { draft: 'What is the balance?', items: [item], images: ['a', 'b'], queue: [] };
        const dismissed = finish(books, books.queue[0], { error: 'Dismissed' });
        expect(dismissed).toMatchObject(whole);
        expect(dismissed.messages[0]).toMatchObject({ context: [], imageCount: 0 });

        const read = chooseRead(books, books.queue[0], accountActivity, [operation]);
        const post = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => Response.json({}));
        try {
            await ask('demo', read, new AbortController().signal);
            expect(JSON.stringify(post.mock.calls)).not.toMatch(/1\.23456789|images|kept/);
        } finally {
            post.mockRestore();
        }
        expect(finish(read, read.queue[0], { error: 'You no longer have access.' })).toMatchObject(whole);
        const lost = finish(read, read.queue[0], { error: 'Connection lost. Try again.', retryable: true });
        expect(lost).toMatchObject({ draft: '', items: [], images: [] });
        expect(readControl(lost, lost.messages[0], [operation])).toBe('Retry');
        expect(putBack(lost, lost.messages[0])).toMatchObject(whole);
        expect(finish(read, read.queue[0], { readings: [{} as Metric] }).messages[0].kept).toBeUndefined();
    });

    it('keeps the attachments of a failed question until the composer is empty', () => {
        let t = enqueue({ ...newThread(1), draft: 'Explain this receipt', images: ['a'] }, available);
        t = enqueue({ ...t, draft: 'Read this invoice', items: [item], images: ['b'] }, available);
        t = finish(t, t.queue[0], { error: 'Busy' });
        t = finish(t, t.queue[0], { error: 'Busy' });
        expect(t).toMatchObject({ draft: 'Explain this receipt', images: ['a'], queue: [] });
        const [first, second] = t.messages;
        expect(canPutBack(t, second)).toBe(false);
        expect(putBack(t, second)).toBe(t);

        const emptied = { ...t, draft: '', images: [] };
        expect(canPutBack(emptied, first)).toBe(false);
        expect(canPutBack(emptied, second)).toBe(true);
        const back = putBack(emptied, second);
        expect(back).toMatchObject({ draft: 'Read this invoice', items: [item], images: ['b'] });
        expect(canPutBack({ ...back, draft: '', items: [], images: [] }, back.messages[1])).toBe(false);
        expect(putBack(back, second)).toBe(back);
    });

    it('leaves the composer alone while new pictures are prepared for it', () => {
        const four = ['a', 'b', 'c', 'd'];
        const sent = enqueue({ ...newThread(1), draft: 'Explain', images: four }, available);
        const failed = finish({ ...sent, preparing: true }, sent.queue[0], { error: 'Busy' });
        expect(failed).toMatchObject({ draft: '', images: [] });
        expect(putBack(failed, failed.messages[0])).toBe(failed);
        const ready = { ...failed, preparing: false, images: ['e'] };
        expect(putBack(ready, ready.messages[0])).toBe(ready);
        expect(putBack({ ...ready, images: [] }, ready.messages[0]).images).toEqual(four);
    });

    it('names the cause when a question is refused', async () => {
        const post = vi.spyOn(globalThis, 'fetch');
        const refused = (status: number, headers?: HeadersInit) => {
            post.mockResolvedValueOnce(new Response(null, { status, headers }));
            return ask('demo', enqueue({ ...newThread(1), draft: 'Hi' }, available), new AbortController().signal);
        };
        try {
            const signedOut = { error: 'You are signed out. Sign in again.' };
            expect(await refused(401)).toEqual(signedOut);
            expect(await refused(403, { 'X-CSRF-Error': 'token-mismatch' })).toEqual(signedOut);
            expect(await refused(403)).toEqual({
                error: 'Could not send. Check your workspace access and try again.',
            });
            expect(await refused(429)).toEqual({ error: 'Too many requests. Try again in a minute.' });
            expect(await refused(503)).toEqual({ error: 'Books could not answer in time. Try again.' });
        } finally {
            post.mockRestore();
        }
    });

    it('keeps with an answer that the model did not finish it', async () => {
        using post = vi.spyOn(globalThis, 'fetch');
        const asked = enqueue({ ...newThread(1), draft: 'Hi' }, available);
        const answered = async (extra: object) => {
            post.mockResolvedValueOnce(Response.json({ answer: 'First, open', model: 'model', ...extra }));
            const done = finish(asked, asked.queue[0], await ask('demo', asked, new AbortController().signal));
            expect(done.messages[0]).toMatchObject({ answer: 'First, open', text: 'First, open', model: 'model' });
            return done.messages[0].truncated;
        };
        expect(await answered({ truncated: true })).toBe(true);
        expect(await answered({ truncated: false })).toBeFalsy();
        expect(await answered({})).toBeFalsy();
    });

    it('shows no unfinished card of a cut-off answer, with or without an attachment', () => {
        const answer = 'First, open\n```books\n{"type":"Choice","quest';
        const asked = enqueue({ ...newThread(1), draft: 'Hi' }, available);
        for (const source of [undefined, { kind: 'attachment' as const, id: 'source' }]) {
            const turn = { ...asked.queue[0], source };
            const shown = (truncated: boolean) =>
                finish({ ...asked, queue: [turn] }, turn, { answer, truncated }).messages[0];
            expect(shown(true)).toMatchObject({ text: 'First, open', truncated: true });
            expect(shown(false).text).toBe(answer);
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
    ])('explains in chat why the AI gave no answer: %s', async (error, text) => {
        using post = vi.spyOn(globalThis, 'fetch');
        post.mockResolvedValueOnce(Response.json({ error }));
        const asked = enqueue({ ...newThread(1), draft: 'Hi' }, available);
        const off = error === 'turned_off';
        const reply = await ask('demo', asked, new AbortController().signal);
        const setup = { unconfigured: 'text', turned_off: 'turned_off' }[error];
        expect(reply).toEqual({ error: text, setup, fallback: off || undefined });
        const done = finish(asked, asked.queue[0], reply);
        expect(readControl(done, done.messages[0], ['ledger.account_activity'])).toBe(
            off ? 'Use guided chat' : undefined,
        );
    });

    it('names guided chat only to a person who has it', async () => {
        using post = vi.spyOn(globalThis, 'fetch');
        const asked = enqueue({ ...newThread(1), draft: 'Hi' }, available);
        const refused = async (error: string) => {
            post.mockResolvedValueOnce(Response.json({ error }));
            const done = finish(asked, asked.queue[0], await ask('demo', asked, new AbortController().signal));
            return { done, message: done.messages[0] };
        };
        const { done, message } = await refused('turned_off');
        const off = 'AI chat is turned off for this workspace.';
        for (const managesAi of [true, false]) {
            expect(shownError(message, ['ledger.account_activity'], managesAi)).toBe(`${off} Guided chat still works.`);
            expect(shownError(message, [], managesAi)).toBe(off);
        }
        expect(readControl(done, message, [])).toBeUndefined();

        const missing = (await refused('unconfigured')).message;
        expect(shownError(missing, [], true)).toBe('Choose a text model in AI settings.');
        expect(shownError(missing, [], false)).toBe('Ask an admin to set a default text model in AI settings.');
    });

    it('marks every free chat answer as not verified, and no Books answer', () => {
        const asked = enqueue({ ...newThread(1), draft: 'Help' }, available);
        const choice =
            '```books\n{"type":"Choice","question":"Which report?","multiple":false,"options":["Cash flow","Balance sheet"]}\n```';
        const offered = finish(asked, asked.queue[0], { answer: choice });
        const picked = decide(offered, 0, 'Answered', 'Our March net income');
        const replied = finish(picked, picked.queue[0], { answer: 'It was 100.' });
        expect(replied.messages.map(sourceNote)).toEqual(Array(2).fill('AI answer · Not verified by Books'));

        const photo = enqueue({ ...newThread(1), draft: 'What is the balance?', images: ['photo'] }, available);
        const attachment = chooseSource(photo, photo.queue[0], 'attachment');
        expect(sourceNote(finish(attachment, attachment.queue[0], { answer: 'Rent' }).messages[0])).toBe(
            'Attachment only · Not verified by Books',
        );
        const books = enqueue({ ...newThread(1), draft: 'Activity for Cash' }, available);
        expect(sourceNote(finish(books, books.queue[0], { readings: [{} as Metric] }).messages[0])).toBeUndefined();
        expect(sourceNote(stop(asked).messages[0])).toBeUndefined();
    });

    it('names the real reason when spoken words are not sent', () => {
        const clear = { uploading: false, querying: false, stale: false };
        expect(spokenProblem('Activity for Cash', clear)).toBeUndefined();
        expect(spokenProblem('Activity for Cash', { ...clear, uploading: true })).toBe('upload');
        expect(spokenProblem('Activity for Cash', { ...clear, querying: true })).toBe('query');
        expect(spokenProblem('Activity for Cash', { ...clear, stale: true })).toBe('stale');
        expect(spokenProblem('/activity', clear)).toBe('command');
        expect(spokenProblem('a'.repeat(4001), clear)).toBe('length');
        expect(new Set(Object.values(spokenProblems)).size).toBe(5);
    });

    it('reads an answer aloud only when it is newer than the one already heard', () => {
        const answer = (thread: Thread, text: string) => {
            const asked = enqueue({ ...thread, draft: 'Hi' }, available);
            return finish(asked, asked.queue[0], { answer: text });
        };
        const old = answer(newThread(1), 'Old answer');
        const heard = spokenReply(old)?.key ?? '';
        expect(replyToRead(old, heard)).toBeUndefined();
        expect(replyToRead(enqueue({ ...old, draft: 'Hi' }, available), heard)).toBeUndefined();
        expect(replyToRead(answer(old, 'New answer'), heard)?.text).toBe('New answer');
        expect(replyToRead(answer(old, 'Old answer'), heard)?.text).toBe('Old answer');
        expect(replyToRead(newThread(2), '')).toBeUndefined();
        const failed = enqueue({ ...old, draft: 'Hi' }, available);
        expect(replyToRead(finish(failed, failed.queue[0], { error: 'Busy' }), heard)).toBeUndefined();

        const asked = enqueue({ ...newThread(1), draft: 'Profit' }, available);
        const reading = {
            operation: 'reports.profit_and_loss',
            currency: 'PHP',
            metrics: [{ net: '10.00' }],
        } as unknown as Metric;
        expect(replyToRead(finish(asked, asked.queue[0], { readings: [reading] }), '')?.text).toBe(
            'Profit & Loss: PHP 10.00',
        );
    });

    it('starts the forms on the workspace calendar, with empty text and amount', () => {
        expect(formDefaults({ today: '2027-02-10', fiscal_start: 1 })).toEqual({
            runYear: 2027,
            runMonth: 2,
            queryFrom: '2027-02-01',
            queryTo: '2027-02-10',
            draftDate: '2027-02-10',
            draftDescription: '',
            draftAmount: '',
        });
        expect(Object.values(formDefaults()).join('')).toBe('');
    });

    it('tells the user when a preview or a query loses its connection', async () => {
        const post = vi.spyOn(globalThis, 'fetch').mockRejectedValue(new TypeError('Failed to fetch'));
        const { signal } = new AbortController();
        const range = { from: '2027-02-01', to: '2027-02-10' };
        const query = { ...range, thread: 'a', turn: 'b', measure: 'net_activity', groupBy: [] } as const;
        const lost = { error: 'Connection lost. Try again.' };
        try {
            expect(
                await previewReply('demo', { entry_date: range.to, description: 'Rent', lines: [] }, signal),
            ).toEqual(lost);
            expect(await queryReply('demo', { ...query, groupBy: [] }, signal)).toEqual(lost);
            post.mockResolvedValueOnce(new Response(null, { status: 403 }));
            expect(
                await previewReply('demo', { entry_date: range.to, description: 'Rent', lines: [] }, signal),
            ).toEqual({ error: 'You are not permitted to preview draft journals.' });
        } finally {
            post.mockRestore();
        }
    });

    it('keeps the reference of a thread when a form reply arrives', () => {
        const preview = { error: 'Books could not validate this draft journal preview.' };
        const asked = enqueue({ ...newThread(1), draft: 'Activity for Cash' }, available);
        const replied = addReply(asked, 'Draft journal preview', preview, 'late');
        expect(replied.reference).toBe(asked.reference);
        expect(replied.queue).toBe(asked.queue);
        expect(replied.messages).toEqual([
            { ...preview, question: 'Draft journal preview', context: [], imageCount: 0 },
        ]);
        expect(addReply(newThread(1), 'Draft journal preview', preview).reference).toBeUndefined();
        expect(addReply(newThread(1), 'Exploratory query', {}, 'asked').reference).toBe('asked');
    });

    it('stops a plan and keeps each question that waits behind it', () => {
        const steps = [{ operation: 'reports.profit_and_loss', label: 'Profit & Loss', metric_version: 1 as const }];
        const workflow = { thread: 'a', turn: 'b', steps, started: true };
        const plan = { ...newThread(1), queue: [{ workflow, question: 'Run plan', context: [], images: [] }] };
        const stopped = stop(enqueue({ ...plan, draft: 'Activity for Cash' }, available));
        expect(stopped.queue).toEqual([]);
        expect(stopped.messages).toHaveLength(2);
        expect(stopped.messages[0]).toMatchObject({ question: 'Run plan', workflow: { status: 'cancelled' } });
        expect(stopped.messages[1]).toMatchObject({ question: 'Activity for Cash', error: 'Stopped' });
    });

    it('sends the last result with a follow-up that compares or breaks it down', () => {
        const reading = { scope: 'last-result' } as Metric;
        const asked = enqueue({ ...newThread(1), draft: 'Activity for Cash' }, available);
        const answered = finish(asked, asked.queue[0], { readings: [reading] });
        const sent = (draft: string) => enqueue({ ...answered, draft }, available).queue[0].request?.message;
        for (const draft of [
            'Why lower?',
            'Why is that lower?',
            'Why did this change?',
            'Compare periods',
            'Compare with last month',
            'What did change?',
            'What changed?',
            'Break down',
            'Show breakdown',
            'Show me the breakdown, please.',
            'Top contributors',
            'Who are the top contributors?',
        ])
            expect(sent(draft), draft).toMatchObject({ scope: 'last-result' });
    });

    it('sends no last result with a question that names its own record or period', () => {
        const asked = enqueue({ ...newThread(1), draft: 'Activity for Cash' }, available);
        const answered = finish(asked, asked.queue[0], { readings: [{ scope: 'last-result' } as Metric] });
        for (const draft of [
            'Account activity',
            'Activity for Change Fund',
            'Compare net income for October and November 2026',
            'Compare Cash in Bank for March and April',
            'How did rent change in March?',
            'Break down travel for March',
            'Top contributors to sales in March',
        ])
            expect(enqueue({ ...answered, draft }, available).queue[0].request?.message, draft).toMatchObject({
                kind: 'question',
                scope: undefined,
            });
    });

    it('removes only the saved thread from the present list', () => {
        const saved = { ...newThread(1), reference: 'saved' };
        const asking = enqueue({ ...newThread(2), draft: 'Hi' }, available);
        const answered = finish(asking, asking.queue[0], { answer: 'Hello' });
        const added = newThread(3);
        expect(removeSaved([saved, answered, added], 'saved', 9)).toEqual([answered, added]);
        expect(removeSaved([saved], 'saved', 9)).toEqual([newThread(9)]);
        expect(removeSaved([answered], 'saved', 9)).toEqual([answered]);
    });

    it('offers a rename only for a thread that is saved on the server', () => {
        const thread = enqueue({ ...newThread(1), draft: 'How do I export a report?' }, available);
        expect(thread.reference).toBeDefined();
        expect(canRename(thread, [{ id: 'other' }])).toBe(false);
        expect(canRename(thread, [{ id: 'other' }, { id: thread.reference! }])).toBe(true);
        expect(canRename(newThread(2), [{ id: 'other' }])).toBe(false);
    });

    it('delivers an answer to the thread that asked, also after a switch to another one', () => {
        const asking = enqueue({ ...newThread(1), draft: 'Hi' }, available);
        const other = { ...newThread(2), draft: 'Half a question' };
        const threads = updateThread([asking, other], 1, (t) => finish(t, asking.queue[0], { answer: 'Hello' }));
        expect(threads[0]).toMatchObject({ queue: [], unread: true, messages: [{ answer: 'Hello' }] });
        expect(pickThread(threads, 2)).toBe(other);
    });

    it('keeps a deleted thread away when its answer arrives late', () => {
        const asking = enqueue({ ...newThread(1), draft: 'Hi' }, available);
        const other = newThread(2);
        const late = (threads: Thread[]) =>
            updateThread(threads, 1, (t) => finish(t, asking.queue[0], { answer: 'Late' }));
        expect(late(dropThread([asking, other], 1, 9))).toEqual([other]);
        expect(late(dropThread([asking], 1, 9))).toEqual([newThread(9)]);
        expect(pickThread(dropThread([asking, other], 1, 9), 1)).toBe(other);
    });

    it('opens a saved thread once and always has a thread to show', () => {
        const first = { ...newThread(2), reference: 'saved' };
        const once = openThread([newThread(1)], first);
        const twice = openThread(once, { ...first, id: 3 });
        expect(twice).toEqual([newThread(1), first]);
        expect(pickThread(twice, 'saved')).toBe(first);
        expect(pickThread(twice, 2)).toBe(first);
        expect(pickThread(removeSaved(twice, 'saved', 9), 2)).toEqual(newThread(1));
    });

    it('heads a planned query as exploratory and only official readings as verified', () => {
        const asked = enqueue({ ...newThread(1), draft: 'What did we spend by month?' }, available);
        const status = (result: Parameters<typeof finish>[2]) =>
            readStatus(finish(asked, asked.queue[0], result).messages[0]);
        expect(asked.queue[0].request).toBeDefined();
        expect(status({ queryResult: {} as QueryResult })).toBe('Exploratory');
        expect(status({ readings: [{} as Metric] })).toBe('Verified');
        expect(status({ readings: [{} as Metric], decision: 'Approved' })).toBe('Approved · Verified');
        expect(status({ decision: 'Denied. No activity was read.' })).toBe('Denied');
        expect(status({ error: 'Books is temporarily unavailable.' })).toBe('Not completed');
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
