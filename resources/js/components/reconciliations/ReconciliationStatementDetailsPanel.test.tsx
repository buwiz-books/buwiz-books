import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
import type { ReconciliationDetail } from '@/types/books';
import ReconciliationStatementDetailsPanel from './ReconciliationStatementDetailsPanel';

const reconciliation: ReconciliationDetail = {
    id: 'rec-1',
    financial_account_id: 'fa-1',
    financial_account_name: 'Operating account',
    account_kind: 'bank',
    currency_code: 'PHP',
    statement_start_date: '2026-11-01',
    statement_end_date: '2026-11-30',
    opening_balance: '1000.00',
    statement_ending_balance: '1000.00',
    status: 'in_progress',
    statement_lines: [],
    ledger_lines: [],
    matches: [],
};

function render(pageCount: number) {
    const html = renderToStaticMarkup(
        <ReconciliationStatementDetailsPanel
            reconciliation={reconciliation}
            currency="PHP"
            pageCount={pageCount}
            matchedCount={0}
            readOnly={false}
            allowComment
            canDeleteAnyComment={false}
            currentUserId={1}
            comments={[]}
            isBusy={false}
            onSaveDetails={vi.fn()}
            onContinueToMatching={vi.fn()}
            onOpenImportCsv={vi.fn()}
            onOpenReconfigureModal={vi.fn()}
            onFocusStatementLine={vi.fn()}
            onHoverStatementLine={vi.fn()}
        />,
    );
    return html.slice(html.indexOf('Document check'));
}

it('ticks the statement pages and lines only when there are some', () => {
    const empty = render(0);
    expect(empty).toContain('No statement document attached yet');
    expect(empty).not.toContain('lucide-check');
    expect(empty).not.toContain('Currency agrees');
    expect(render(1)).toContain('lucide-check');
});
