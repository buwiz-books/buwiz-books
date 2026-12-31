import { expect, it } from 'vitest';
import presets from '../../../src/accounting/coa.rs?raw';
import reports from '../../../src/accounting/reports.rs?raw';
import shops from '../../../src/actions/shop_save.rs?raw';
import seeders from '../../../database/seeders/mod.rs?raw';
import { SUBTYPES_BY_TYPE, SUBTYPE_LABELS, TEMPLATE_SUBTYPE_LABELS, subtypeLabel } from './coa';

function namesIn(source: string, pattern: RegExp) {
    return [...source.matchAll(pattern)].map(([, name]) => name);
}

it('has a label for every subtype that the server knows', () => {
    const canonical = reports.split('impl FromStr for CanonicalSubtype')[1].split('unknown canonical subtype')[0];
    const known = namesIn(canonical, /"([a-z_]+)"/g);
    const inTemplates = namesIn(presets, /subtype: "([a-z_]+)"/g);
    const inShops = namesIn(shops, /subtype: "([a-z_]+)"/g);
    const inDemo = namesIn(seeders, /"(?:expense|asset)",\s+Some\("([a-z_]+)"\)/g);
    expect(known).toContain('fx_gain');
    expect(inTemplates).toContain('tax_liability');
    expect(inShops).toEqual(expect.arrayContaining(['payroll_expenses', 'cash_over_short']));
    expect(inDemo).toContain('utilities');

    const labels = new Map(Object.entries({ ...SUBTYPE_LABELS, ...TEMPLATE_SUBTYPE_LABELS }));
    const stored = [...known, ...inTemplates, ...inShops, ...inDemo, ...Object.values(SUBTYPES_BY_TYPE).flat()];
    expect(stored.filter((subtype) => !labels.has(subtype))).toEqual([]);
    expect(new Set(labels.values()).size).toBe(labels.size);
});

it('writes a subtype from an import in words', () => {
    expect(subtypeLabel('fx_gain')).toBe('Foreign Exchange Gain');
    expect(subtypeLabel('time_deposits')).toBe('Time Deposits');
    expect(subtypeLabel(null)).toBe('');
});
