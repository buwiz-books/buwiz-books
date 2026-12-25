import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import type { IngestionEnvelope, IngestionEvent, IngestionItem } from '@/types/books';
import { ReconciliationCommitPanel } from './ReconciliationCommitPanel';

const envelope = {
    id: 'envelope-1',
    target_kind: 'reconciliation_statement_candidate',
    ingestion_state: 'normalized',
    financial_account_id: 'card-1',
    source_extraction_id: 'read-1',
} as unknown as IngestionEnvelope;

function render(error: string): string {
    const item = {
        id: 'item-1',
        ingestion_state: 'normalized',
        review_state: 'ready',
        commit_state: 'commit_failed',
        commit_failure_reason: error,
        extraction_id: 'read-1',
        page: 0,
    } as unknown as IngestionItem;
    const event = {
        id: 'event-1',
        event_type: 'item.reconciliation_commit_outcome',
        metadata: { outcome: 'failed', error },
    } as unknown as IngestionEvent;
    return renderToStaticMarkup(
        <ReconciliationCommitPanel
            slug="demo"
            item={item}
            envelope={envelope}
            events={[event]}
            financialAccounts={[]}
            compatibility={null}
            compatibilityError={null}
            workspaceRole="owner"
            evidenceAnchorId="evidence"
            onDetailReload={vi.fn()}
            onQueueChanged={vi.fn()}
        />,
    );
}

describe('ReconciliationCommitPanel', () => {
    it('says in a sentence that the bank line is in the reconciliation with another amount', () => {
        const html = render('statement_line_external_id_conflict:extraction:read-1:line:0');
        expect(html).toContain('This bank line is already in the reconciliation with another amount');
        expect(html).toContain('Remove the statement with its lines and import it again.');
        expect(html).not.toContain('statement_line_external_id_conflict');
    });

    it('shows other reasons as the server gives them', () => {
        expect(render('Statement line amount cannot be zero')).toContain('Statement line amount cannot be zero');
    });
});
