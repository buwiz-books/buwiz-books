import { Info } from 'lucide-react';
import type { ReactNode } from 'react';

/** Remove this when an import starts to apply rules. */
export function RulesNotActiveNotice({ children }: { children: ReactNode }) {
    return (
        <div
            role="note"
            className="flex items-start gap-2 rounded-xl border border-sky-200 bg-sky-50 px-3 py-3 text-sm text-sky-950 dark:border-sky-900/70 dark:bg-sky-950/35 dark:text-sky-100"
        >
            <Info className="mt-0.5 h-4 w-4 shrink-0 text-sky-700 dark:text-sky-300" aria-hidden="true" />
            <p>
                <span className="font-semibold">Rules do not act yet.</span> {children}
            </p>
        </div>
    );
}
