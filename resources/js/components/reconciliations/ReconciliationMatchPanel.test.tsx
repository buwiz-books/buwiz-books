import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
import type { ReconciliationDetail, ReconciliationMatchItem, StatementLineItem } from '@/types/books';
import ReconciliationMatchPanel from './ReconciliationMatchPanel';

const line: StatementLineItem = {
    id: 'line-1',
    reconciliation_id: 'rec-1',
    transaction_date: '2026-11-05',
    description: 'Client deposit',
    amount: '300.00',
    status: 'matched',
};

const match: ReconciliationMatchItem = {
    id: 'match-1',
    reconciliation_id: 'rec-1',
    statement_line_id: 'line-1',
    journal_line_id: 'journal-line-1',
    matched_amount: '300.00',
    entry_status: 'void',
};

const reconciliation: ReconciliationDetail = {
    id: 'rec-1',
    financial_account_id: 'fa-1',
    financial_account_name: 'Operating account',
    account_kind: 'bank',
    currency_code: 'PHP',
    statement_start_date: '2026-11-01',
    statement_end_date: '2026-11-30',
    opening_balance: '1000.00',
    statement_ending_balance: '1300.00',
    status: 'in_progress',
    statement_lines: [line],
    ledger_lines: [],
    matches: [match],
};

function render(matchedRecord: ReconciliationMatchItem) {
    return renderToStaticMarkup(
        <ReconciliationMatchPanel
            reconciliation={reconciliation}
            currency="PHP"
            selectedStatementLine={line}
            selectedStatementPage={null}
            selectedStatementLineIndex={0}
            candidateLedgerLine={null}
            matchedLedgerLine={null}
            matchedRecord={matchedRecord}
            unmatchedStatementLines={[]}
            ignoredStatementLines={[]}
            readOnly={false}
            allowComment={false}
            canDeleteAnyComment={false}
            currentUserId={1}
            comments={[]}
            isBusy={false}
            onConfirmMatch={vi.fn()}
            onUnmatch={vi.fn()}
            onChooseDifferentEntry={vi.fn()}
            onToggleIgnore={vi.fn()}
            onCreateTransaction={vi.fn()}
            onSelectStatementLine={vi.fn()}
            onFocusStatementLine={vi.fn()}
            onHoverStatementLine={vi.fn()}
            onContinueToReview={vi.fn()}
        />,
    );
}

it('says that the matched entry was voided and offers to unmatch it', () => {
    const html = render(match);
    expect(html).toContain('This entry was voided');
    expect(html).toContain('Unmatch entry');
    expect(html).not.toContain('Create transaction');
});

it('offers to unmatch an entry that is outside the ledger list without calling it voided', () => {
    const html = render({ ...match, entry_status: 'posted' });
    expect(html).not.toContain('This entry was voided');
    expect(html).toContain('Unmatch entry');
});
