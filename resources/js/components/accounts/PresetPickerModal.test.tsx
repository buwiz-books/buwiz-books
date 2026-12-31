import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
import type { CoaPresetPreview } from '@/types/books';
import { PresetChanges } from './PresetPickerModal';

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

it('names the tax codes that get a category and keeps each code on one line', () => {
    const html = renderToStaticMarkup(
        <PresetChanges
            preview={preview({
                will_link_tax_codes: [
                    { code: 'EWT-WI010', name: '5% Professional Fees EWT (Individual)' },
                    { code: 'EWT-WC100', name: '5% Rental EWT (Corporate)' },
                ],
            })}
        />,
    );
    expect(html.replace(/<[^>]*>/g, '')).toContain('tax codes without a category will get one: EWT-WI010, EWT-WC100');
    expect(html).toContain('<span class="whitespace-nowrap">EWT-WI010</span>');
});
