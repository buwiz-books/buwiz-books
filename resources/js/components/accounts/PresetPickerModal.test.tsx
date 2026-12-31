import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
import type { CoaPresetPreview } from '@/types/books';
import { PresetAppliedCounts, PresetChanges } from './PresetPickerModal';

function preview(changes: Partial<CoaPresetPreview> = {}): CoaPresetPreview {
    return {
        preset_id: 'philippines_smb',
        preset_label: 'Philippines SMB (VAT-Registered)',
        plan_hash: 'hash',
        is_noop: false,
        will_create: [],
        will_reuse: [],
        will_fill_subtype: [],
        will_map: [],
        will_add_tax_codes: [],
        will_link_tax_codes: [],
        changes_preset: false,
        keeps_existing_mappings: 0,
        conflicts: [],
        warnings: [],
        ...changes,
    };
}

it('names the categories that get a subtype from the template', () => {
    const html = renderToStaticMarkup(
        <PresetChanges
            preview={preview({
                will_fill_subtype: [
                    { name: 'Cash on Hand', subtype: 'cash' },
                    { name: 'Rent Expense', subtype: 'rent' },
                ],
            })}
        />,
    );
    expect(html).toContain('Cash on Hand, Rent Expense');
});

it('names the tax codes that the template adds', () => {
    const html = renderToStaticMarkup(
        <PresetChanges
            preview={preview({
                will_add_tax_codes: [
                    { code: 'VAT-12', name: '12% Standard VAT' },
                    { code: 'VAT-ZERO', name: '0% Zero-Rated VAT' },
                ],
                changes_preset: true,
            })}
        />,
    );
    expect(html).toContain('VAT-12, VAT-ZERO');
    expect(html).toContain('This becomes the template of the workspace');
    expect(html).not.toContain('Nothing to do');
});

it('says that nothing more is added when the template leaves something as it is', () => {
    const text = (warnings: string[]) =>
        renderToStaticMarkup(<PresetChanges preview={preview({ is_noop: true, warnings })} />);
    expect(text(['Percentage Tax Payable is left out: 21300 is used by Output VAT Payable.'])).toContain(
        'Nothing more to add.',
    );
    expect(text([])).toContain('this template is already fully applied');
});

it('names the tax codes that get a category, with the category, and keeps each code on one line', () => {
    const withholding = { account_number: '21200', account_name: 'Expanded Withholding Tax Payable' };
    const html = renderToStaticMarkup(
        <PresetChanges
            preview={preview({
                will_link_tax_codes: [
                    {
                        code: 'VAT-12',
                        name: '12% Standard VAT',
                        account_number: '21100',
                        account_name: 'Output VAT Payable',
                    },
                    { code: 'EWT-WI010', name: '5% Professional Fees EWT (Individual)', ...withholding },
                    { code: 'EWT-WC100', name: '5% Rental EWT (Corporate)', ...withholding },
                ],
            })}
        />,
    );
    expect(html.replace(/<[^>]*>/g, '')).toContain(
        '3 tax codes without a category will get one: VAT-12 (21100 Output VAT Payable), EWT-WI010, EWT-WC100 (21200 Expanded Withholding Tax Payable)',
    );
    expect(html).toContain('<span class="whitespace-nowrap">EWT-WI010</span>');
});

it('uses the singular for one tax code that gets a category', () => {
    const code = {
        code: 'VAT-12',
        name: '12% Standard VAT',
        account_number: '21100',
        account_name: 'Output VAT Payable',
    };
    const html = renderToStaticMarkup(<PresetChanges preview={preview({ will_link_tax_codes: [code] })} />);
    expect(html.replace(/<[^>]*>/g, '')).toContain('1 tax code without a category will get one: VAT-12');
});

it('counts the linked tax codes after the template is applied', () => {
    const counts = (tax_codes_linked: number) =>
        renderToStaticMarkup(
            <PresetAppliedCounts applied={{ created: 2, mappings_written: 1, tax_codes_added: 3, tax_codes_linked }} />,
        );
    expect(counts(5)).toContain('2 categories created and 1 mappings set. 3 tax codes added. 5 tax codes linked.');
    expect(counts(1)).toContain('1 tax code linked.');
    expect(counts(0)).not.toContain('linked');
});
