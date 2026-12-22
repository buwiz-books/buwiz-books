import { describe, expect, it } from 'vitest';
import { saveError } from './saveError';

describe('saveError', () => {
    it('prefers the reason for the whole form', () => {
        expect(saveError({ name: 'Name is required', form: 'Books are closed' }, 'Could not save')).toBe(
            'Books are closed',
        );
    });

    it('shows the first field error, then the fallback', () => {
        expect(saveError({ name: 'Name is required' }, 'Could not save')).toBe('Name is required');
        expect(saveError({}, 'Could not save')).toBe('Could not save');
    });
});
