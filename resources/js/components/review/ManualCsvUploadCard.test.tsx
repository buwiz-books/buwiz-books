import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import type { FinancialAccountOption } from '@/types/books';
import ManualCsvUploadCard from './ManualCsvUploadCard';
import { canRemoveUpload, canStageUpload } from './manualCsvUpload';

describe('canStageUpload', () => {
    it('needs a file and the account that the file belongs to', () => {
        expect(canStageUpload({ size: 10 }, 'bank-1')).toBe(true);
        expect(canStageUpload({ size: 10 }, '')).toBe(false);
        expect(canStageUpload(null, 'bank-1')).toBe(false);
    });
});

describe('canRemoveUpload', () => {
    it('offers it for uploaded CSV files that are still on the Review page', () => {
        expect(canRemoveUpload({ source_channel: 'manual_csv', ingestion_state: 'normalized' })).toBe(true);
        expect(canRemoveUpload({ source_channel: 'manual_csv', ingestion_state: 'quarantined' })).toBe(true);
        expect(canRemoveUpload({ source_channel: 'manual_csv', ingestion_state: 'removed' })).toBe(false);
        expect(canRemoveUpload({ source_channel: 'pdf_statement', ingestion_state: 'normalized' })).toBe(false);
    });
});

describe('ManualCsvUploadCard', () => {
    it('asks for the account instead of offering an upload without one', () => {
        const html = renderToStaticMarkup(
            <ManualCsvUploadCard
                slug="demo"
                canUpload
                financialAccounts={[{ id: 'bank-1', name: 'Operating Bank' } as unknown as FinancialAccountOption]}
                accountsError={null}
                onUploaded={vi.fn()}
            />,
        );
        expect(html).toContain('Choose an account');
        expect(html).not.toContain('Unassigned');
        expect(html).not.toContain('Optional');
    });
});
