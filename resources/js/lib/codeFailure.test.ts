import { describe, expect, it } from 'vitest';
import { codeFailure, codeFailureOffline } from './codeFailure';

describe('codeFailure', () => {
    it('says how long a limit lasts, rounded up to minutes', () => {
        expect(codeFailure('send', 429, '2881')).toBe('Too many codes were requested. Try again in 49 minutes.');
        expect(codeFailure('send', 429, '61')).toBe('Too many codes were requested. Try again in 2 minutes.');
        expect(codeFailure('check', 429, '6')).toBe('Too many codes were tried. Try again in a minute.');
        expect(codeFailure('check', 429)).toBe('Too many codes were tried. Try again in a minute.');
    });

    it('asks people to try again when the server or their connection fails', () => {
        for (const status of [500, 502]) {
            expect(codeFailure('send', status)).toBe("We couldn't send a code. Try again in a few minutes.");
        }
        expect(codeFailureOffline('check')).toBe(
            "We couldn't check the code. Check your internet connection and try again.",
        );
    });

    it('leaves other errors to the error page', () => {
        expect(codeFailure('send', 401)).toBeNull();
        expect(codeFailure('check', 419)).toBeNull();
    });
});
