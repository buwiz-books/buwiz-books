import { NO_CONNECTION } from '@/lib/connection';
import type { LedgerRowData } from '@/types/books';

export interface MoreRows {
    transactions: LedgerRowData[];
    has_more: boolean;
}

/** Fetches the next rows of a group. The answer is null when the list has changed since, so they do not belong to it. */
export async function fetchMoreRows(url: string, isCurrent: () => boolean): Promise<MoreRows | null> {
    const res = await fetch(url, { headers: { Accept: 'application/json' } }).catch(() => {
        throw new Error(NO_CONNECTION);
    });
    const body = (await res.json().catch(() => null)) as (Partial<MoreRows> & { message?: string }) | null;
    if (!isCurrent()) return null;
    if (!res.ok || !body?.transactions) {
        throw new Error(body?.message || `Could not load more transactions (${res.status}).`);
    }
    return { transactions: body.transactions, has_more: Boolean(body.has_more) };
}
