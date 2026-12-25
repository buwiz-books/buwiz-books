import { Link } from '@inertiajs/react';
import { formatMoney } from '@/lib/money';
import { workspacePath, type UncodedTaxAccount } from '@/types/books';

export function UncodedTaxNotice({
    accounts,
    currency,
    slug,
}: {
    accounts: UncodedTaxAccount[];
    currency: string;
    slug: string;
}) {
    if (accounts.length === 0) return null;

    const hasTax = accounts.some((account) => !account.amount.startsWith('-'));
    const hasReversal = accounts.some((account) => account.amount.startsWith('-'));

    return (
        <section
            aria-labelledby="uncoded-tax"
            className="rounded-xl border border-amber-200 bg-amber-50 px-5 py-4 text-xs text-amber-900 dark:border-amber-800/60 dark:bg-amber-950/40 dark:text-amber-100"
        >
            <h2 id="uncoded-tax" className="text-sm font-semibold">
                Some tax is not in the totals below
            </h2>
            <p className="mt-1">
                {accounts.length === 1 ? 'This account has' : 'These accounts have'} tax on lines without a tax code.
                The totals count only lines with a tax code.
            </p>
            {hasTax && (
                <p className="mt-1">
                    For a sale, a purchase or a withholding of this period, void or amend the entry and put the tax code
                    on the tax line. Leave an opening balance, a transfer between accounts and an entry that is already
                    reversed as they are.
                </p>
            )}
            {hasReversal && (
                <p className="mt-1">
                    A minus amount is the reversal of an entry from another period that had no tax code. You do not need
                    to change it.
                </p>
            )}
            <ul className="mt-3 divide-y divide-amber-200/70 dark:divide-amber-800/50">
                {accounts.map((account) => (
                    <li
                        key={account.account_id}
                        className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1 py-2"
                    >
                        <Link
                            href={workspacePath(slug, `/accounts?selected=${account.account_id}`)}
                            className="font-medium underline underline-offset-2"
                        >
                            {account.account_number} {account.account_name}
                        </Link>
                        <span className="tabular-figures font-mono font-semibold">
                            {formatMoney(account.amount, currency)}
                        </span>
                    </li>
                ))}
            </ul>
        </section>
    );
}
