import { Upload } from 'lucide-react';
import { useState } from 'react';
import { Modal } from '@/components/ui/Modal';
import { buildStatementCsv, parseStatementCsv, type ParsedStatementCsvRow } from './helpers';

export interface RefusedStatementCsvRow {
    row: ParsedStatementCsvRow;
    reason: string;
}

interface ImportStatementCsvModalProps {
    accountKind: string;
    open: boolean;
    onClose: () => void;
    /** Resolves with the lines that were left out, or with null when nothing was saved at all. */
    onImport: (rows: ParsedStatementCsvRow[]) => Promise<RefusedStatementCsvRow[] | null>;
    isBusy?: boolean;
}

export function ImportStatementCsvModal({
    accountKind,
    open,
    onClose,
    onImport,
    isBusy = false,
}: ImportStatementCsvModalProps) {
    const [rawCsv, setRawCsv] = useState('');
    const [refusedRows, setRefusedRows] = useState<RefusedStatementCsvRow[]>([]);
    const [savedCount, setSavedCount] = useState(0);
    const { rows: parsedRows, unreadable } = parseStatementCsv(rawCsv);
    const canImport = parsedRows.length > 0 && unreadable.length === 0;

    const startWith = (csv: string) => {
        setRawCsv(csv);
        setRefusedRows([]);
        setSavedCount(0);
    };

    const changeText = (csv: string) => {
        setRawCsv(csv);
        // Without a line under the header, nothing is left to correct.
        if (!csv.trim().includes('\n')) setRefusedRows([]);
    };

    // Closed during an import, the dialog could not say which lines were refused.
    const close = () => {
        if (!isBusy) onClose();
    };

    const handleFileUpload = (e: React.ChangeEvent<HTMLInputElement>) => {
        const file = e.target.files?.[0];
        e.target.value = '';
        if (!file) return;
        const reader = new FileReader();
        reader.onload = () => startWith(typeof reader.result === 'string' ? reader.result : '');
        reader.readAsText(file);
    };

    const handleSubmit = async (e: React.FormEvent) => {
        e.preventDefault();
        if (isBusy || !canImport) return;
        const refused = await onImport(parsedRows);
        if (!refused) return;
        if (refused.length === 0) {
            startWith('');
            onClose();
            return;
        }
        const saved = parsedRows.length - refused.length;
        // The next import would add the saved lines again.
        if (saved > 0) setRawCsv(buildStatementCsv(refused.map(({ row }) => row)));
        setRefusedRows(refused);
        setSavedCount(savedCount + saved);
    };

    return (
        <Modal open={open} onClose={close} title="Import Bank Statement CSV" size="md">
            <form onSubmit={(e) => void handleSubmit(e)} className="space-y-4">
                <p className="text-xs text-slate-600 dark:text-slate-400">
                    Upload or paste a CSV with columns{' '}
                    <code className="font-mono">date,description,reference,amount</code>.{' '}
                    {accountKind === 'credit_card'
                        ? 'Positive amounts represent charges; negative amounts represent payments and refunds.'
                        : 'Positive amounts represent deposits; negative amounts represent withdrawals.'}
                </p>

                {(savedCount === 0 || refusedRows.length === 0) && (
                    <label className="flex cursor-pointer items-center justify-center gap-2 rounded-xl border border-dashed border-slate-300 bg-slate-50 px-4 py-4 text-xs font-semibold text-slate-600 hover:border-[var(--color-app-header-teal)] has-disabled:cursor-not-allowed has-disabled:opacity-50 dark:border-slate-600 dark:bg-slate-800 dark:text-slate-300">
                        <Upload className="h-4 w-4 text-[var(--color-app-header-teal)]" />
                        Choose CSV file
                        <input
                            type="file"
                            accept=".csv,text/csv"
                            disabled={isBusy}
                            onChange={handleFileUpload}
                            className="hidden"
                        />
                    </label>
                )}

                {refusedRows.length > 0 && (
                    <div
                        role="alert"
                        className={`rounded-lg border border-amber-200 bg-amber-50 px-3 py-2 text-xs text-amber-900 dark:border-amber-900/70 dark:bg-amber-950/35 dark:text-amber-100 ${isBusy ? 'invisible' : ''}`}
                    >
                        <p className="font-medium">
                            {savedCount > 0
                                ? `${savedCount} of ${savedCount + refusedRows.length} lines were imported. Only the refused ones are below now. Correct or remove them here, because importing the whole file again would add the others twice.`
                                : 'Nothing was imported. Correct the text below, or choose a corrected file.'}
                        </p>
                        <ul className="mt-1 max-h-32 list-disc space-y-0.5 overflow-y-auto pl-4 wrap-anywhere">
                            {refusedRows.map(({ row, reason }, i) => (
                                <li key={i}>
                                    {row.description} ({row.amount}): {reason}
                                </li>
                            ))}
                        </ul>
                    </div>
                )}

                {unreadable.length > 0 && (
                    <div
                        role="alert"
                        className="rounded-lg border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-800 dark:border-rose-800/50 dark:bg-rose-950/40 dark:text-rose-200"
                    >
                        <p className="font-medium">
                            {unreadable.length === 1 ? 'One line' : `${unreadable.length} lines`} cannot be read.
                            Correct the text below, or choose a corrected file.
                        </p>
                        <ul className="mt-1 max-h-32 list-disc space-y-0.5 overflow-y-auto pl-4 wrap-anywhere">
                            {unreadable.map(({ line, reason }) => (
                                <li key={line}>
                                    Line {line}: {reason}
                                </li>
                            ))}
                        </ul>
                    </div>
                )}

                <textarea
                    aria-label="CSV text"
                    readOnly={isBusy}
                    value={rawCsv}
                    onChange={(e) => changeText(e.target.value)}
                    rows={6}
                    placeholder={
                        'date,description,reference,amount\n2026-12-04,"PESONet Deposit — Acme Retail",OR-8841,112000.00\n2026-12-05,"Office Rent",CHK-412,-68500.00'
                    }
                    className="w-full rounded-lg border border-slate-200 bg-white p-3 font-mono text-xs text-slate-800 outline-none focus:border-[var(--color-app-header-teal)] dark:border-slate-600 dark:bg-slate-800 dark:text-slate-100"
                />

                <div className="flex items-center justify-between text-xs text-slate-600 dark:text-slate-400">
                    <span>
                        {unreadable.length > 0
                            ? 'Nothing is imported until every line can be read'
                            : parsedRows.length > 0
                              ? `${parsedRows.length} statement ${parsedRows.length === 1 ? 'line' : 'lines'} ready to import`
                              : 'Waiting for valid CSV header + rows'}
                    </span>
                </div>

                <div className="flex justify-end gap-2 pt-2">
                    <button
                        type="button"
                        aria-disabled={isBusy}
                        onClick={close}
                        className="cursor-pointer rounded-lg border border-slate-200 bg-white px-4 py-2 text-sm font-semibold text-slate-700 hover:bg-slate-50 dark:hover:bg-slate-600 aria-disabled:cursor-not-allowed aria-disabled:opacity-50 dark:border-slate-600 dark:bg-slate-700 dark:text-slate-200"
                    >
                        Cancel
                    </button>
                    <button
                        type="submit"
                        aria-disabled={isBusy}
                        disabled={!canImport}
                        className="cursor-pointer rounded-lg bg-[var(--color-app-header-teal)] px-4 py-2 text-sm font-semibold text-white hover:bg-[#248f82] disabled:cursor-not-allowed disabled:opacity-50 aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
                    >
                        {isBusy
                            ? 'Importing…'
                            : `Import ${parsedRows.length} ${parsedRows.length === 1 ? 'Line' : 'Lines'}`}
                    </button>
                </div>
            </form>
        </Modal>
    );
}
