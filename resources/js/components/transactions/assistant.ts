import type { ContextItem } from '@/components/assistant/api';
import type {
    AccountItem,
    DimensionOption,
    LedgerRowData,
    PartyOption,
    TaxCodeOption,
    TransactionType,
} from '@/types/books';
import type { JournalDraftLine, PaySplitLine } from './helpers';

export function ledgerKey(accountId: string, row: LedgerRowData) {
    return `ledger:${accountId}:${row.id}:${row.line_id ?? ''}`;
}

export function ledgerItem(accountId: string, account: string, row: LedgerRowData, currency: string): ContextItem {
    return {
        id: ledgerKey(accountId, row),
        kind: 'Journal entry · account view',
        label: [row.party_name || row.description, row.reference || row.entry_number].filter(Boolean).join(' · '),
        hint: `${account} · ${row.entry_date} · ${currency} ${row.debit} Dr / ${row.credit} Cr`,
        data: {
            number: row.entry_number,
            reference: row.reference ?? '',
            date: row.entry_date,
            status: row.status,
            type: row.transaction_type,
            description: row.description,
            party: row.party_name ?? '',
            category: row.category_name ?? '',
            account,
            currency,
            debit: row.debit,
            credit: row.credit,
            transaction_currency: row.currency_code,
            foreign_debit: row.foreign_debit ?? '',
            foreign_credit: row.foreign_credit ?? '',
            entry_line_count: String(row.line_count),
        },
    };
}

interface Draft {
    activeTab: TransactionType;
    entryDate: string;
    reference: string;
    description: string;
    currencyCode: string;
    functionalCurrency: string;
    exchangeRate: string;
    journalLines: JournalDraftLine[];
    paySplits: PaySplitLine[];
    bankAccountId: string;
    payPartyId: string;
    transferAmount: string;
    fromAccountId: string;
    toAccountId: string;
    accounts: AccountItem[];
    parties: PartyOption[];
    dimensions: DimensionOption[];
    taxCodes: TaxCodeOption[];
}

export function draftItems(draft: Draft): ContextItem[] {
    const { activeTab, currencyCode, functionalCurrency } = draft;
    const account = (id: string) => draft.accounts.find((a) => a.id === id)?.name ?? '';
    const party = (id: string) => draft.parties.find((p) => p.id === id)?.name ?? '';
    const info = { status: 'unsaved draft', type: activeTab, currency: currencyCode };
    const items: ContextItem[] = [];
    function field(id: string, label: string, value: string) {
        items.push({ id, label, kind: 'Draft field', hint: value || 'Blank', data: { ...info, value } });
    }
    field('tx-date', 'Entry date', draft.entryDate);
    field('tx-description', 'Description', draft.description);
    field('tx-reference', 'Reference', draft.reference);
    field('tx-currency', 'Currency', currencyCode);
    if (currencyCode !== functionalCurrency)
        field('tx-fx-rate', `Rate · ${currencyCode} to ${functionalCurrency}`, draft.exchangeRate);

    if (activeTab === 'transfer') {
        field('tx-from', 'Transfer from', account(draft.fromAccountId));
        field('tx-to', 'Transfer to', account(draft.toAccountId));
        field('transfer-amount', 'Transfer amount', draft.transferAmount);
        return items;
    }
    const journal = activeTab === 'journal';
    if (!journal) {
        field('tx-bank', 'Bank or cash', account(draft.bankAccountId));
        field('tx-party', 'Party', party(draft.payPartyId));
    }
    const lines = journal ? draft.journalLines : draft.paySplits;
    lines.forEach((line, index) => {
        const label = `${journal ? 'Line' : 'Split'} ${index + 1}`;
        const values: Record<string, string> = { account: account(line.account_id), description: line.description };
        if ('debit' in line) {
            values.debit = line.debit;
            values.credit = line.credit;
            if (draft.parties.length) values.party = party(line.party_id);
        } else values.amount = line.amount;
        if (draft.taxCodes.length) values.tax = draft.taxCodes.find((t) => t.id === line.tax_code_id)?.code ?? '';
        if (draft.dimensions.length)
            values.dimension = draft.dimensions.find((d) => d.id === line.dimension_id)?.name ?? '';
        const id = `draft:${line.key}`;
        items.push({
            id,
            label,
            kind: journal ? 'Journal line' : 'Allocation',
            hint: Object.values(values).filter(Boolean).join(' · ') || 'Blank',
            data: { ...info, ...values },
        });
        for (const [key, value] of Object.entries(values)) field(`${id}:${key}`, `${label} · ${key}`, value);
    });
    return items;
}
