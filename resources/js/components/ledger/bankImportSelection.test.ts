import { describe, expect, it } from 'vitest';
import { isPossibleRepeat, journalsSelectedAfterValidation, selectedAfterValidation } from './bankImportSelection';

const repeat = { valid: true, possibleDuplicate: { entry_number: 'PO-000001' } };

describe('bank import row selection', () => {
    it('does not select a row that the user cleared', () => {
        expect(selectedAfterValidation(repeat)).toBe(true);
        expect(selectedAfterValidation({ ...repeat, cleared: true })).toBe(false);
        expect(selectedAfterValidation({ ...repeat, cleared: false })).toBe(true);
    });

    it('does not select a row that creates nothing', () => {
        for (const reviewOutcome of ['already_imported', 'duplicate', 'conflict'] as const) {
            expect(selectedAfterValidation({ ...repeat, reviewOutcome })).toBe(false);
        }
    });

    it('counts only rows that show the repeat warning', () => {
        expect(isPossibleRepeat(repeat)).toBe(true);
        expect(isPossibleRepeat({ ...repeat, reviewOutcome: 'already_imported' })).toBe(false);
        expect(isPossibleRepeat({ ...repeat, dirty: true })).toBe(false);
        expect(isPossibleRepeat({ valid: true, possibleDuplicate: null })).toBe(false);
    });
});

describe('journal import selection', () => {
    it('leaves out a journal that is not valid or that may be in the books', () => {
        const groups = [
            { reference_number: 'JE-1', valid: true },
            { reference_number: 'JE-2', valid: true, possible_duplicate: { entry_number: 'JV-000001' } },
            { reference_number: 'JE-3', valid: false },
        ];
        expect([...journalsSelectedAfterValidation(groups)]).toEqual(['JE-1']);
    });
});
