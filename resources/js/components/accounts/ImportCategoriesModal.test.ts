import { expect, it } from 'vitest';
import { validateCsvLocally } from './ImportCategoriesModal';

const header = 'Category Name,Category Number,Parent Name,Parent Category Number,Type,Status,Description';

function validate(...lines: string[]) {
    return validateCsvLocally([header, ...lines].join('\n'));
}

it('explains the rows that the server would refuse', () => {
    const result = validate(
        'Rent,60200,,,Expense,Active,',
        'Power,,,,Expense,Active,',
        'Water,123456789012345678901,,,Expense,Active,',
        'Lease,60200,,,Expense,Active,',
        'Internet,60300,,,Expense,Archived,',
    );
    expect(result.rows.map((r) => [r.row, r.errors])).toEqual([
        [2, undefined],
        [3, ['Category Number is required']],
        [4, ['Category Number can have at most 20 characters']],
        [5, ['Category Number 60200 is already in row 2']],
        [6, ['Unknown status "Archived". Use Active or Deactivated']],
    ]);
    expect([result.valid, result.invalid]).toEqual([1, 4]);
});

it('sends the row numbers of the preview', () => {
    const result = validate('Rent,60200,,,Expense,deactivated,', 'Power,,,,Expense,,', 'Water,60300,,,Expense,,');
    expect(result.rows.flatMap((r) => (r.data ? [[r.data.row, r.data.status]] : []))).toEqual([
        [2, 'deactivated'],
        [4, 'active'],
    ]);
});
