import type { ReactNode } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import ReconciliationsShow from '@/pages/Reconciliations/Show';
import type {
    ReconciliationDetail,
    ReconciliationLedgerLine,
    ReconciliationMatchItem,
    StatementLineItem,
} from '@/types/books';
import { mount } from './testMount';

const { router, realtime, chat } = vi.hoisted(() => ({
    chat: { chat_open: true },
    router: { reload: vi.fn(), visit: vi.fn() },
    realtime: { hasPendingUpdate: false, lastEvent: null, refreshNow: vi.fn(), dismissUpdate: vi.fn() },
}));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('./testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({
    Head: 'title',
    Link: 'a',
    router,
    usePage: () => ({
        props: { ...chat, auth: { user: { id: 1 } }, workspace: { id: 'ws-1', slug: 'acme', role: 'owner' } },
    }),
}));
vi.mock('@/layouts/AppLayout', () => ({ AppLayout: ({ children }: { children: ReactNode }) => children }));
vi.mock('@/components/ui/Toast', () => ({ useToast: () => ({ showToast: vi.fn() }) }));
vi.mock('@/components/ui/Modal', () => ({
    Modal: ({ open, children, footer }: { open: boolean; children: ReactNode; footer: ReactNode }) =>
        open ? [children, footer] : null,
}));
vi.mock('@/hooks/useOverlayBehavior', () => ({ useEscapeKeyWithRestore: vi.fn() }));
vi.mock('@/hooks/useWorkspaceRealtime', () => ({ useWorkspaceRealtime: () => realtime }));
vi.mock('./ReconciliationDocumentViewer', () => ({ ReconciliationDocumentViewer: () => null }));

const fetchMock = vi.fn();

beforeEach(() => {
    realtime.hasPendingUpdate = false;
    fetchMock.mockImplementation(async () => Response.json({}));
    vi.stubGlobal('fetch', fetchMock);
    vi.stubGlobal('window', new EventTarget());
    vi.stubGlobal('document', Object.assign(new EventTarget(), { cookie: '', querySelector: () => null }));
});
afterEach(() => {
    vi.unstubAllGlobals();
    vi.clearAllMocks();
});

const saved: ReconciliationDetail = {
    id: 'rec-1',
    financial_account_id: 'fa-1',
    financial_account_name: 'Operating account',
    account_kind: 'bank',
    currency_code: 'PHP',
    statement_start_date: '2026-11-01',
    statement_end_date: '2026-11-30',
    opening_balance: '1000.00000000',
    statement_ending_balance: '1000.00000000',
    status: 'in_progress',
    statement_lines: [],
    ledger_lines: [],
    matches: [],
};

it('shows an edit as unsaved until it is saved, and sends only what was edited', async () => {
    const page = mount(<ReconciliationsShow reconciliation={saved} />);
    expect(page.text()).toContain('All changes saved');

    page.change('step1-ending-balance', '1600');
    expect(page.text()).toContain('Unsaved changes');

    page.click('Save & continue to matching');
    await vi.waitFor(() => expect(router.reload).toHaveBeenCalled());
    expect(fetchMock).toHaveBeenCalledOnce();
    const [url, request] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(url).toMatch(/\/reconciliations\/rec-1$/);
    expect(request.method).toBe('PATCH');
    expect(JSON.parse(request.body as string)).toEqual({ statement_ending_balance: '1600' });
});

it('returns to saved when the page still shows the panel after the save', async () => {
    const page = mount(<ReconciliationsShow reconciliation={saved} />);
    page.change('step1-ending-balance', '1600');
    page.click('Save & leave');
    await vi.waitFor(() => expect(router.visit).toHaveBeenCalled());

    page.rerender(<ReconciliationsShow reconciliation={{ ...saved, statement_ending_balance: '1600.00000000' }} />);
    expect(page.find((props) => props.id === 'step1-ending-balance').value).toBe('1600.00');
    expect(page.text()).toContain('All changes saved');
});

