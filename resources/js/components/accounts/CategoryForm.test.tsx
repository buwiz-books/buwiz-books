import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import {
    CategoryForm,
    SUBTYPE_ICONS,
    fieldsFromParent,
    parentChoices,
    type CategoryFormData,
    type ParentCategoryOption,
} from './CategoryForm';
import { subtypeOptions } from '@/lib/coa';

function editForm(changes: Partial<CategoryFormData> = {}, isSystem = false): string {
    return renderToStaticMarkup(
        <CategoryForm
            parentCategories={[]}
            initialData={{ id: 'power', name: 'Power', accountNumber: '60410', accountType: 'expense', ...changes }}
            isSystem={isSystem}
            onSubmit={vi.fn()}
            onCancel={vi.fn()}
            onDeactivate={vi.fn()}
            showTaxLabels
        />,
    );
}

function tag(html: string, pattern: RegExp): string {
    const match = html.match(pattern)?.[0];
    if (!match) throw new Error(`No ${pattern} in the form`);
    return match;
}

const nameInput = /<input[^>]*id="coa-name"[^>]*>/;
const numberInput = /<input[^>]*id="coa-number"[^>]*>/;
const deactivateButton = /<button[^>]*>Deactivate Category<\/button>/;

describe('editing a category', () => {
    it('lets a top category change its name, parent and subtype', () => {
        const html = editForm({ subtype: 'utilities' });
        expect(tag(html, nameInput)).not.toContain('disabled=""');
        expect(tag(html, deactivateButton)).not.toContain('disabled=""');
        expect(html).toContain('Parent Category');
        expect(html).toContain('>Utilities<');
    });

    it('keeps the name and the parent of a system category', () => {
        const html = editForm({ subtype: 'bank_accounts' }, true);
        expect(tag(html, nameInput)).toContain('disabled=""');
        expect(tag(html, deactivateButton)).toContain('disabled=""');
        expect(html).not.toContain('Parent Category');
        expect(html).toContain('>Bank Accounts<');
    });

    it('keeps the type and the subtype when a parent is chosen', () => {
        const parent: ParentCategoryOption = {
            id: 'tax',
            name: 'Input VAT Receivable',
            accountType: 'asset',
            subtype: 'tax_asset',
        };
        expect(fieldsFromParent(parent, true)).toEqual({});
        expect(fieldsFromParent(parent, false)).toEqual({ accountType: 'asset', subtype: 'tax_asset' });
    });

    it('offers only other categories of the same account type as a parent', () => {
        const parents: ParentCategoryOption[] = [
            { id: 'bank', name: 'Bank', accountType: 'asset' },
            { id: 'savings', name: 'Savings', accountType: 'asset' },
            { id: 'loan', name: 'Loan', accountType: 'liability' },
        ];
        expect(parentChoices(parents, { id: 'savings', accountType: 'asset' }).map((p) => p.id)).toEqual(['bank']);
        expect(parentChoices(parents, { accountType: 'asset' })).toEqual(parents);
        expect(parentChoices(parents)).toEqual(parents);
    });
});

it('sets the number only when a category is created', () => {
    const edit = editForm();
    expect(tag(edit, numberInput)).toContain('disabled=""');
    expect(edit).toContain('The number stays the same after the category is created.');

    const create = renderToStaticMarkup(
        <CategoryForm parentCategories={[]} onSubmit={vi.fn()} onCancel={vi.fn()} showTaxLabels />,
    );
    expect(tag(create, numberInput)).not.toContain('disabled=""');
    for (const html of [edit, create]) {
        expect(html).not.toContain('Choose category icon');
    }
});

it('lets only a category without VAT be VAT-exempt', () => {
    const exemptBox = /<input[^>]*type="checkbox"[^>]*>/;
    for (const vat of ['vatable', 'zero_rated'] as const) {
        const box = tag(editForm({ vat_classification: vat, is_vat_exempt: true }), exemptBox);
        expect(box).toContain('disabled=""');
        expect(box).not.toContain('checked=""');
    }
    for (const vat of ['vat_exempt', 'non_vat', null] as const) {
        const box = tag(editForm({ vat_classification: vat, is_vat_exempt: true }), exemptBox);
        expect(box).not.toContain('disabled=""');
        expect(box).toContain('checked=""');
    }
});

it("offers Owner's Draw for an equity category", () => {
    expect(subtypeOptions('equity', false, '')).toContainEqual({ value: 'owner_draw', label: "Owner's Draw" });
    expect(SUBTYPE_ICONS.owner_draw).toBeDefined();
    expect(editForm({ accountType: 'equity', subtype: 'owner_draw' })).toContain('>Owner&#x27;s Draw<');
});
