import { expect, it } from 'vitest';
import { testForVersion } from './presentation';

it('opens the test behind the count even when a rejected revision was tested later', () => {
    const summaries = [
        { rule_version_id: 'rejected', simulation_id: 'new-test' },
        { rule_version_id: 'original', simulation_id: 'original-test' },
    ];
    expect(testForVersion(summaries, 'original')?.simulation_id).toBe('original-test');
    expect(testForVersion(summaries, 'untested')).toBeUndefined();
});
