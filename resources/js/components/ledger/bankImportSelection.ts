import type { BankImportRowOutcome } from '@/components/review/bankCommit';

interface ReviewRow {
    valid: boolean;
    dirty?: boolean;
    /** The user unticked the row. The choice stays when the row is edited or validated again. */
    cleared?: boolean;
    reviewOutcome?: BankImportRowOutcome;
    possibleDuplicate?: unknown;
}

export function isPossibleRepeat(row: ReviewRow): boolean {
    return row.valid && !row.dirty && !row.reviewOutcome && Boolean(row.possibleDuplicate);
}

export function selectedAfterValidation(row: ReviewRow): boolean {
    const createsNothing =
        row.reviewOutcome === 'already_imported' ||
        row.reviewOutcome === 'duplicate' ||
        row.reviewOutcome === 'conflict';
    return row.valid && !createsNothing && !row.cleared;
}

/** A journal that may be in the books already is imported only when the user ticks it. */
export function journalsSelectedAfterValidation(
    groups: Array<{ reference_number: string; valid: boolean; possible_duplicate?: unknown }>,
): Set<string> {
    return new Set(groups.filter((g) => g.valid && !g.possible_duplicate).map((g) => g.reference_number));
}
