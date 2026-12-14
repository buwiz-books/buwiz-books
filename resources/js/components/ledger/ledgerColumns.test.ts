import { describe, expect, it } from 'vitest';
import {
    computeLedgerGrid,
    DEFAULT_LEDGER_COLUMN_VISIBILITY,
    LEDGER_COLUMN_STORAGE_KEY,
    loadLedgerColumnVisibility,
    normalizeLedgerColumnVisibility,
    parseLedgerColumnVisibility,
    saveLedgerColumnVisibility,
} from '@/components/ledger/ledgerColumns';

describe('ledger column visibility', () => {
    it('parses invalid and incomplete persisted values with safe defaults', () => {
        expect(parseLedgerColumnVisibility('not-json')).toEqual(DEFAULT_LEDGER_COLUMN_VISIBILITY);
        expect(parseLedgerColumnVisibility('{"category":false,"department":false}')).toEqual({
            source: true,
            category: false,
            department: false,
            location: true,
            balance: true,
        });
    });

    it('normalizes unknown values without exposing locked columns as toggleable state', () => {
        expect(normalizeLedgerColumnVisibility({ source: false, date: false, credit: false })).toEqual({
            source: false,
            category: true,
            department: true,
            location: true,
            balance: true,
        });
    });

    it('falls back safely when storage throws', () => {
        const throwingStorage = {
            getItem: () => {
                throw new Error('storage blocked');
            },
            setItem: () => {
                throw new Error('storage blocked');
            },
        };
        expect(loadLedgerColumnVisibility(throwingStorage)).toEqual(DEFAULT_LEDGER_COLUMN_VISIBILITY);
        expect(() => saveLedgerColumnVisibility(DEFAULT_LEDGER_COLUMN_VISIBILITY, throwingStorage)).not.toThrow();
    });

    it('round-trips visibility through storage', () => {
        const data = new Map<string, string>();
        const storage = {
            getItem: (key: string) => data.get(key) ?? null,
            setItem: (key: string, value: string) => data.set(key, value),
        };
        const visibility = { source: false, category: true, department: false, location: true, balance: false };
        saveLedgerColumnVisibility(visibility, storage);
        expect(data.has(LEDGER_COLUMN_STORAGE_KEY)).toBe(true);
        expect(loadLedgerColumnVisibility(storage)).toEqual(visibility);
    });

    it('preserves existing desktop grid templates when all columns are visible', () => {
        expect(
            computeLedgerGrid({
                showBalance: false,
                editMode: false,
                visibility: DEFAULT_LEDGER_COLUMN_VISIBILITY,
            }),
        ).toEqual({
            gridTemplateColumns: '4px 54px minmax(120px, 1fr) 30px 114px 92px 74px 90px 90px 22px',
            minWidth: 690,
        });
        expect(
            computeLedgerGrid({
                showBalance: true,
                editMode: true,
                visibility: DEFAULT_LEDGER_COLUMN_VISIBILITY,
            }),
        ).toEqual({
            gridTemplateColumns: '32px 54px minmax(188px, 1fr) 28px 160px 130px 130px 92px 92px 100px 24px',
            minWidth: 1054,
        });
    });

    it('omits hidden columns and reduces minimum width', () => {
        const grid = computeLedgerGrid({
            showBalance: false,
            editMode: false,
            visibility: { source: false, category: false, department: true, location: false, balance: true },
        });
        expect(grid.gridTemplateColumns).toBe('4px 54px minmax(120px, 1fr) 92px 90px 90px 22px');
        expect(grid.minWidth).toBe(690 - 30 - 114 - 74);
    });

    it('only includes balance in single-account view and can hide it there', () => {
        const hiddenBalance = computeLedgerGrid({
            showBalance: true,
            editMode: false,
            visibility: { ...DEFAULT_LEDGER_COLUMN_VISIBILITY, balance: false },
        });
        expect(hiddenBalance.gridTemplateColumns).toBe(
            '4px 52px minmax(112px, 1fr) 28px 96px 82px 68px 88px 88px 20px',
        );
        expect(hiddenBalance.minWidth).toBe(734 - 96);

        const grouped = computeLedgerGrid({
            showBalance: false,
            editMode: false,
            visibility: { ...DEFAULT_LEDGER_COLUMN_VISIBILITY, balance: false },
        });
        expect(grouped.minWidth).toBe(690);
    });
});
