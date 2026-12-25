import { Loader2, Trash2 } from 'lucide-react';
import { useState } from 'react';
import { deleteFromWorkspace } from '@/components/review/api';
import { ErrorPanel } from '@/components/review/ingestionUi';

/** Takes an uploaded file out again, together with its rows. */
export function RemoveUploadControl({
    slug,
    envelopeId,
    onRemoved,
}: {
    slug: string;
    envelopeId: string;
    onRemoved: () => void;
}) {
    const [asking, setAsking] = useState(false);
    const [removing, setRemoving] = useState(false);
    const [error, setError] = useState<string | null>(null);

    const remove = async () => {
        setRemoving(true);
        setError(null);
        try {
            await deleteFromWorkspace(
                slug,
                `/ingestion/envelopes/${envelopeId}`,
                'Your current workspace role cannot remove an upload.',
            );
            onRemoved();
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
            setRemoving(false);
        }
    };

    return (
        <div className="mt-3 space-y-3">
            {asking ? (
                <div className="flex flex-col gap-3 rounded-lg border border-rose-200 bg-rose-50 px-3 py-3 sm:flex-row sm:items-center sm:justify-between dark:border-rose-900/70 dark:bg-rose-950/35">
                    <p className="text-sm text-rose-900 dark:text-rose-100">
                        Remove this upload? Its rows leave the Review page and the file is deleted for good.
                    </p>
                    <div className="flex shrink-0 gap-2">
                        <button
                            type="button"
                            onClick={() => setAsking(false)}
                            disabled={removing}
                            className="inline-flex min-h-10 cursor-pointer items-center justify-center rounded-md border border-slate-300 bg-white px-3 py-2 text-sm font-semibold text-slate-700 hover:bg-slate-50 focus:ring-2 focus:ring-[#2a9d8f] focus:outline-none disabled:cursor-not-allowed disabled:opacity-50 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-200 dark:hover:bg-slate-800"
                        >
                            Keep it
                        </button>
                        <button
                            type="button"
                            onClick={() => void remove()}
                            disabled={removing}
                            className="inline-flex min-h-10 cursor-pointer items-center justify-center gap-2 rounded-md bg-rose-600 px-3 py-2 text-sm font-semibold text-white hover:bg-rose-700 focus:ring-2 focus:ring-rose-500 focus:ring-offset-2 focus:outline-none disabled:cursor-not-allowed disabled:opacity-50 dark:focus:ring-offset-slate-900"
                        >
                            {removing && <Loader2 className="h-4 w-4 animate-spin" />}
                            Remove upload
                        </button>
                    </div>
                </div>
            ) : (
                <button
                    type="button"
                    onClick={() => setAsking(true)}
                    className="inline-flex min-h-10 cursor-pointer items-center justify-center gap-2 rounded-md border border-slate-300 px-3 py-2 text-sm font-semibold text-slate-700 hover:bg-slate-50 focus:ring-2 focus:ring-[#2a9d8f] focus:outline-none dark:border-slate-700 dark:text-slate-200 dark:hover:bg-slate-800"
                >
                    <Trash2 className="h-4 w-4" />
                    Remove upload
                </button>
            )}
            {error && <ErrorPanel title="The upload was not removed" message={error} />}
        </div>
    );
}
