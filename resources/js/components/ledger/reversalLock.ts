import type { LedgerRowData } from '@/types/books';

/** A reversal and the entry that it reverses stay as they are, because together they come to zero. */
export function reversalLockReason(row: Pick<LedgerRowData, 'is_reversal' | 'is_reversed'>): string | undefined {
    if (row.is_reversal) return 'A reversing entry cannot be edited';
    if (row.is_reversed) return 'A reversed entry cannot be edited';
    return undefined;
}
