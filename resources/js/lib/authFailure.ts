const TEXTS = {
    signIn: {
        limited: (wait: string) =>
            `Too many passwords were tried. Try again in ${wait}, or sign in with an email code.`,
        failed: "We couldn't sign you in.",
    },
    sendSignInCode: {
        limited: (wait: string) =>
            `Too many codes were requested. Try again in ${wait}, or use the link below to set a password.`,
        failed: "We couldn't send a code.",
    },
    sendCode: {
        limited: (wait: string) => `Too many codes were requested. Try again in ${wait}.`,
        failed: "We couldn't send a code.",
    },
    checkCode: {
        limited: (wait: string) => `Too many codes were tried. Try again in ${wait}.`,
        failed: "We couldn't check the code.",
    },
    confirmPassword: {
        limited: (wait: string) => `Too many passwords were tried. Try again in ${wait}.`,
        failed: "We couldn't check your password.",
    },
    changeTwoFactor: {
        limited: (wait: string) => `Too many tries. Try again in ${wait}.`,
        failed: "We couldn't save the change.",
    },
    sendLink: {
        limited: (wait: string) =>
            `Too many links were requested. If you got one in the last hour, the newest one still works. Otherwise, try again in ${wait}.`,
        failed: "We couldn't send a link.",
    },
    savePassword: {
        limited: (wait: string) => `Too many passwords were sent. Try again in ${wait}.`,
        failed: "We couldn't save your password.",
    },
};

export type AuthAction = keyof typeof TEXTS;

/** Why something didn't work, or null when trying again doesn't help, such as after an ended session. */
export function authFailure(action: AuthAction, status: number, retryAfter?: string): string | null {
    const { limited, failed } = TEXTS[action];
    if (status === 429) {
        const minutes = Math.ceil(Number(retryAfter) / 60);
        return limited(minutes > 1 ? `${minutes} minutes` : 'a minute');
    }
    return status >= 500 ? `${failed} Try again in a few minutes.` : null;
}

export function authFailureOffline(action: AuthAction): string {
    return `${TEXTS[action].failed} Check your internet connection and try again.`;
}
