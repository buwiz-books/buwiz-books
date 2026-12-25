import { CheckCircle2, Circle } from 'lucide-react';

export function ReconciliationSaveStatus({ isBusy, isDirty }: { isBusy: boolean; isDirty: boolean }) {
    return (
        <div className="flex items-center gap-1.5 text-[11px] text-slate-400 dark:text-slate-500">
            {isDirty ? (
                <Circle className="h-3.5 w-3.5 text-amber-500" />
            ) : (
                <CheckCircle2 className="h-3.5 w-3.5 text-[#1E7E5F]" />
            )}
            <span>{isBusy ? 'Saving changes…' : isDirty ? 'Unsaved changes' : 'All changes saved'}</span>
        </div>
    );
}
