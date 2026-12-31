import { expect, it, vi } from 'vitest';
import { textsFor } from './texts';

vi.mock('@inertiajs/react', () => ({ usePage: vi.fn() }));

const languages = { fil: { 'Good evening, :name.': 'Magandang gabi, :name.', Empty: '' } };

it('shows the text in the picked language', () => {
    expect(textsFor('fil')('Language')).toBe('Wika');
    expect(textsFor('en')('Language')).toBe('Language');
});

it('shows English when a text has no translation', () => {
    const t = textsFor('fil', languages);
    expect(t('Not translated yet')).toBe('Not translated yet');
    expect(t('Empty')).toBe('Empty');
    expect(textsFor(undefined)('Language')).toBe('Language');
});

it('fills in the values', () => {
    const t = textsFor('fil', languages);
    expect(t('Good evening, :name.', { name: 'Jen' })).toBe('Magandang gabi, Jen.');
    expect(t(':count of :total', { count: 0 })).toBe('0 of :total');
});
