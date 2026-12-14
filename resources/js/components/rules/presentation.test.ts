import { expect, it } from 'vitest';
import { inQueue, listText, testForVersion } from './presentation';

it('distinguishes commas in a value from separators between values', () => {
    expect(listText(['fuel, diesel', 'oil'])).toBe('"fuel, diesel", oil');
    expect(listText(['fuel', 'diesel', 'oil'])).toBe('fuel, diesel, oil');
});

it.each(['disabled', 'enabled'])('keeps a %s original visible while its revision is a draft', (status) => {
    const rule = { status, revision_status: 'draft' };
    expect(inQueue(rule, status)).toBe(true);
    expect(inQueue(rule, 'draft')).toBe(true);
    expect(inQueue(rule, status === 'disabled' ? 'enabled' : 'disabled')).toBe(false);
});

it('opens the test behind the count even when a rejected revision was tested later', () => {
    const summaries = [
        { rule_version_id: 'rejected', simulation_id: 'new-test' },
        { rule_version_id: 'original', simulation_id: 'original-test' },
    ];
    expect(testForVersion(summaries, 'original')?.simulation_id).toBe('original-test');
    expect(testForVersion(summaries, 'untested')).toBeUndefined();
});
