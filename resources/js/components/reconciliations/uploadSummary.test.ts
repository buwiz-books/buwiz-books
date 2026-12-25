import { describe, expect, it } from 'vitest';
import type { SmartUploadCommitResult } from '@/types/books';
import { uploadSummary } from './helpers';

const result = { created: false, matched_count: 0 } as SmartUploadCommitResult;

describe('uploadSummary', () => {
    it('tells how many lines an existing reconciliation got', () => {
        expect(uploadSummary({ ...result, lines_added: 1 })).toBe('Statement uploaded · Added 1 line');
        expect(uploadSummary({ ...result, lines_added: 2, matched_count: 1 })).toBe(
            'Statement uploaded · Added 2 lines · Auto-matched 1 line',
        );
        expect(uploadSummary({ ...result, lines_added: 0 })).toBe('Statement uploaded · No new lines were added');
    });

    it('tells only the matches for a new reconciliation or a file without a reading', () => {
        expect(uploadSummary({ ...result, created: true, lines_added: 3 })).toBe(
            'Statement uploaded and ready for matching',
        );
        expect(uploadSummary({ ...result, matched_count: 2 })).toBe('Statement uploaded · Auto-matched 2 lines');
    });
});
