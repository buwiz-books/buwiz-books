import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
import type { ParallelWorkspaceAuthority } from './parallelRun';
import { ParallelRunPanel } from './ParallelRunPanel';

function panel(mode: string, system = 'quickbooks_online') {
    const authority: ParallelWorkspaceAuthority = {
        current_authoritative_system: system,
        migration_interaction_mode: mode,
        parallel_run_write_policy: mode === 'quickbooks_authoritative_shadow' ? 'hard_read_only' : null,
        comparison_epoch: 1,
    };
    return renderToStaticMarkup(
        <ParallelRunPanel
            slug="acme"
            batchId="batch"
            batchKind="initial_migration"
            workspaceAuthority={authority}
            canManage
            role="owner"
        />,
    );
}

const limit = 'Books cannot yet take over rows that are entered in QuickBooks after the import';

it('says before and during the comparison period what Books cannot take over', () => {
    expect(panel('migration_trial')).toContain(limit);
    expect(panel('quickbooks_authoritative_shadow')).toContain(limit);
    expect(panel('books_authoritative', 'books')).not.toContain(limit);
});
