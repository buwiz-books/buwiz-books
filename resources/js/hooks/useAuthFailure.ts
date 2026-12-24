import { useState } from 'react';
import { authFailure, authFailureOffline } from '@/lib/authFailure';
import type { AuthAction } from '@/lib/authFailure';

/** Says on the page why something didn't work, where the error page would replace what someone typed. */
export function useAuthFailure() {
    const [failure, setFailure] = useState<string | null>(null);

    const failInPlace = (action: AuthAction) => {
        let reason: string | null = null;
        return {
            // Screen readers announce the same reason only when it appears again.
            onStart: () => setFailure(null),
            onHttpException: (response: { status: number; headers: Record<string, string> }) => {
                reason = authFailure(action, response.status, response.headers['retry-after']);
                return reason === null;
            },
            onNetworkError: () => {
                reason = authFailureOffline(action);
                return false;
            },
            onFinish: () => setFailure(reason),
        };
    };

    return { failure, failInPlace, clearFailure: () => setFailure(null) };
}
