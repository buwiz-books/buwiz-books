import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import type { IngestionEnvelope, IngestionEvent, IngestionItem } from '@/types/books';
import { BankCommitPanel } from './BankCommitPanel';

const item = {
    id: 'item-1',
    ingestion_state: 'normalized',
    review_state: 'ready',
    commit_state: 'commit_failed',
} as unknown as IngestionItem;
const envelope = {
    id: 'envelope-1',
    target_kind: 'ledger_transaction_candidate',
    ingestion_state: 'normalized',
    financial_account_id: 'bank-1',
} as unknown as IngestionEnvelope;

function outcomeEvent(code: string): IngestionEvent {
    return {
        id: 'event-1',
        event_type: 'item.bank_import_commit_outcome',
        metadata: {
            service_result: { outcome: 'conflict', conflict: { code, existing_entry_number: 'PO-000001' } },
        },
    } as unknown as IngestionEvent;
}

function render(events: IngestionEvent[]): string {
    return renderToStaticMarkup(
        <BankCommitPanel
            slug="demo"
            item={item}
            envelope={envelope}
            events={events}
            accounts={[]}
            financialAccounts={[]}
            compatibility={{
                mode: 'staging_optional',
                capabilities: {
                    legacy_direct_commit_permitted: true,
                    staging_ingestion_permitted: true,
                    staging_commit_bridge_permitted: true,
                    staging_commit_bridge_available: true,
                    shadow_comparison_expected: false,
                    shadow_comparison_active: false,
                },
            }}
            compatibilityError={null}
            accountsError={null}
            workspaceRole="owner"
            onDetailReload={vi.fn()}
            onQueueChanged={vi.fn()}
        />,
    );
}

describe('BankCommitPanel', () => {
    it('asks for a confirmation only when the row may repeat an entry', () => {
        expect(render([outcomeEvent('possible_duplicate')])).toContain('This is a different payment than PO-000001');
        expect(render([outcomeEvent('strong_reference_conflict')])).not.toContain('This is a different payment');
        expect(render([])).not.toContain('This is a different payment');
    });
});
