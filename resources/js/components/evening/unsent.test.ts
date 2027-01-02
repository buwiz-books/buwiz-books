import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { storageOf } from '@/lib/testStorage';
import { hasUnsavedDay } from './unsent';

vi.mock('@inertiajs/react', () => ({ router: {}, usePage: () => ({}) }));

let phone: Map<string, string>;
let tab: Map<string, string>;
beforeEach(() => {
    phone = new Map();
    tab = new Map();
    vi.stubGlobal(
        'localStorage',
        storageOf(() => phone),
    );
    vi.stubGlobal(
        'sessionStorage',
        storageOf(() => tab),
    );
});
afterEach(() => void vi.unstubAllGlobals());

const EMPTY = { shop: 'shop-1', day: '2027-01-18', drawer_now: '', paid_out: [{ what: '', amount: '' }] };
const WORDS = { turn_id: 'turn-1', text: 'Drawer 3,270' };
const rows: Array<[string, string, object, boolean]> = [
    ['words without a card', 'carinderia:day.close:shop-1:card-1', { blanks: EMPTY, words: WORDS }, true],
    ['typed numbers', 'carinderia:day.close:shop-1', { blanks: { ...EMPTY, drawer_now: '1' } }, true],
    ['a save without an answer', 'carwash:day.rest:shop-2:card-2', { blanks: EMPTY, isLocked: true }, true],
    ['a fix', 'carinderia:day.fix:shop-1', { blanks: { ...EMPTY, i_took: '5' } }, true],
    ['an evening with empty boxes', 'carinderia:day.close:shop-1', { blanks: EMPTY }, false],
    ['a cost', 'carinderia:cost.save', { blanks: { amount: '5' } }, false],
];
it.each(rows)('a day that is not saved yet: %s', (_name, name, card, isUnsaved) => {
    for (const storage of [phone, tab]) {
        storage.set(`books.act.1:1:${name}`, JSON.stringify(card));
        expect(hasUnsavedDay('1')).toBe(isUnsaved);
        // Not even that somebody else has one.
        expect(hasUnsavedDay('12')).toBe(false);
        expect(hasUnsavedDay('2')).toBe(false);
        storage.clear();
    }
});
