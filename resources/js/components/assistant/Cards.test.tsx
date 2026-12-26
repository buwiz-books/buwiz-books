import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import { BooksCard, ReviewCard, WorkflowChecklist } from './Cards';
import {
    cardActionRequest,
    cardForMetric,
    metric,
    queryResultSchema,
    workflowPlanRequest,
    workflowResult,
    type QueryResult,
} from './activity';
import { cancelWorkflowTurn, decide, enqueue, enqueueCardAction, finish, newThread, startWorkflow } from './threads';
import { draftApproval, parseReply } from './catalog';

const snapshots = [{ label: 'Cash', kind: 'Ledger row', data: { debit: '1.23000000', currency: 'PHP' } }];
function parse(value: unknown) {
    return parseReply('Check this\n```books\n' + JSON.stringify(value) + '\n```', snapshots);
}

describe('Books catalog', () => {
    it('shows the server read scope and expiry without rendering the challenge identifiers', () => {
        const review = {
            kind: 'approval_required' as const,
            version: 1 as const,
            operation: 'accounts.category_activity' as const,
            action_id: crypto.randomUUID(),
            nonce: 'x'.repeat(48),
            expires_at: '2026-12-17T00:01:05Z',
            effect: 'read_only' as const,
            record: { id: crypto.randomUUID(), label: 'Travel', detail: 'Expenses' },
            filter: { include_children: false },
            permission: 'draft_journals' as const,
            ranges: [{ from: '2026-12-01', to: '2026-12-31' }],
        };
        const html = renderToStaticMarkup(<ReviewCard review={review} respond={vi.fn()} dismiss={vi.fn()} />);
        for (const text of [
            'Read category activity?',
            'Travel',
            'Expenses',
            'This category only',
            'December 2026',
            'Draft journals',
            review.expires_at,
            'Approve',
            'Deny',
            'Dismiss',
            'No records will change',
        ])
            expect(html).toContain(text);
        expect(html).not.toContain(review.nonce);
        expect(html).not.toContain(review.action_id);
    });
    it('still shows the source row if a provider replies in prose alone', () => {
        const row = { ...snapshots[0], kind: 'Journal entry · account view' };
        expect(parseReply('Debit', [row]).card).toEqual({ type: 'Financial', index: 0 });
        expect(parseReply('Debit', [row, row]).card).toBeUndefined();
    });
    it('leaves out a card that the end of a cut-off answer left unfinished', () => {
        const open = 'Check this\n```books\n{"type":"Choice","quest';
        const whole = '```books\n{"type":"Financial","index":0}\n```';
        for (const answer of [open, 'Check this\n```books', 'Check this\r\n```books\r\n{}\r\n``'])
            expect(parseReply(answer, snapshots, true)).toEqual({ text: 'Check this' });
        expect(parseReply(open, snapshots)).toEqual({ text: open });
        expect(parseReply(`${whole}\n${open}`, snapshots, true)).toEqual({
            text: 'Check this',
            card: { type: 'Financial', index: 0 },
        });
        for (const answer of [`Check this\n${whole}\nThen`, 'Run\n```sh\nls'])
            expect(parseReply(answer, snapshots, true)).toEqual(parseReply(answer, snapshots));
        const row = { ...snapshots[0], kind: 'Journal entry · account view' };
        expect(parseReply(open, [row], true)).toEqual({ text: 'Check this' });
    });
    it('displays the original snapshot data, not model-defined figures', () => {
        const { text, card } = parse({ type: 'Financial', index: 0 });
        expect(text).toBe('Check this');
        const html = renderToStaticMarkup(<BooksCard card={card!} snapshots={snapshots} decide={vi.fn()} />);
        expect(html).toContain('1.23000000');
        expect(html).toContain('Cash');
    });
    it('restricts cards to the local schema and keeps invalid responses inert', () => {
        for (const value of [
            { type: 'Financial', index: 1 },
            { type: 'Financial', index: 0, amount: 1 },
            { type: 'Approval', field: 'Amount', value: '1' },
            { type: 'Approval', field: 'Reference', value: 'x', run: 'post' },
            { type: 'Choice', question: '?', multiple: false, options: ['a', 'a'] },
            { type: 'Choice', question: '?', multiple: true, options: [{ $state: '/key' }, 'b'] },
            { type: 'Button', on: { press: 'post' } },
            null,
        ])
            expect(parse(value).card).toBeUndefined();
    });
    it('explains net income with every part that is not zero', () => {
        const source = { slug: 'manila-trading', navigate: vi.fn() };
        const range = { from: '2026-12-01', to: '2026-12-31', count: 1, omitted: 0 };
        const read = {
            kind: 'result',
            metric_version: 1,
            scope: crypto.randomUUID(),
            as_of: '2026-12-31T00:00:00Z',
            currency: 'PHP',
            filter: { status: 'posted' },
        };
        const journals = [{ id: crypto.randomUUID(), number: 'JE-000010', date: '2026-12-10' }];
        const render = (value: unknown) =>
            renderToStaticMarkup(
                <BooksCard card={cardForMetric(metric.parse(value))} source={source} decide={vi.fn()} />,
            );
        const pnl = {
            ...range,
            journals,
            revenue: '100000.00',
            cost_of_revenue: '0',
            gross_profit: '100000.00',
            expenses: '60000.00',
            operating_income: '40000.00',
            other_income: '0.00000000',
            other_expenses: '15000.00',
            net_other_income: '-15000.00',
            net: '25000.00',
        };
        const report = (slice: object) =>
            render({ ...read, operation: 'reports.profit_and_loss', metrics: [{ ...pnl, ...slice }] });
        const html = report({});
        expect(html).toContain('<dt>Operating income</dt><dd>₱40,000.00</dd>');
        expect(html).toContain('<dt>Other income</dt><dd>₱0.00</dd>');
        expect(html).toContain('<dt>Other expenses</dt><dd>₱15,000.00</dd>');
        expect(html).toContain('JE-000010');
        const draft = report({ journals: [{ ...journals[0], number: null }] });
        expect(draft).toMatch(/Draft<span>2026-12-10/);
        const gain = report({
            other_income: '15000.00',
            other_expenses: '0',
            net_other_income: '15000.00',
            net: '55000.00',
        });
        expect(gain).toContain('<dt>Operating income</dt><dd>₱40,000.00</dd>');
        expect(gain).toContain('<dt>Other income</dt><dd>₱15,000.00</dd>');
        const plain = report({ other_expenses: '0', net_other_income: '0', net: '40000.00' });
        expect(plain).toContain('<dt>Expenses</dt>');
        expect(plain).not.toContain('Operating income');
        expect(plain).not.toContain('Other ');

        const period = { from: range.from, to: range.to, revenue: '100000', expenses: '60000', net: '25000', count: 1 };
        const comparison = (slice: object) =>
            render({
                ...read,
                operation: 'analysis.compare',
                target_operation: 'reports.profit_and_loss',
                metrics: [
                    {
                        ...range,
                        journals,
                        prior_from: '2026-11-01',
                        prior_to: '2026-11-30',
                        current: period,
                        previous: { ...period, from: '2026-11-01', to: '2026-11-30', net: '40000', count: 0 },
                        delta: '-15000',
                        revenue_delta: '0',
                        expenses_delta: '0',
                        percent: '-37.50',
                        current_count: 1,
                        previous_count: 0,
                        ...slice,
                    },
                ],
            });
        const other = comparison({ cost_of_revenue_delta: '0', net_other_income_delta: '-15000' });
        expect(other).toContain('<dt>Net other income change</dt><dd>-₱15,000.00</dd>');
        expect(other).not.toContain('Cost of revenue change');
        const cost = comparison({ cost_of_revenue_delta: '15000', net_other_income_delta: '0.00' });
        expect(cost).toContain('<dt>Cost of revenue change</dt><dd>+₱15,000.00</dd>');
        expect(cost).not.toContain('Net other income change');
        expect(comparison({})).not.toContain('Net other income change');
    });
    it.each([false, true])('renders selectable answers and a custom option (multiple=%s)', (multiple) => {
        const { card } = parse({ type: 'Choice', question: 'Which?', multiple, options: ['a', 'b'] });
        const html = renderToStaticMarkup(<BooksCard card={card!} decide={vi.fn()} />);
        expect(html).toContain(multiple ? 'checkbox' : 'radio');
        expect(html).toContain('Custom answer');
        expect(html).toContain('Dismiss');
    });
    it('renders Comparison, Breakdown, Ranking, and P&L cards with real action buttons (not Markdown)', () => {
        const runnable = [
            'ledger.account_activity',
            'accounts.category_activity',
            'reports.profit_and_loss',
            'ledger.largest_expense',
            'ledger.largest_journal',
            'analysis.compare',
            'analysis.breakdown',
        ];
        const source = { slug: 'manila-trading', navigate: vi.fn() };
        const onAction = vi.fn();
        const accountId = crypto.randomUUID();
        const j1 = crypto.randomUUID();
        const j2 = crypto.randomUUID();

        const accountMetric = metric.parse({
            kind: 'result',
            operation: 'ledger.account_activity',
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
                    count: 1,
                    omitted: 0,
                    journals: [{ id: j1, number: 'INV-000010', date: '2026-12-10' }],
                    net: '106550',
                    debit: '178500',
                    credit: '71950',
                    opening: '0',
                    closing: '106550',
                },
            ],
        });
        const acctHtml = renderToStaticMarkup(
            <BooksCard
                card={cardForMetric(accountMetric)}
                source={source}
                runnable={runnable}
                onAction={onAction}
                decide={vi.fn()}
            />,
        );
        expect(acctHtml).toContain('>Compare</button>');
        expect(acctHtml).toContain('>Break down</button>');
        expect(acctHtml).toContain('>Include drafts</button>');
        expect(acctHtml).toContain('>Open source</a>');

        const multiPeriod = metric.parse({
            ...accountMetric,
            metrics: [
                accountMetric.metrics[0],
                {
                    ...accountMetric.metrics[0],
                    from: '2026-11-01',
                    to: '2026-11-14',
                    count: 1,
                    omitted: 0,
                    journals: [{ id: j2, number: 'INV-000005', date: '2026-11-08' }],
                },
            ],
        });
        const multiHtml = renderToStaticMarkup(
            <BooksCard
                card={cardForMetric(multiPeriod)}
                source={source}
                runnable={runnable}
                onAction={onAction}
                decide={vi.fn()}
            />,
        );
        expect(multiHtml).toContain('date_from=2026-12-01&amp;date_to=2026-12-14');
        expect(multiHtml).toContain('date_from=2026-11-01&amp;date_to=2026-11-14');

        const cmpMetric = metric.parse({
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
        const cmpHtml = renderToStaticMarkup(
            <BooksCard
                card={cardForMetric(cmpMetric)}
                source={source}
                runnable={runnable}
                onAction={onAction}
                decide={vi.fn()}
            />,
        );
        expect(cmpHtml).toContain('ba-comparison');
        expect(cmpHtml).toContain('68,970');
        expect(cmpHtml).toContain('-39.29%');
        expect(cmpHtml).toContain('>Break down</button>');
        expect(cmpHtml).toContain('>Include drafts</button>');
        expect(cmpHtml).toContain('>Open source</a>');
        expect(cmpHtml).toContain('>Prior source</a>');

        const bdMetric = metric.parse({
            kind: 'result',
            operation: 'analysis.breakdown',
            target_operation: 'reports.profit_and_loss',
            metric_version: 1,
            scope: crypto.randomUUID(),
            as_of: '2026-12-16T00:00:00Z',
            currency: 'PHP',
            filter: { status: 'posted' },
            metrics: [
                {
                    from: '2026-12-01',
                    to: '2026-12-14',
                    count: 2,
                    omitted: 1,
                    journals: [{ id: j1, number: 'INV-000010', date: '2026-12-10' }],
                    total: '98500',
                    contributors: [
                        {
                            id: crypto.randomUUID(),
                            label: '40100 Sales Revenue',
                            detail: 'revenue',
                            amount: '178500',
                            count: 1,
                        },
                    ],
                    remainder: '-80000',
                    remainder_count: 1,
                },
            ],
        });
        const bdHtml = renderToStaticMarkup(
            <BooksCard
                card={cardForMetric(bdMetric)}
                source={source}
                runnable={runnable}
                onAction={onAction}
                decide={vi.fn()}
            />,
        );
        expect(bdHtml).toContain('ba-breakdown');
        expect(bdHtml).toContain('40100 Sales Revenue');
        expect(bdHtml).toContain('Remainder (1 more)');
        expect(bdHtml).toContain('>Open source</a>');

        const rankMetric = metric.parse({
            kind: 'result',
            operation: 'ledger.largest_expense',
            metric_version: 1,
            scope: crypto.randomUUID(),
            as_of: '2026-12-16T00:00:00Z',
            currency: 'PHP',
            filter: { status: 'posted' },
            metrics: [
                {
                    from: '2026-12-01',
                    to: '2026-12-31',
                    count: 2,
                    omitted: 0,
                    journals: [
                        { id: j1, number: 'PO-000014', date: '2026-12-05' },
                        { id: j2, number: 'PO-000015', date: '2026-12-06' },
                    ],
                    amount: '85000',
                    tied: true,
                    entries: [
                        {
                            id: j1,
                            number: 'PO-000014',
                            date: '2026-12-05',
                            transaction_type: 'purchase_order',
                            description: 'Inventory restock',
                            account_types: ['expense'],
                            amount: '85000',
                        },
                        {
                            id: j2,
                            number: 'PO-000015',
                            date: '2026-12-06',
                            transaction_type: 'purchase_order',
                            description: 'Inventory restock B',
                            account_types: ['expense'],
                            amount: '85000',
                        },
                    ],
                },
            ],
        });
        const rankHtml = renderToStaticMarkup(
            <BooksCard
                card={cardForMetric(rankMetric)}
                source={source}
                runnable={runnable}
                onAction={onAction}
                decide={vi.fn()}
            />,
        );
        expect(rankHtml).toContain('ba-ranking');
        expect(rankHtml).toContain('Tied · 2 entries');
        expect(rankHtml).toContain('PO-000014');
        expect(rankHtml).toContain('PO-000015');
        expect(rankHtml).toContain('>Open source</a>');

        const req = cardActionRequest(accountMetric, 'compare', crypto.randomUUID(), crypto.randomUUID());
        expect(req?.request.message).toEqual({
            kind: 'operation',
            operation: 'analysis.compare',
            metric_version: 1,
            fields: { scope: accountMetric.scope },
        });
        const queued = enqueueCardAction(newThread(1), accountMetric, 'include_drafts');
        expect(queued.queue).toHaveLength(1);
        expect(
            queued.queue[0].activity?.draft.actions.map((a) => a.tags.find((t) => t.name === 'status')?.value),
        ).toEqual(['posted', 'draft']);

        // F8.2: Run plan button & workflow plan checklist with per-step status and Cancel
        const plan = workflowPlanRequest(accountMetric, crypto.randomUUID(), crypto.randomUUID());
        expect(plan?.steps.map((s) => s.operation)).toEqual(['analysis.compare', 'analysis.breakdown']);
        expect(plan?.steps[1].bind).toEqual({ scope: { from_step: 0, output: 'scope' } });

        const plannedThread = enqueueCardAction(newThread(2), accountMetric, 'plan');
        expect(plannedThread.queue).toHaveLength(1);
        expect(plannedThread.queue[0].workflow?.started).toBe(false);

        const startedThread = startWorkflow(plannedThread, plannedThread.queue[0]);
        expect(startedThread.queue[0].workflow?.started).toBe(true);

        const cancelledThread = cancelWorkflowTurn(startedThread, startedThread.queue[0]);
        expect(cancelledThread.queue).toHaveLength(0);
        expect(cancelledThread.messages[0].workflow?.status).toBe('cancelled');
        expect(cancelledThread.messages[0].workflow?.steps.map((s) => s.status)).toEqual(['cancelled', 'cancelled']);

        const pendingHtml = renderToStaticMarkup(
            <WorkflowChecklist
                workflow={{
                    status: 'pending',
                    steps: [
                        { index: 0, operation: 'analysis.compare', label: 'Compare periods', status: 'pending' },
                        {
                            index: 1,
                            operation: 'analysis.breakdown',
                            label: 'Break down scope',
                            detail: 'uses step 1 scope',
                            status: 'pending',
                        },
                    ],
                }}
                onStart={vi.fn()}
                onCancel={vi.fn()}
            />,
        );
        expect(pendingHtml).toContain('Plan · 2 steps');
        expect(pendingHtml).toContain('Pending');
        expect(pendingHtml).toContain('>Run plan</button>');
        expect(pendingHtml).toContain('>Cancel</button>');

        const stoppedHtml = renderToStaticMarkup(
            <WorkflowChecklist
                workflow={{
                    status: 'failed',
                    steps: [
                        {
                            index: 0,
                            operation: 'analysis.compare',
                            label: 'Compare periods',
                            status: 'done',
                            elapsed_ms: 14,
                        },
                        {
                            index: 1,
                            operation: 'analysis.breakdown',
                            label: 'Break down scope',
                            status: 'skipped',
                        },
                    ],
                }}
            />,
        );
        expect(stoppedHtml).toContain('Stopped');
        expect(stoppedHtml).toContain('14 ms');
        expect(stoppedHtml).toContain('Done');
        expect(stoppedHtml).toContain('Skipped');
        expect(stoppedHtml).not.toContain('>Cancel</button>');

        expect(
            workflowResult.safeParse({
                kind: 'workflow',
                status: 'completed',
                steps: [
                    { index: 0, operation: 'analysis.compare', status: 'done', elapsed_ms: 12 },
                    { index: 1, operation: 'analysis.breakdown', status: 'done', elapsed_ms: 9 },
                ],
            }).success,
        ).toBe(true);
        expect(
            workflowResult.safeParse({
                kind: 'workflow',
                status: 'completed',
                steps: [{ index: 0, operation: 'analysis.compare', status: 'done' }],
            }).success,
        ).toBe(false);
    });
});

