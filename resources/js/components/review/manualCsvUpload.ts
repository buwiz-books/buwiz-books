import type { IngestionEnvelope } from '@/types/books';

/** Statements belong to their reconciliation; only a file that was uploaded on the Review page is removed there. */
export function canRemoveUpload(envelope: Pick<IngestionEnvelope, 'source_channel' | 'ingestion_state'>): boolean {
    return (
        envelope.source_channel === 'manual_csv' &&
        (envelope.ingestion_state === 'normalized' || envelope.ingestion_state === 'quarantined')
    );
}

/** Rows can be committed only to an account, so an upload needs one from the start. */
export function canStageUpload(file: Pick<File, 'size'> | null, financialAccountId: string): boolean {
    return file !== null && financialAccountId !== '';
}
