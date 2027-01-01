import { describe, expect, it } from 'vitest';
import { convertWithRate, formatMoney, minorUnitsToMoney, moneyToMinorUnits, parseDecimalInput } from './money';

describe('parseDecimalInput', () => {
    it.each([
        ['', ''],
        ['1000.50', '1000.50'],
        ['1,000.50', '1000.50'],
        ['1,234,567', '1234567'],
        ['₱1,000', '1000'],
        ['12.', '12'],
        ['.5', '0.5'],
        ['12,50', null],
        ['12,', null],
        ['1,0000', null],
        ['56,25', null],
        ['-500', null],
        ['(500)', null],
        ['.', null],
        ['abc', null],
    ])('reads %j as %j', (typed, expected) => {
        expect(parseDecimalInput(typed)).toBe(expected);
    });

    it('reads a number below zero only where one is allowed', () => {
        expect(parseDecimalInput('-1,500.25', { allowNegative: true })).toBe('-1500.25');
    });
});

describe('moneyToMinorUnits', () => {
    it.each([
        ['1250.50', 2, 125050n],
        ['1.004', 2, 100n],
        ['1.005', 2, 101n],
        ['-1.005', 2, -101n],
        ['1250.5', 0, 1251n],
        ['0.000000005', 8, 1n],
        ['', 2, 0n],
    ])('rounds %j half up at %i places', (amount, places, expected) => {
        expect(moneyToMinorUnits(amount, places)).toBe(expected);
    });

    it('takes a comma only between thousands', () => {
        expect(moneyToMinorUnits('1,000.50')).toBe(100050n);
        for (const amount of ['12,50', '12,', '(500)']) {
            expect(() => moneyToMinorUnits(amount)).toThrow('amount must be a valid monetary amount');
        }
    });
});

describe('minorUnitsToMoney', () => {
    it.each([
        [100050n, 2, '1000.50'],
        [5n, 2, '0.05'],
        [-5n, 2, '-0.05'],
        [1251n, 0, '1251'],
    ])('writes %s with %i places', (minor, places, expected) => {
        expect(minorUnitsToMoney(minor, places)).toBe(expected);
    });
});

describe('convertWithRate', () => {
    it.each([
        ['100', '56.25', 2, '5625.00'],
        ['100.50', '56.25', 2, '5653.13'],
        ['1', '0.0049', 2, '0.00'],
        ['1', '0.005', 2, '0.01'],
        ['-1', '0.005', 2, '-0.01'],
        ['10', '149.55', 0, '1496'],
    ])('converts %s at %s to %i places, half up', (amount, rate, places, expected) => {
        expect(convertWithRate(amount, rate, places)).toBe(expected);
    });
});

describe('formatMoney', () => {
    it.each([
        ['1234567.891', 'PHP', undefined, '₱1,234,567.89'],
        ['-1250.5', 'PHP', undefined, '-₱1,250.50'],
        ['-1250.5', 'PHP', { accountingNegative: true }, '(₱1,250.50)'],
        ['1250.5', 'JPY', undefined, '¥1,251'],
        ['10', 'USD', { showCode: true }, 'USD 10.00'],
        [null, 'PHP', undefined, '₱0.00'],
        ['2700.00000000', 'PHP', { hideZeroCentavos: true }, '₱2,700'],
        ['0.05', 'PHP', { hideZeroCentavos: true }, '₱0.05'],
        ['90.55500000', 'PHP', { everyDigit: true }, '₱90.555'],
        ['0.001', 'PHP', { everyDigit: true }, '₱0.001'],
        ['90', 'PHP', { everyDigit: true }, '₱90.00'],
        ['90.00000000', 'PHP', { everyDigit: true, hideZeroCentavos: true }, '₱90'],
        ['90.5', 'JPY', { everyDigit: true }, '¥90.5'],
    ])('shows %s %s', (amount, currency, options, expected) => {
        expect(formatMoney(amount, currency, options)).toBe(expected);
    });
});