it('keeps an unsaved edit and the update notice when a colleague changes another detail', () => {
    const page = mount(<ReconciliationsShow reconciliation={saved} />);
    page.change('step1-ending-balance', '1600');
    realtime.hasPendingUpdate = true;
    page.rerender(<ReconciliationsShow reconciliation={saved} />);
    expect(page.text()).toContain('Refresh');
    expect(realtime.refreshNow).not.toHaveBeenCalled();

    page.rerender(<ReconciliationsShow reconciliation={{ ...saved, statement_start_date: '2026-11-02' }} />);
    expect(page.find((props) => props.id === 'step1-start-date').value).toBe('2026-11-02');
    expect(page.find((props) => props.id === 'step1-ending-balance').value).toBe('1600');
    expect(page.text()).toContain('Unsaved changes');
});

function ledgerLine(id: string): ReconciliationLedgerLine {
    return {
        journal_line_id: id,
        journal_id: `journal-${id}`,
        entry_number: id,
        entry_date: '2026-11-05',
        description: id,
        reference: null,
        debit: '0.00',
        credit: '500.00',
        signed_amount: '-500.00',
    };
}

function lineWithVoidedEntry(id: string, amount: string): [StatementLineItem, ReconciliationMatchItem] {
    return [
        {
            id,
            reconciliation_id: 'rec-1',
            transaction_date: '2026-11-05',
            description: id,
            amount,
            status: 'matched',
        },
        {
            id: `match-${id}`,
            reconciliation_id: 'rec-1',
            statement_line_id: id,
            journal_line_id: `entry-${id}`,
            matched_amount: amount,
            entry_status: 'void',
        },
    ];
}

it('treats a line whose entry was voided as open, marks it, and lets the person unmatch it', async () => {
    const [refund, refundMatch] = lineWithVoidedEntry('refund', '500.00');
    const [fee, feeMatch] = lineWithVoidedEntry('fee', '-500.00');
    const page = mount(
        <ReconciliationsShow
            reconciliation={{ ...saved, statement_lines: [refund, fee], matches: [refundMatch, feeMatch] }}
        />,
    );
    expect(page.text()).toContain('In progress');
    expect(page.text()).not.toContain('Ready to finalize');
    expect(page.text()).toContain('0 / 2 matched');
    expect(page.text().match(/Entry voided/g)).toHaveLength(2);

    // The first open line is selected when the page opens. J goes to the next one.
    window.dispatchEvent(Object.assign(new Event('keydown'), { key: 'j' }));
    expect(page.text()).toContain('This entry was voided');
    page.click('Unmatch entry');
    await vi.waitFor(() => expect(fetchMock).toHaveBeenCalled());
    const [url, request] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(url).toMatch(/\/statement-lines\/fee\/match$/);
    expect(request.method).toBe('DELETE');

    page.click('Go to Review & finalize');
    expect(page.text()).toContain('2 statement lines still need matching');
    expect(page.text().match(/Entry voided/g)).toHaveLength(2);
});

it('marks only a match that was made automatically', () => {
    const [refund, refundMatch] = lineWithVoidedEntry('refund', '500.00');
    const lines = { ...saved, statement_lines: [refund], ledger_lines: [ledgerLine('entry-refund')] };
    const page = mount(<ReconciliationsShow reconciliation={{ ...lines, matches: [refundMatch] }} />);
    page.click('All');
    expect(page.text()).not.toContain('Automatic');

    const automatic: ReconciliationMatchItem = { ...refundMatch, entry_status: 'posted', match_source: 'automatic' };
    page.rerender(<ReconciliationsShow reconciliation={{ ...lines, matches: [automatic] }} />);
    expect(page.text()).toContain('Automatic');
});

