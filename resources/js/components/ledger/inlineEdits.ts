import { NO_CONNECTION } from '@/lib/connection';
import { getJsonHeaders } from '@/lib/csrf';
import type { LedgerRowData } from '@/types/books';
import type { BatchUpdatePayload } from './BatchActionBar';
import type { InlineRowEdit } from './LedgerRow';

export type PendingRowEdit = InlineRowEdit & {
    rowId: string;
    line_account_id?: string;
    /** Kept with the edit, because a search can take the row off the page before the edit is applied. */
    row?: LedgerRowData;
};

/** Says which entry a problem of a batch change is about. */
export function nameEntry(row: LedgerRowData | undefined, message: string): string {
    const name = [row?.entry_number, row?.description].filter(Boolean).join(' ');
    return name ? `${name}: ${message}` : message;
}

/** Says what a change of several entries did. Entries that already had the values are not updated. */
export function describeUpdate(result: { updated_count: number; unchanged_count?: number }): string {
    const { updated_count: updated, unchanged_count: unchanged = 0 } = result;
    if (updated === 0 && unchanged > 0) return 'The selected transactions already have these values.';
    return `Updated ${updated} transaction${updated !== 1 ? 's' : ''}.`;
}

async function applyEdit(url: string, edit: PendingRowEdit, updates: BatchUpdatePayload) {
    const res = await fetch(url, {
        method: 'PATCH',
        headers: getJsonHeaders(),
        body: JSON.stringify({
            ids: [edit.rowId],
            updates,
            ...(edit.line_account_id && { line_account_id: edit.line_account_id }),
        }),
    }).catch(() => {
        throw new Error(NO_CONNECTION);
    });
    if (!res.ok) {
        const errBody = (await res.json().catch(() => null)) as { message?: string; error?: string } | null;
        const message = errBody?.message || errBody?.error || `Failed to update transaction (${res.status})`;
        return { updated: 0, unchanged: 0, errors: [message] };
    }
    const data = (await res.json()) as {
        updated_count: number;
        unchanged_count?: number;
        errors?: Array<{ id: string; message: string }>;
    };
    if (typeof data.updated_count !== 'number') {
        throw new Error('Unexpected batch update response from the server.');
    }
    return {
        updated: data.updated_count,
        unchanged: data.unchanged_count ?? 0,
        errors: (data.errors ?? []).map((e) => e.message),
    };
}

/**
 * Saves the edits one after another and returns the ones that are still open: those that were refused and,
 * when a request gets no usable answer, that one and all that come after it.
 */
export async function applyInlineEdits(
    url: string,
    edits: Record<string, PendingRowEdit>,
): Promise<{ updated: number; unchanged: number; errors: string[]; remaining: Record<string, PendingRowEdit> }> {
    // Apply dimension-only line edits before party/category reclassifications or amendments on the same journal
    const ordered = Object.entries(edits).sort(([, a], [, b]) => {
        const aAmends = a.party_id !== undefined || a.account_id !== undefined ? 1 : 0;
        const bAmends = b.party_id !== undefined || b.account_id !== undefined ? 1 : 0;
        return aAmends - bAmends;
    });
    const errors: string[] = [];
    const remaining: Record<string, PendingRowEdit> = {};
    let updated = 0;
    let unchanged = 0;

    for (const [index, [editKey, edit]] of ordered.entries()) {
        const updates: BatchUpdatePayload = {};
        if (edit.party_id !== undefined) updates.party_id = edit.party_id;
        if (edit.account_id !== undefined) updates.account_id = edit.account_id;
        if (edit.department_id !== undefined) updates.department_id = edit.department_id;
        if (edit.location_id !== undefined) updates.location_id = edit.location_id;
        if (Object.keys(updates).length === 0) continue;

        try {
            const result = await applyEdit(url, edit, updates);
            updated += result.updated;
            unchanged += result.unchanged;
            if (result.errors.length > 0) {
                errors.push(...result.errors.map((message) => nameEntry(edit.row, message)));
                remaining[editKey] = edit;
            }
        } catch (err) {
            errors.push(nameEntry(edit.row, err instanceof Error ? err.message : 'Failed to apply inline edits.'));
            Object.assign(remaining, Object.fromEntries(ordered.slice(index)));
            break;
        }
    }
    return { updated, unchanged, errors, remaining };
}
