import { expect, it } from 'vitest';
import { inQueue, testForVersion } from './presentation';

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
