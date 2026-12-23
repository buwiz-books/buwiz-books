const TEXTS = {
    send: { limited: 'Too many codes were requested.', failed: "We couldn't send a code." },
    check: { limited: 'Too many codes were tried.', failed: "We couldn't check the code." },
};

export type CodeAction = keyof typeof TEXTS;

/** Why a code wasn't sent or checked, or null when trying again doesn't help, such as after an ended session. */
export function codeFailure(action: CodeAction, status: number, retryAfter?: string): string | null {
    const { limited, failed } = TEXTS[action];
    if (status === 429) {
        const minutes = Math.ceil(Number(retryAfter) / 60);
        return `${limited} Try again in ${minutes > 1 ? `${minutes} minutes` : 'a minute'}.`;
    }
    return status >= 500 ? `${failed} Try again in a few minutes.` : null;
}

export function codeFailureOffline(action: CodeAction): string {
    return `${TEXTS[action].failed} Check your internet connection and try again.`;
}
