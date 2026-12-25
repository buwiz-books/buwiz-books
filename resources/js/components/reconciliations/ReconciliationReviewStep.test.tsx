import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
import type { ReconciliationDetail, StatementLineItem } from '@/types/books';
import { computeReconciliationSummary } from './helpers';
import ReconciliationReviewStep from './ReconciliationReviewStep';

function line(id: string, amount: string, status: StatementLineItem['status']): StatementLineItem {
    return {
        id,
        reconciliation_id: 'rec-1',
        transaction_date: '2026-11-05',
        description: id,
        amount,
        status,
    };
}

function render(statementLines: StatementLineItem[], allowFinalize = true) {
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
        statement_lines: statementLines,
        ledger_lines: [],
        matches: [],
    };
    return renderToStaticMarkup(
        <ReconciliationReviewStep
            reconciliation={reconciliation}
            currency="PHP"
            summary={computeReconciliationSummary({
                openingBalance: reconciliation.opening_balance,
                statementEndingBalance: reconciliation.statement_ending_balance,
                statementLines,
                ledgerLines: [],
                matches: [],
                currency: 'PHP',
            })}
            statementConfirmed={statementLines.length > 0}
            pageCount={1}
            pageByLineId={new Map()}
            unmatchedStatementLines={statementLines.filter((l) => l.status === 'unmatched')}
            ignoredStatementLines={statementLines.filter((l) => l.status === 'ignored')}
            matchedCount={0}
            totalCount={statementLines.length}
            readOnly={false}
            allowFinalize={allowFinalize}
            allowReopen
            allowComment
            canDeleteAnyComment={false}
            currentUserId={1}
            comments={[]}
            isBusy={false}
            onGoToStatement={vi.fn()}
            onGoToMatching={vi.fn()}
            onOpenFinalizeModal={vi.fn()}
            onOpenReopenModal={vi.fn()}
            onOpenReconfigureModal={vi.fn()}
            onFocusStatementLine={vi.fn()}
            onHoverStatementLine={vi.fn()}
        />,
    );
}

it('is ready to finalize when each line is matched or ignored', () => {
    const open = render([line('refund', '500.00', 'unmatched'), line('fee', '-500.00', 'unmatched')]);
    expect(open).toContain('Not ready to finalize');
    expect(open).toContain('Resolve the 2 remaining lines first.');
    expect(open).not.toContain('data-finalize-reconciliation');

    const resolved = render([line('refund', '500.00', 'ignored'), line('fee', '-500.00', 'ignored')]);
    expect(resolved).not.toContain('Not ready to finalize');
    expect(resolved).toContain('data-finalize-reconciliation');
});

it('ticks a statement as confirmed only when there is one', () => {
    const tick = /lucide-check[^"]*"[^>]*>(?:(?!<li).)*<span>Statement confirmed/;
    expect(render([line('fee', '-500.00', 'ignored')])).toMatch(tick);
    expect(render([])).not.toMatch(tick);
});

it('tells a member who may only match who can finalize', () => {
    const html = render([line('fee', '-500.00', 'ignored')], false);
    expect(html).not.toContain('data-finalize-reconciliation');
    expect(html).toContain('An owner, admin or accountant can finalize it.');
});