describe('Human review', () => {
    it('never grants approval from an identical field attached to an earlier draft', () => {
        const item = {
            id: 'tx-reference',
            kind: 'Draft field',
            label: 'Reference',
            data: { status: 'unsaved draft', value: 'Rent' },
            revision: Symbol(),
        };
        const latest = { ...item, revision: Symbol() };
        const available = new Map([[latest.id, latest]]);
        const thread = { ...newThread(1), draft: 'Update reference', items: [item] };
        expect(enqueue(thread, available)).toBe(thread);
        const kept = enqueue({ ...thread, items: [{ ...item, keep: true }] }, available).queue[0];
        const editor = { revision: latest.revision, Reference: 'Rent', Description: '', apply: vi.fn() };
        const card = { type: 'Approval', field: 'Reference', value: 'RENT-2026' } as const;
        expect(draftApproval(card, kept.context, kept.revisions, editor)).toBeUndefined();
        const refreshed = enqueue({ ...thread, items: [latest] }, available).queue[0];
        expect(draftApproval(card, refreshed.context, refreshed.revisions, editor)).toBeDefined();
        expect(refreshed.context[0]).not.toHaveProperty('revision');
    });
    it('limits approval to the current field when the other attachment is kept', () => {
        const editor = { revision: Symbol(), Description: 'Rent', Reference: 'Rent', apply: vi.fn() };
        const field = {
            kind: 'Draft field',
            data: { status: 'unsaved draft', value: 'Rent' },
            revision: editor.revision,
        };
        const description = { ...field, label: 'Description', id: 'tx-description', keep: true };
        const reference = { ...field, label: 'Reference', id: 'tx-reference' };
        const sent = enqueue(
            { ...newThread(1), draft: 'Update reference', items: [description, reference] },
            new Map([[reference.id, reference]]),
        );
        const [message] = finish(sent, sent.queue[0], {
            answer: '```books\n{"type":"Approval","field":"Reference","value":"New"}\n```',
        }).messages;
        const { context, revisions } = message;
        expect(
            draftApproval({ type: 'Approval', field: 'Description', value: 'New' }, context, revisions, editor),
        ).toBeUndefined();
        draftApproval(message.card!, context, revisions, editor)?.run();
        expect(editor.apply).toHaveBeenCalledWith('Reference', 'New');
    });
    it('binds a proposed change to one attached field and draft revision', () => {
        const revision = Symbol();
        const editor = { revision, Reference: 'Old', Description: '', apply: vi.fn() };
        const fields = [{ kind: 'Draft field', label: 'Reference', data: { status: 'unsaved draft', value: 'Old' } }];
        const { card, text } = parseReply(
            'Review\n```books\n{"type":"Approval","field":"Reference","value":"New"}\n```\nNot posted.',
            fields,
        );
        expect(text).toContain('Not posted.');
        expect(draftApproval(card!, [], [revision], editor)).toBeUndefined();
        expect(draftApproval(card!, fields, [Symbol()], editor)).toBeUndefined();
        expect(draftApproval(card!, fields, [revision], { ...editor, Reference: 'Different' })).toBeUndefined();
        const pending = draftApproval(card!, fields, [revision], editor);
        expect(editor.apply).not.toHaveBeenCalled();
        pending?.run();
        expect(editor.apply).toHaveBeenCalledWith('Reference', 'New');
    });
    it('resolves a choice once and never sends the unrelated composer draft or files', () => {
        const t = enqueue({ ...newThread(1), draft: 'Choose' }, new Map());
        const result = finish(t, t.queue[0], {
            answer: '```books\n{"type":"Choice","question":"Which?","multiple":true,"options":["One","Two"]}\n```',
        });
        const answered = decide({ ...result, draft: 'other', images: ['private'] }, 0, 'Answered', 'One; custom');
        expect(answered.queue).toEqual([{ question: 'Which? One; custom', context: [], images: [] }]);
        expect(answered.draft).toBe('other');
        expect(decide(answered, 0, 'Answered', 'again')).toBe(answered);
        const dismissed = decide(result, 0, 'Dismissed');
        expect(decide(dismissed, 0, 'Answered', 'late').queue).toHaveLength(0);
    });
    it('renders QueryResult card with exploratory badge, filters, scope totals, truncation note, and source links', () => {
        const jId = crypto.randomUUID();
        const render = (filters: Partial<QueryResult>) =>
            renderToStaticMarkup(
                <BooksCard
                    card={{
                        type: 'QueryResult',
                        result: {
                            kind: 'result',
                            card: 'query_result',
                            operation: 'codemode.query',
                            exploratory: true,
                            dataset: 'posted_ledger_lines',
                            measure: 'total_debit',
                            measure_label: 'Total debits',
                            group_by: ['account_type'],
                            currency_mode: 'functional',
                            functional_currency: 'PHP',
                            period_label: '2026-12-01 to 2026-12-14',
                            from: '2026-12-01',
                            to: '2026-12-14',
                            status_scope: 'posted',
                            exclude_reversals: true,
                            as_of: '1797465000',
                            duration_ms: 12,
                            returned_rows: 1,
                            rows: [
                                {
                                    group_keys: ['expense'],
                                    group_labels: ['expense'],
                                    measure_value: '80000.00',
                                    total_debit: '80000.00',
                                    total_credit: '0.00',
                                    net_activity: '80000.00',
                                    line_count: 5,
                                    journal_count: 3,
                                },
                            ],
                            rows_truncated: true,
                            bytes_truncated: false,
                            total_matching_lines: 18,
                            total_matching_journals: 9,
                            scope_net_activity: '0.00',
                            scope_total_debit: '258500.00',
                            scope_total_credit: '258500.00',
                            source_refs: [
                                {
                                    id: jId,
                                    entry_number: 'JE-000010',
                                    entry_date: '2026-12-10',
                                    href: `/w/manila-trading/transactions/${jId}`,
                                },
                            ],
                            ...filters,
                        },
                    }}
                    decide={vi.fn()}
                />,
            );
        const html = render({});
        expect(html).toContain('Exploratory · Read-only');
        expect(html).toContain('Posted only');
        expect(html).toContain('Showing 1 row (truncated)');
        expect(html).toContain('<strong>18</strong>');
        expect(html).toContain('<strong>9</strong>');
        expect(html.match(/258,500\.00/g)).toHaveLength(2);
        expect(html).toContain('JE-000010');
        expect(html).toContain(`/w/manila-trading/transactions/${jId}`);

        const row = {
            group_keys: ['1'],
            group_labels: ['Makati'],
            measure_value: '-1234.50',
            total_debit: '1234.50',
            total_credit: '0.00',
            net_activity: '1234.50',
            line_count: 1,
            journal_count: 1,
        };
        for (const measure of ['net_income', 'balance_change'] as const) {
            expect(render({ measure, rows: [row] })).toContain('-₱1,234.50');
            expect(queryResultSchema.shape.measure.parse(measure)).toBe(measure);
        }

        const none = {
            account_types: [],
            transaction_types: [],
            account_filter_count: 0,
            account_names: [],
            dimension_filter_count: 0,
            dimension_names: [],
        };
        expect(html).not.toContain('Filters');
        expect(render(none)).toBe(html);
        const types = { account_types: ['expense', 'cost_of_revenue'], transaction_types: ['pay_out', 'refund_in'] };
        expect(render({ ...none, ...types })).toContain(
            '>Filters: account type Operating Expenses, Cost of Revenue · transaction type Pay Out, refund in</p>',
        );
        expect(render({ ...none, account_filter_count: 2, dimension_filter_count: 1 })).toContain(
            '>Filters: 2 chosen accounts · 1 chosen dimension</p>',
        );
        const five = ['Cash', 'Rent', 'Fuel', 'Water', 'Wages'];
        expect(
            render({
                ...none,
                account_filter_count: 7,
                account_names: five,
                dimension_filter_count: 1,
                dimension_names: ['Baguio Branch'],
            }),
        ).toContain('>Filters: accounts Cash, Rent, Fuel, Water, Wages and 2 more · dimension Baguio Branch</p>');

        const ungrouped = { ...none, group_by: [], rows: [{ ...row, group_keys: [], group_labels: [] }] };
        expect(render(ungrouped)).toContain('>All posted</td>');
        const filtered = render({ ...ungrouped, ...types });
        expect(filtered).toContain('>Total</td>');
        expect(filtered).not.toContain('All posted');
    });

    it('renders M4 ApprovalPreview card with zero posted impact, balanced totals, and disabled write button', () => {
        const html = renderToStaticMarkup(
            <BooksCard
                card={{
                    type: 'ApprovalPreview',
                    preview: {
                        kind: 'draft_journal_preview',
                        operation: 'journals.create_draft',
                        mode: 'preview_only',
                        writes_enabled: false,
                        execution_status: 'disabled_pending_write_authorization',
                        posted_impact: '0.00',
                        currency: 'PHP',
                        entry_date: '2026-12-20',
                        description: 'Accrue December office utilities',
                        balanced: true,
                        total_debit: '1250.50',
                        total_credit: '1250.50',
                        lines: [
                            {
                                account_id: '00000000-0000-0000-0000-000000000001',
                                account_number: '5100',
                                account_name: 'Utilities Expense',
                                account_type: 'expense',
                                debit: '1250.50',
                                credit: '0.00',
                                memo: 'Utility expense',
                                href: '/w/manila-trading/transactions?account_id=00000000-0000-0000-0000-000000000001',
                            },
                            {
                                account_id: '00000000-0000-0000-0000-000000000002',
                                account_number: '2100',
                                account_name: 'Accrued Expenses',
                                account_type: 'liability',
                                debit: '0.00',
                                credit: '1250.50',
                                memo: null,
                                href: '/w/manila-trading/transactions?account_id=00000000-0000-0000-0000-000000000002',
                            },
                        ],
                        reversibility: {
                            kind: 'discard_unchanged_draft',
                            requires_fresh_approval: true,
                            summary:
                                'Draft journals have zero posted impact and can be discarded before posting with fresh approval.',
                        },
                        binding_hash: 'abcdef1234567890abcdef1234567890abcdef1234567890abcdef1234567890',
                    },
                }}
                decide={vi.fn()}
            />,
        );
        expect(html).toContain('Preview only · Writes disabled');
        expect(html).toContain('Posted impact:');
        expect(html).toContain('0.00');
        expect(html).toContain('5100 · Utilities Expense');
        expect(html).toContain('2100 · Accrued Expenses');
        expect(html).toContain('Approve &amp; create draft (writes disabled)');
        expect(html).toContain('disabled=""');
        expect(html).toContain('abcdef123456');
    });

    it('renders P6 ApprovalPreview card with enabled approve button when writes_enabled and review are present', () => {
        const html = renderToStaticMarkup(
            <BooksCard
                card={{
                    type: 'ApprovalPreview',
                    preview: {
                        kind: 'draft_journal_preview',
                        operation: 'journals.create_draft',
                        mode: 'approval_gated_write',
                        writes_enabled: true,
                        execution_status: 'approval_required',
                        posted_impact: '0.00',
                        currency: 'PHP',
                        entry_date: '2026-12-20',
                        description: 'Accrue December office utilities',
                        balanced: true,
                        total_debit: '1250.50',
                        total_credit: '1250.50',
                        lines: [
                            {
                                account_id: '00000000-0000-0000-0000-000000000001',
                                account_number: '5100',
                                account_name: 'Utilities Expense',
                                account_type: 'expense',
                                debit: '1250.50',
                                credit: '0.00',
                                memo: 'Utility expense',
                                href: '/w/manila-trading/transactions?account_id=00000000-0000-0000-0000-000000000001',
                            },
                            {
                                account_id: '00000000-0000-0000-0000-000000000002',
                                account_number: '2100',
                                account_name: 'Accrued Expenses',
                                account_type: 'liability',
                                debit: '0.00',
                                credit: '1250.50',
                                memo: null,
                                href: '/w/manila-trading/transactions?account_id=00000000-0000-0000-0000-000000000002',
                            },
                        ],
                        reversibility: {
                            kind: 'discard_unchanged_draft',
                            requires_fresh_approval: true,
                            summary:
                                'Draft journals have zero posted impact and can be discarded before posting with fresh approval.',
                        },
                        binding_hash: 'abcdef1234567890abcdef1234567890abcdef1234567890abcdef1234567890',
                        review: {
                            review_id: '00000000-0000-0000-0000-000000000099',
                            nonce: 'test-nonce-value',
                            expires_at: '2026-12-20T12:05:00Z',
                        },
                    },
                }}
                source={{ slug: 'manila-trading', navigate: vi.fn() }}
                decide={vi.fn()}
            />,
        );
        expect(html).toContain('Approval required · Draft only');
        expect(html).toContain('>Approve &amp; create draft</button>');
        expect(html).not.toContain('writes disabled');
    });
});