it('shows every entry that fits a line equally well and offers none for bulk matching', () => {
    const line: StatementLineItem = {
        id: 'fee',
        reconciliation_id: 'rec-1',
        transaction_date: '2026-11-05',
        description: 'Bank fee',
        amount: '-500.00',
        status: 'unmatched',
    };
    const page = mount(
        <ReconciliationsShow
            reconciliation={{
                ...saved,
                statement_preview_image_url: '/statement.png',
                statement_lines: [line],
                ledger_lines: [ledgerLine('entry-1'), ledgerLine('entry-2'), ledgerLine('entry-3')],
                match_suggestions: ['entry-1', 'entry-2'].map((journal_line_id) => ({
                    statement_line_id: 'fee',
                    journal_line_id,
                    confidence: 'high',
                    score: 80,
                    exact_match: false,
                    tied: true,
                    reasons: [{ code: 'tied', label: 'Another match fits as well' }],
                })),
            }}
        />,
    );
    const workbench = page.text();
    expect(workbench.match(/Suggested · 80%/g)).toHaveLength(2);
    expect(workbench).not.toContain('Auto-match high');
});

it('cancels an open reconciliation after the person confirms it', async () => {
    const page = mount(<ReconciliationsShow reconciliation={saved} />);
    const openMenu = page.find((props) => props['aria-label'] === 'More reconciliation actions').onClick as () => void;
    openMenu();
    page.click('Cancel reconciliation');
    expect(page.text()).toContain('Your journal entries don’t change.');
    expect(page.text()).toContain('deleted right away');
    page.click('Keep it');
    expect(page.text()).not.toContain('Your journal entries don’t change.');
    expect(fetchMock).not.toHaveBeenCalled();

    openMenu();
    page.click('Cancel reconciliation');
    const confirm = page.find((props) => props.children === 'Cancel reconciliation');
    (confirm.onClick as () => void)();
    await vi.waitFor(() => expect(router.reload).toHaveBeenCalled());
    const [url, request] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(url).toMatch(/\/reconciliations\/rec-1\/cancel$/);
    expect(request.method).toBe('POST');
});

it('shows a cancelled reconciliation for reading only', () => {
    const line: StatementLineItem = {
        id: 'refund',
        reconciliation_id: 'rec-1',
        transaction_date: '2026-11-05',
        description: 'refund',
        amount: '500.00',
        status: 'unmatched',
    };
    const page = mount(
        <ReconciliationsShow
            reconciliation={{
                ...saved,
                status: 'cancelled',
                cancelled_at: '2026-12-01T08:00:00Z',
                cancelled_by_name: 'Sam',
                statement_lines: [line],
            }}
        />,
    );
    expect(page.text()).toContain('Reconciliation cancelled.');
    expect(page.text()).toContain('Cancelled by Sam on 2026-12-01.');
    expect(page.text()).toContain('refund');
    for (const action of ['Finalize reconciliation', 'Back to matching', 'Add a note', 'still need']) {
        expect(page.text()).not.toContain(action);
    }
    (page.find((props) => props['aria-label'] === 'More reconciliation actions').onClick as () => void)();
    expect(page.text()).not.toContain('Cancel reconciliation');
    expect(page.text()).not.toContain('Import Statement CSV');
});

it('offers the approval of a match only while the chat is open', () => {
    const line: StatementLineItem = {
        id: 'line-1',
        reconciliation_id: 'rec-1',
        transaction_date: '2026-11-05',
        description: 'Rent',
        amount: '-500.00',
        status: 'unmatched',
    };
    const open = { ...saved, statement_lines: [line], ledger_lines: [ledgerLine('Rent')] };
    for (const chatOpen of [true, false]) {
        chat.chat_open = chatOpen;
        const text = mount(<ReconciliationsShow reconciliation={open} />).text();
        expect(text).toContain('Confirm & next');
        expect(text.includes('Preview & approve match')).toBe(chatOpen);
    }
    chat.chat_open = true;
});
