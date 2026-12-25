import { useState } from 'react';

/** Asks before it closes an approved revision, which cannot be opened again. */
export function DiscardRevisionControl({
    disabled,
    buttonClass,
    onDiscard,
}: {
    disabled: boolean;
    buttonClass: string;
    onDiscard: () => void;
}) {
    const [asking, setAsking] = useState(false);

    if (!asking) {
        return (
            <button type="button" disabled={disabled} onClick={() => setAsking(true)} className={buttonClass}>
                Discard revision
            </button>
        );
    }

    return (
        <div className="flex w-full flex-col gap-3 rounded-lg border border-rose-200 bg-rose-50 px-3 py-3 sm:flex-row sm:items-center sm:justify-between dark:border-rose-900/70 dark:bg-rose-950/35">
            <p className="text-sm text-rose-900 dark:text-rose-100">
                Discard this revision? It can no longer be enabled. The rule itself stays as it is.
            </p>
            <div className="flex shrink-0 gap-2">
                <button type="button" disabled={disabled} onClick={() => setAsking(false)} className={buttonClass}>
                    Keep it
                </button>
                <button
                    type="button"
                    disabled={disabled}
                    onClick={onDiscard}
                    className="inline-flex min-h-10 cursor-pointer items-center justify-center gap-2 rounded-md bg-rose-600 px-3 py-2 text-sm font-semibold text-white hover:bg-rose-700 focus:ring-2 focus:ring-rose-500 focus:ring-offset-2 focus:outline-none disabled:cursor-not-allowed disabled:opacity-50 dark:focus:ring-offset-slate-900"
                >
                    Discard revision
                </button>
            </div>
        </div>
    );
}
