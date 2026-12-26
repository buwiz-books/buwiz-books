// @vitest-environment happy-dom
import { act, useRef, useState, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Assistant } from './Assistant';
import { BooksCard } from './Cards';
import contract from './contract.json';
import { Guided } from './Guided';
import { parseOperations } from './operations';
import { PeriodPicker } from './PeriodPicker';
import { QuestionPicker } from './QuestionPicker';
import type { GuidedDraft, Period } from './tokens';

const operations = parseOperations(contract.listed);
const runnable = operations.map((op) => op.id);
const { calendar } = contract.listed;
const december = { from: '2026-12-01', to: '2026-12-31' };
const cash = { value: crypto.randomUUID(), label: '10200 Cash in Bank', detail: 'Asset', version: '1' };
let root: Root;

function button(name: string) {
    const found = [...document.querySelectorAll('button')].find(
        (b) => b.getAttribute('aria-label') === name || b.textContent?.trim().startsWith(name),
    );
    if (!found) throw new Error(`No button "${name}" in: ${document.body.textContent}`);
    return found;
}
const show = (node: ReactNode) => act(async () => root.render(node));
const press = (name: string) => act(async () => button(name).click());
async function fill(label: string, value: string) {
    const input = document.querySelector(`[aria-label="${label}"]`)!;
    await act(async () => {
        Object.getOwnPropertyDescriptor(Object.getPrototypeOf(input), 'value')!.set!.call(input, value);
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
}

/** Answers the two token requests: a search for accounts, and the check of one chosen value. */
function answerTokens() {
    return vi.spyOn(globalThis, 'fetch').mockImplementation(async (url, init) => {
        const { binding, token } = JSON.parse(init?.body as string);
        const record = { kind: token.kind, label: cash.label, data: cash, provenance: 'workspace_record' };
        const period = { kind: 'period', label: 'December 2026', data: { ranges: [december] } };
        const chosen = token.kind === 'period' ? { ...period, provenance: 'workspace_calendar' } : record;
        const result = (url as string).endsWith('/resolve')
            ? { status: 'resolved', ...chosen }
            : { candidates: [cash] };
        return new Response(JSON.stringify({ version: 1, binding, result }));
    });
}

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(async () => {
    await act(async () => root.unmount());
    document.body.replaceChildren();
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

describe('Cards', () => {
    const approval = (run: () => void, decide: (decision: string) => void) => (
        <BooksCard
            card={{ type: 'Approval' }}
            approval={{ title: 'Change the reference', detail: 'Draft', run }}
            decide={decide}
        />
    );

    it('runs an approval once, only when it is pressed, also after a double press', async () => {
        const [run, decide] = [vi.fn(), vi.fn()];
        await show(approval(run, decide));
        expect(run).not.toHaveBeenCalled();
        const approve = button('Approve once');
        await act(async () => {
            approve.click();
            approve.click();
        });
        await press('Approve once');
        expect(run).toHaveBeenCalledTimes(1);
        expect(decide.mock.calls).toEqual([['Approved']]);
    });

    it('never runs an approval that was dismissed', async () => {
        const [run, decide] = [vi.fn(), vi.fn()];
        await show(approval(run, decide));
        await press('Dismiss');
        await press('Approve once');
        expect(run).not.toHaveBeenCalled();
        expect(decide.mock.calls).toEqual([['Dismissed']]);
    });

    it('sends the picked answer or the written one, never both, when one answer is allowed', async () => {
        const decide = vi.fn();
        const card = { type: 'Choice', question: 'Which?', multiple: false, options: ['Rent', 'Power'] } as const;
        await show(<BooksCard card={{ ...card, options: [...card.options] }} decide={decide} />);
        expect(button('Send answer').disabled).toBe(true);
        const [rent, power] = document.querySelectorAll<HTMLInputElement>('input[type=radio]');
        await act(async () => rent.click());
        await act(async () => power.click());
        await press('Send answer');
        await fill('Custom answer', ' Water ');
        expect(power.checked).toBe(false);
        await press('Send answer');
        expect(decide.mock.calls).toEqual([
            ['Answered', 'Power'],
            ['Answered', 'Water'],
        ]);
    });
});

describe('Draft journal card', () => {
    it('names the posted impact of a discarded draft in the currency of the business', async () => {
        const [reviewId, receiptId, journalId] = [1, 2, 3].map(() => crypto.randomUUID());
        const hash = 'a'.repeat(64);
        const review = { review_id: reviewId, nonce: 'nonce', expires_at: '2026-12-20T12:05:00Z' };
        const entry = { posted_impact: '0.00' as const, currency: 'USD' };
        const preview = {
            ...entry,
            kind: 'draft_journal_preview' as const,
            operation: 'journals.create_draft' as const,
            mode: 'approval_gated_write' as const,
            writes_enabled: true,
            execution_status: 'approval_required' as const,
            entry_date: '2026-12-20',
            description: 'Rent',
            balanced: true as const,
            total_debit: '10.00',
            total_credit: '10.00',
            lines: ['5100', '2100'].map((number, i) => ({
                account_id: number,
                account_number: number,
                account_name: number,
                account_type: 'expense',
                debit: i ? '0.00' : '10.00',
                credit: i ? '10.00' : '0.00',
                memo: null,
                href: '/w/demo/transactions',
            })),
            reversibility: {
                kind: 'discard_unchanged_draft' as const,
                requires_fresh_approval: true as const,
                summary: 'Can be discarded',
            },
            binding_hash: hash,
            review,
        };
        const receipt = {
            ...entry,
            kind: 'draft_journal_receipt',
            operation: 'journals.create_draft',
            status: 'created_draft',
            receipt_id: receiptId,
            review_id: reviewId,
            journal_id: journalId,
            entry_number: 'JE-000010',
            replayed: false,
            can_discard: true,
            href: `/w/demo/transactions/${journalId}`,
        };
        const discardPreview = {
            ...entry,
            kind: 'draft_journal_discard_preview',
            operation: 'journals.discard_draft',
            writes_enabled: true,
            execution_status: 'approval_required',
            receipt_id: receiptId,
            journal_id: journalId,
            entry_number: 'JE-000010',
            entry_date: '2026-12-20',
            description: 'Rent',
            binding_hash: hash,
            review,
        };
        const fetch = vi.spyOn(globalThis, 'fetch');
        for (const reply of [
            receipt,
            discardPreview,
            { ...receipt, operation: 'journals.discard_draft', status: 'discarded_draft', can_discard: false },
        ])
            fetch.mockResolvedValueOnce(Response.json(reply));
        const source = { slug: 'demo', navigate: vi.fn() };
        await show(<BooksCard card={{ type: 'ApprovalPreview', preview }} source={source} decide={vi.fn()} />);
        await press('Approve & create draft');
        await press('Discard unchanged draft');
        await press('Confirm discard JE-000010');
        expect(document.body.textContent).toContain('Draft discarded · $0.00 posted impact');
        expect(document.body.textContent).not.toContain('₱');
    });
});

describe('Pickers', () => {
    const limits = operations.find((op) => op.id === 'ledger.account_activity')!.controls.period.period!;
    const periodPicker = {
        calendar: { today: '2027-02-10', fiscal_start: 7 },
        limits,
        query: '',
        index: 0,
        reset: vi.fn(),
        busy: false,
    };

    it('picks a month, a quarter of the business year that has started, and a custom range', async () => {
        const pick = vi.fn<(period: Period) => void>();
        await show(<PeriodPicker {...periodPicker} pick={pick} />);
        await press('January');
        expect(pick).toHaveBeenLastCalledWith({ mode: 'month', year: 2027, month: 1 });
        await press('Quarterly');
        expect(document.body.textContent).toContain('Year: Jul 2026 to Jun 2027');
        await press('Q3');
        expect(pick).toHaveBeenLastCalledWith({ mode: 'quarter', year: 2026, quarter: 3 });
        await press('Monthly');
        await press('February');
        expect(pick).toHaveBeenLastCalledWith({ mode: 'month', year: 2027, month: 2 });
        await press('Custom range');
        expect(button('Apply').disabled).toBe(true);
        await fill('Range 1 from', december.from);
        await fill('Range 1 to', december.to);
        await press('Apply');
        expect(pick).toHaveBeenLastCalledWith({ mode: 'ranges', ranges: [december] });
        expect(pick).toHaveBeenCalledTimes(4);
    });

    it('keeps the year that the user picked in every mode', async () => {
        const pick = vi.fn<(period: Period) => void>();
        await show(<PeriodPicker {...periodPicker} pick={pick} />);
        await press('Previous year');
        await press('Previous year');
        await press('Quarterly');
        await press('Q3');
        expect(pick).toHaveBeenLastCalledWith({ mode: 'quarter', year: 2025, quarter: 3 });
        await press('Next year');
        await press('Monthly');
        await press('December');
        expect(pick).toHaveBeenLastCalledWith({ mode: 'month', year: 2026, month: 12 });
        await press('Quarterly');
        await press('Monthly');
        await press('December');
        expect(pick).toHaveBeenLastCalledWith({ mode: 'month', year: 2026, month: 12 });
    });

    it('keeps the year of the period that is edited, unless it is the one the picker opens on', async () => {
        const pick = vi.fn<(period: Period) => void>();
        const edit = (initial: Period) =>
            show(<PeriodPicker {...periodPicker} key={JSON.stringify(initial)} initial={initial} pick={pick} />);
        for (const [initial, quarterYear, monthYear] of [
            [{ mode: 'month', year: 2026, month: 12 }, 2026, 2026],
            [{ mode: 'date', date: '2026-12-14' }, 2026, 2026],
            [{ mode: 'month', year: 2027, month: 1 }, 2026, 2027],
        ] as const) {
            await edit(initial);
            await press('Quarterly');
            await press('Q3');
            expect(pick).toHaveBeenLastCalledWith({ mode: 'quarter', year: quarterYear, quarter: 3 });
            await press('Monthly');
            await press('December');
            expect(pick).toHaveBeenLastCalledWith({ mode: 'month', year: monthYear, month: 12 });
        }
    });

    it('answers a question with an activity, or with a period that Books confirmed', async () => {
        const fetch = answerTokens();
        const answer = vi.fn();
        const picker = { slug: 'demo', operations, runnable, calendar, loading: false, answer, dismiss: vi.fn() };
        const ids = ['ledger.account_activity' as const, 'reports.profit_and_loss' as const];
        await show(
            <QuestionPicker
                {...picker}
                choice={{ kind: 'choose', missing: ['operation'], operations: ids, candidates: [] }}
            />,
        );
        await press('Account activity');
        expect(answer).toHaveBeenLastCalledWith('ledger.account_activity');
        expect(fetch).not.toHaveBeenCalled();
        const draft = crypto.randomUUID();
        await show(
            <QuestionPicker
                {...picker}
                key={draft}
                choice={{ kind: 'choose', operation: ids[0], draft, missing: ['period'], candidates: [] }}
            />,
        );
        await press('December');
        const value = { mode: 'month', year: 2026, month: 12 };
        expect(answer).toHaveBeenLastCalledWith({ name: 'period', label: 'December 2026', value, ranges: [december] });
        expect(answer).toHaveBeenCalledTimes(2);
    });
});

describe('Guided chat', () => {
    it('fills in one account and one period, and runs only from the review', async () => {
        vi.useFakeTimers();
        answerTokens();
        const run = vi.fn();
        function Harness() {
            const [draft, change] = useState<GuidedDraft>();
            const input = useRef<HTMLTextAreaElement>(null);
            const props = { slug: 'demo', input, calendar, operations, runnable, run, draft, change };
            return <Guided {...props} attached={false} initialQuery="" exit={vi.fn()} loading={false} />;
        }
        await show(<Harness />);
        await press('Account activity');
        expect(button('Review').disabled).toBe(true);
        await press('$ Values');
        await press('Account');
        await act(() => vi.advanceTimersByTimeAsync(100));
        await press(cash.label);
        await press('$ Values');
        await press('Period');
        await press('December');
        await press('Review');
        expect(document.body.textContent).toContain('10200 Cash in Bank · Asset · December 2026 · Posted');
        expect(run).not.toHaveBeenCalled();
        await press('Run');
        expect(run).toHaveBeenCalledTimes(1);
        const [draft, label] = run.mock.calls[0];
        expect(label).toBe('Account activity');
        expect(draft.actions).toEqual([
            {
                operation: 'ledger.account_activity',
                tags: [
                    { name: 'account', label: '10200 Cash in Bank · Asset', value: { id: cash.value } },
                    {
                        name: 'period',
                        label: 'December 2026',
                        value: { mode: 'month', year: 2026, month: 12 },
                        ranges: [december],
                    },
                ],
            },
        ]);
    });
});

describe('Assistant', () => {
    async function open({ released = contract.released, reply = {} }: { released?: object; reply?: object } = {}) {
        vi.spyOn(globalThis, 'fetch').mockImplementation(async (url) => {
            if ((url as string).endsWith('/assistant/messages')) return Response.json(reply);
            if (!(url as string).includes('/assistant/operations')) return new Response(null, { status: 404 });
            return Response.json((url as string).endsWith('?version=2') ? released : contract.listed);
        });
        const slot = document.body.appendChild(document.createElement('div'));
        const invoice = { id: 'invoice', kind: 'Invoice', label: 'Invoice 104', data: { total: '100.00' } };
        const sources = [{ scope: 'page' as const, items: [invoice] }];
        await show(<Assistant sources={sources} slug="demo" role="owner" slot={slot} />);
        await press('Books assistant');
    }
    async function askAboutInvoice() {
        await press('Attach context');
        await press('Invoice 104');
        await fill('Ask Books', 'What is the balance?');
        await press('Send question');
    }

    it('offers behind Check Books only the reads that a picker can start', async () => {
        await open();
        await askAboutInvoice();
        await press('Check Books');
        const choices = document.querySelectorAll('[aria-label="Choose a source"] button');
        expect([...choices].map((choice) => choice.textContent)).toEqual([
            'Dismiss',
            'Account activity',
            'Category activity',
            'Profit & Loss',
            'Largest expense',
            'Largest journal',
        ]);
    });

    it('offers the change in balance only by account or account type', async () => {
        await open();
        await press('Explore ledger');
        const select = (label: string) => document.querySelector<HTMLSelectElement>(`[aria-label="${label}"]`)!;
        const offered = (label: string) =>
            [...select(label).options].filter((option) => !option.disabled).map((option) => option.value);
        const choose = (label: string, value: string) =>
            act(async () => {
                select(label).value = value;
                select(label).dispatchEvent(new Event('change', { bubbles: true }));
            });
        const everyGroup = offered('Query group by');
        expect(everyGroup).toContain('month');

        await choose('Query group by', 'month');
        expect(offered('Query measure')).not.toContain('balance_change');
        for (const group of ['account', 'account_type']) {
            await choose('Query group by', group);
            expect(offered('Query measure')).toContain('balance_change');
        }

        await choose('Query measure', 'balance_change');
        expect(offered('Query group by')).toEqual(['account_type', 'account']);
        await choose('Query measure', 'net_activity');
        expect(offered('Query group by')).toEqual(everyGroup);
    });

    it('offers no Check Books when no released read can start from a picker', async () => {
        const operations = contract.released.operations.filter((op) => op.id === 'analysis.compare');
        await open({ released: { ...contract.released, operations } });
        await askAboutInvoice();
        expect(document.body.textContent).toContain('Read attachment only');
        expect(document.body.textContent).toContain('Books activity isn’t available here.');
        expect(document.body.textContent).not.toContain('Check Books');
    });

    it.each([
        [{ truncated: true }, true],
        [{ truncated: false }, false],
        [{}, false],
    ])('says under an answer with %o whether it was cut off: %s', async (extra, cutOff) => {
        await open({ reply: { answer: 'First, open', model: 'demo-model', ...extra } });
        await fill('Ask Books', 'How do I export a report?');
        await press('Send question');
        const text = document.querySelector('[aria-label="Conversation"]')!.textContent;
        expect(text).toContain('First, open');
        expect(text.includes('This answer was cut off. Ask again for the rest.')).toBe(cutOff);
    });
});
