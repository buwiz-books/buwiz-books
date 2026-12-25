import { Loader2 } from 'lucide-react';
import { useState } from 'react';
import { postWorkspaceJson } from '@/components/review/api';
import { ErrorPanel } from '@/components/review/ingestionUi';
import { inputClass, labelClass } from '@/components/transactions/constants';
import type { FinancialAccountOption } from '@/types/books';

/** Gives an upload that came without an account the account that its rows belong to. */
export function AssignAccountForm({
    slug,
    envelopeId,
    currencyCode,
    financialAccounts,
    onAssigned,
}: {
    slug: string;
    envelopeId: string;
    currencyCode: string;
    financialAccounts: FinancialAccountOption[] | null;
    onAssigned: () => void;
}) {
    const [accountId, setAccountId] = useState('');
    const [saving, setSaving] = useState(false);
    const [error, setError] = useState<string | null>(null);

    const accounts = financialAccounts?.filter((account) => account.currency_code === currencyCode) ?? null;

    const assign = async () => {
        setSaving(true);
        setError(null);
        try {
            await postWorkspaceJson(
                slug,
                `/ingestion/envelopes/${envelopeId}/financial-account`,
                { financial_account_id: accountId },
                'Your current workspace role cannot assign an account to an upload.',
            );
            onAssigned();
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        } finally {
            setSaving(false);
        }
    };

    return (
        <div className="mt-3 space-y-3 rounded-lg border border-amber-200 bg-amber-50 px-3 py-3 dark:border-amber-900/70 dark:bg-amber-950/35">
            <div className="flex flex-col gap-3 sm:flex-row sm:items-end">
                <div className="min-w-0 flex-1">
                    <label htmlFor="assign-upload-account" className={labelClass}>
                        This upload has no account yet
                    </label>
                    <select
                        id="assign-upload-account"
                        value={accountId}
                        onChange={(event) => setAccountId(event.target.value)}
                        className={inputClass}
                        disabled={saving || !accounts?.length}
                    >
                        <option value="">Choose an account</option>
                        {accounts?.map((account) => (
                            <option key={account.id} value={account.id}>
                                {account.name}
                                {account.account_mask ? ` · ${account.account_mask}` : ''}
                            </option>
                        ))}
                    </select>
                </div>
                <button
                    type="button"
                    onClick={() => void assign()}
                    disabled={saving || accountId === ''}
                    className="inline-flex min-h-10 cursor-pointer items-center justify-center gap-2 rounded-md bg-[#2a9d8f] px-4 py-2 text-sm font-semibold text-white hover:bg-[#238a7e] focus:ring-2 focus:ring-[#2a9d8f] focus:ring-offset-2 focus:outline-none disabled:cursor-not-allowed disabled:opacity-50 dark:focus:ring-offset-slate-900"
                >
                    {saving && <Loader2 className="h-4 w-4 animate-spin" />}
                    Assign account
                </button>
            </div>
            {accounts?.length === 0 && (
                <p className="text-sm text-amber-900 dark:text-amber-100">
                    There is no financial account in {currencyCode}, the currency of this upload. Add one first.
                </p>
            )}
            {error && <ErrorPanel title="The account was not assigned" message={error} />}
        </div>
    );
}
