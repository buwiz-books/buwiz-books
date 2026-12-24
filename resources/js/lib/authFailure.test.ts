import { describe, expect, it } from 'vitest';
import { authFailure, authFailureOffline } from './authFailure';

describe('authFailure', () => {
    it('says how long a limit lasts, rounded up to minutes', () => {
        expect(authFailure('sendCode', 429, '2881')).toBe('Too many codes were requested. Try again in 49 minutes.');
        expect(authFailure('sendCode', 429, '61')).toBe('Too many codes were requested. Try again in 2 minutes.');
        expect(authFailure('checkCode', 429, '6')).toBe('Too many codes were tried. Try again in a minute.');
        expect(authFailure('checkCode', 429)).toBe('Too many codes were tried. Try again in a minute.');
    });

    it('names another way in, because a stranger can use up the limits of a new browser', () => {
        expect(authFailure('signIn', 429, '360')).toBe(
            'Too many passwords were tried. Try again in 6 minutes, or sign in with an email code.',
        );
        expect(authFailure('sendSignInCode', 429, '360')).toBe(
            'Too many codes were requested. Try again in 6 minutes, or use the link below to set a password.',
        );
        expect(authFailure('sendLink', 429, '2880')).toBe(
            'Too many links were requested. If you got one in the last hour, the newest one still works. Otherwise, try again in 48 minutes.',
        );
    });

    it('asks people to try again when the server or their connection fails', () => {
        for (const status of [500, 502]) {
            expect(authFailure('sendLink', status)).toBe("We couldn't send a link. Try again in a few minutes.");
        }
        expect(authFailureOffline('savePassword')).toBe(
            "We couldn't save your password. Check your internet connection and try again.",
        );
    });

    it('leaves other errors to the error page', () => {
        expect(authFailure('sendCode', 401)).toBeNull();
        expect(authFailure('checkCode', 419)).toBeNull();
    });
});
