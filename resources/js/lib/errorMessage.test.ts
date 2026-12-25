import { describe, expect, it } from 'vitest';
import { extractErrorMessage } from './errorMessage';

describe('extractErrorMessage', () => {
    it('extracts JSON or plain error messages and ignores HTML error pages', () => {
        expect(extractErrorMessage('{"message":"Preview is stale"}', 'fallback')).toBe('Preview is stale');
        expect(extractErrorMessage('{"error":"Forbidden"}', 'fallback')).toBe('Forbidden');
        expect(extractErrorMessage('Statement line already matched', 'fallback')).toBe(
            'Statement line already matched',
        );
        expect(extractErrorMessage('<html>500</html>', 'fallback')).toBe('fallback');
        expect(extractErrorMessage('   ', 'fallback')).toBe('fallback');
    });
    it('uses the fallback for JSON that has no reason to show', () => {
        for (const body of ['{"detail":"x"}', '{"message":" "}', '{"message":{"a":1}}', '[]', 'null', '"x"'])
            expect(extractErrorMessage(body, 'fallback')).toBe('fallback');
    });
});
