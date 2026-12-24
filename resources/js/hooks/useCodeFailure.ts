import { useState } from 'react';
import { codeFailure, codeFailureOffline } from '@/lib/codeFailure';
import type { CodeAction } from '@/lib/codeFailure';

/** Says on the page why a code wasn't sent or checked, where the error page would replace what someone typed. */
export function useCodeFailure() {
    const [failure, setFailure] = useState<string | null>(null);

    const failInPlace = (action: CodeAction) => {
        let reason: string | null = null;
        return {
            onHttpException: (response: { status: number; headers: Record<string, string> }) => {
                reason = codeFailure(action, response.status, response.headers['retry-after']);
                return reason === null;
            },
            onNetworkError: () => {
                reason = codeFailureOffline(action);
                return false;
            },
            onFinish: () => setFailure(reason),
        };
    };

    return { failure, failInPlace, clearFailure: () => setFailure(null) };
}
