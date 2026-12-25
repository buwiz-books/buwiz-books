import type { ComboboxOption } from '@/components/ui/Combobox';
import { ACCOUNT_TYPE_LABELS } from '@/lib/coa';
import { convertWithRate, getCurrencyMeta, minorUnitsToMoney, moneyToMinorUnits, parseDecimalInput } from '@/lib/money';
import { saveError } from '@/lib/saveError';
import type {
    AccountItem,
    AccountType,
    DimensionOption,
    JournalEntryDetail,
    JournalLineItem,
    PartyOption,
    TaxCodeOption,
} from '@/types/books';

export interface JournalDraftLine {
    key: string;
    /** The stored line that this line comes from. A copy keeps it, a new line has none. */
    line_id?: string;
    account_id: string;
    description: string;
    debit: string;
    credit: string;
    party_id: string;
    tax_code_id: string;
    dimension_id: string;
    currency_code?: string;
    exchange_rate?: string;
    foreign_debit?: string;
    foreign_credit?: string;
    original_debit?: string;
    original_credit?: string;
}

export interface PaySplitLine {
    key: string;
    account_id: string;
    description: string;
    amount: string;
    tax_code_id: string;
    dimension_id: string;
}

export interface JournalBalanceSummary {
    totalDebit: string;
    totalCredit: string;
    difference: string;
    differenceMinor: bigint;
    hasNegative: boolean;
    hasIncompleteLine: boolean;
    validLineCount: number;
    isBalanced: boolean;
}

export function createDraftKey(prefix = 'line'): string {
    return `${prefix}-${Math.random().toString(36).slice(2, 10)}`;
}

export function buildAccountComboboxOptions(accounts: AccountItem[]): ComboboxOption[] {
    return accounts
        .filter((a) => a.is_active !== false && a.status !== 'deactivated' && a.status !== 'archived')
        .map((a) => ({
            value: a.id,
            label: a.account_number ? `${a.account_number} · ${a.name}` : a.name,
            group: ACCOUNT_TYPE_LABELS[a.account_type as AccountType] ?? a.account_type,
        }));
}

export function buildBankCashOptions(accounts: AccountItem[]): ComboboxOption[] {
    const preferred = accounts.filter(
        (a) => a.is_active !== false && (a.account_type === 'asset' || a.account_type === 'liability'),
    );
    const list = preferred.length > 0 ? preferred : accounts;
    return buildAccountComboboxOptions(list);
}

export function buildPartyOptions(parties: PartyOption[]): ComboboxOption[] {
    return parties.map((p) => ({
        value: p.id,
        label: p.name,
        group: p.party_type ? p.party_type.charAt(0).toUpperCase() + p.party_type.slice(1) : undefined,
    }));
}

export function buildTaxCodeOptions(taxCodes: TaxCodeOption[]): ComboboxOption[] {
    return taxCodes.map((t) => ({
        value: t.id,
        label: `${t.code} — ${t.name}${t.atc_code ? ` (${t.atc_code})` : ''}`,
        group: t.tax_type.toUpperCase(),
    }));
}

export function buildDimensionOptions(dimensions: DimensionOption[]): ComboboxOption[] {
    return dimensions.map((d) => ({
        value: d.id,
        label: `${d.code} · ${d.name}`,
        group: d.dimension_type.charAt(0).toUpperCase() + d.dimension_type.slice(1),
    }));
}

export const AMOUNT_HINT = 'Enter a positive number, such as 1,000.50.';
export const SIGNED_AMOUNT_HINT = 'Enter a number, such as 1,000.50.';

export function normalizeDecimalString(value: string | null | undefined): string {
    const trimmed = value?.trim() ?? '';
    if (['', '.', '-', '-.'].includes(trimmed)) return '0';
    return parseDecimalInput(trimmed, { allowNegative: true }) ?? trimmed;
}

export function todayInTimezone(timeZone?: string | null): string {
    try {
        return new Intl.DateTimeFormat('en-CA', {
            timeZone: timeZone || undefined,
            year: 'numeric',
            month: '2-digit',
            day: '2-digit',
        }).format(new Date());
    } catch {
        const now = new Date();
        const y = now.getFullYear();
        const m = String(now.getMonth() + 1).padStart(2, '0');
        const d = String(now.getDate()).padStart(2, '0');
        return `${y}-${m}-${d}`;
    }
}

/** The date that a reversal starts with: today, but never before the entry that it reverses. */
export function reversalDate(entryDate: string, timeZone?: string | null): string {
    const today = todayInTimezone(timeZone);
    return today > entryDate ? today : entryDate;
}

/**
 * Safe BigInt minor-unit parser for live form typing (e.g. "12.", ".5", "").
 * Never uses floating-point arithmetic and never throws during partial typing.
 */
export function safeMoneyToMinorUnits(value: string | null | undefined, minorUnits = 2): bigint {
    const normalized = normalizeDecimalString(value);
    try {
        return moneyToMinorUnits(normalized, minorUnits);
    } catch {
        return 0n;
    }
}

export function hasPositiveMoney(value: string | null | undefined, currency: string): boolean {
    const minor = getCurrencyMeta(currency).minorUnits;
    return safeMoneyToMinorUnits(value, minor) > 0n;
}

export function computeJournalBalance(lines: JournalDraftLine[], currency: string): JournalBalanceSummary {
    const minor = getCurrencyMeta(currency).minorUnits;
    let debitSum = 0n;
    let creditSum = 0n;
    let hasNegative = false;
    let hasIncompleteLine = false;
    let validLineCount = 0;

    for (const line of lines) {
        const d = safeMoneyToMinorUnits(line.debit, minor);
        const c = safeMoneyToMinorUnits(line.credit, minor);
        if (d < 0n || c < 0n) {
            hasNegative = true;
        }
        const hasAnyAmount = d > 0n || c > 0n;
        if (d > 0n && c > 0n) {
            hasIncompleteLine = true;
        }
        if (hasAnyAmount && !line.account_id) {
            hasIncompleteLine = true;
        }
        if (!hasAnyAmount && (line.debit.trim() !== '' || line.credit.trim() !== '')) {
            hasIncompleteLine = true;
        }

        debitSum += d;
        creditSum += c;
        if (line.account_id && ((d > 0n && c === 0n) || (c > 0n && d === 0n))) {
            validLineCount++;
        }
    }

    const diffMinor = debitSum >= creditSum ? debitSum - creditSum : creditSum - debitSum;

    return {
        totalDebit: minorUnitsToMoney(debitSum, minor),
        totalCredit: minorUnitsToMoney(creditSum, minor),
        difference: minorUnitsToMoney(diffMinor, minor),
        differenceMinor: debitSum - creditSum,
        hasNegative,
        hasIncompleteLine,
        validLineCount,
        isBalanced:
            !hasNegative && !hasIncompleteLine && validLineCount >= 2 && debitSum > 0n && debitSum === creditSum,
    };
}

export function computePaySplitsTotal(lines: PaySplitLine[], currency: string): string {
    const minor = getCurrencyMeta(currency).minorUnits;
    let totalMinor = 0n;
    for (const line of lines) {
        const amt = safeMoneyToMinorUnits(line.amount, minor);
        if (amt > 0n) totalMinor += amt;
    }
    return minorUnitsToMoney(totalMinor, minor);
}

export function arePaySplitsComplete(lines: PaySplitLine[], currency: string): boolean {
    const minor = getCurrencyMeta(currency).minorUnits;
    let validCount = 0;
    for (const line of lines) {
        const amt = safeMoneyToMinorUnits(line.amount, minor);
        const hasInput = Boolean(line.account_id || line.amount.trim() || line.description.trim());
        if (!hasInput) continue;
        if (!line.account_id || amt <= 0n) {
            return false;
        }
        validCount++;
    }
    return validCount >= 1;
}

/** Names the first line that has some input but is not complete. The saved entry would not have such a line. */
export function incompleteJournalLine(lines: JournalDraftLine[], currency: string): string | null {
    // An entry keeps at least two lines.
    const advice = lines.length > 2 ? 'Complete the line or remove it.' : 'Complete the line.';
    for (const [idx, line] of lines.entries()) {
        const tags = [line.party_id, line.tax_code_id, line.dimension_id];
        if (![line.account_id, line.description, line.debit, line.credit, ...tags].some((value) => value.trim())) {
            continue;
        }
        const name = `Line ${idx + 1}`;
        if (parseDecimalInput(line.debit) === null || parseDecimalInput(line.credit) === null) {
            return `${name}: ${AMOUNT_HINT}`;
        }
        if (!line.account_id) return `${name} has no account. ${advice}`;
        if (hasPositiveMoney(line.debit, currency) === hasPositiveMoney(line.credit, currency)) {
            return `${name} needs either a debit or a credit. ${advice}`;
        }
    }
    return null;
}

/** Names the first split that has some input but is not complete. The saved entry would not have such a split. */
export function incompletePaySplit(splits: PaySplitLine[], currency: string): string | null {
    // A payment keeps at least one split.
    const advice = splits.length > 1 ? 'Complete the split or remove it.' : 'Complete the split.';
    for (const [idx, split] of splits.entries()) {
        const tags = [split.tax_code_id, split.dimension_id];
        if (![split.account_id, split.description, split.amount, ...tags].some((value) => value.trim())) continue;
        const name = `Split ${idx + 1}`;
        if (parseDecimalInput(split.amount) === null) return `${name}: ${AMOUNT_HINT}`;
        if (!split.account_id) return `${name} has no category. ${advice}`;
        if (!hasPositiveMoney(split.amount, currency)) {
            return `${name} has no amount. ${advice}`;
        }
    }
    return null;
}

function toBaseAndForeignAmounts(params: {
    enteredAmount: string;
    entryCurrency: string;
    functionalCurrency: string;
    exchangeRate: string;
}): { baseAmount: string; foreignAmount: string; rate: string } {
    const { enteredAmount, entryCurrency, functionalCurrency, exchangeRate } = params;
    const entryMinor = getCurrencyMeta(entryCurrency).minorUnits;
    const funcMinor = getCurrencyMeta(functionalCurrency).minorUnits;
    const normalizedEntered = minorUnitsToMoney(safeMoneyToMinorUnits(enteredAmount, entryMinor), entryMinor);
    const zeroFunc = minorUnitsToMoney(0n, funcMinor);

    if (entryCurrency === functionalCurrency) {
        return {
            baseAmount: normalizedEntered,
            foreignAmount: zeroFunc,
            rate: '1',
        };
    }

    const safeRate = normalizeDecimalString(exchangeRate) || '1';
    let baseAmount = normalizedEntered;
    try {
        baseAmount = convertWithRate(normalizedEntered, safeRate, funcMinor);
    } catch {
        baseAmount = normalizedEntered;
    }

    return {
        baseAmount,
        foreignAmount: normalizedEntered,
        rate: safeRate,
    };
}

export function buildJournalPayloadLines(params: {
    lines: JournalDraftLine[];
    entryCurrency: string;
    functionalCurrency: string;
    exchangeRate: string;
}): JournalLineItem[] {
    const { lines, entryCurrency, functionalCurrency, exchangeRate } = params;
    const entryMinor = getCurrencyMeta(entryCurrency).minorUnits;
    const funcMinor = getCurrencyMeta(functionalCurrency).minorUnits;
    const zeroBase = minorUnitsToMoney(0n, funcMinor);
    const zeroForeign = minorUnitsToMoney(0n, entryMinor);

    return lines
        .filter((l) => {
            if (!l.account_id) return false;
            const d = safeMoneyToMinorUnits(l.debit, entryMinor);
            const c = safeMoneyToMinorUnits(l.credit, entryMinor);
            return (d > 0n && c === 0n) || (c > 0n && d === 0n);
        })
        .map((l, idx) => {
            const lineCurrency = l.currency_code || entryCurrency;
            const lineRate = l.exchange_rate || exchangeRate || '1';
            const dMinor = safeMoneyToMinorUnits(l.debit, entryMinor);
            const isDebit = dMinor > 0n;
            const entered = isDebit ? l.debit : l.credit;
            const { baseAmount, foreignAmount, rate } = toBaseAndForeignAmounts({
                enteredAmount: entered,
                entryCurrency: lineCurrency,
                functionalCurrency,
                exchangeRate: lineRate,
            });
            const isForeign = lineCurrency !== functionalCurrency;
            const unchangedForeignDebit =
                isForeign &&
                isDebit &&
                l.original_debit &&
                l.foreign_debit &&
                safeMoneyToMinorUnits(entered, entryMinor) === safeMoneyToMinorUnits(l.foreign_debit, entryMinor);
            const unchangedForeignCredit =
                isForeign &&
                !isDebit &&
                l.original_credit &&
                l.foreign_credit &&
                safeMoneyToMinorUnits(entered, entryMinor) === safeMoneyToMinorUnits(l.foreign_credit, entryMinor);
            const finalBase = unchangedForeignDebit
                ? l.original_debit!
                : unchangedForeignCredit
                  ? l.original_credit!
                  : baseAmount;

            return {
                id: l.line_id,
                line_number: idx + 1,
                account_id: l.account_id,
                description: l.description.trim() || null,
                debit: isDebit ? finalBase : zeroBase,
                credit: isDebit ? zeroBase : finalBase,
                currency_code: lineCurrency,
                exchange_rate: isForeign ? rate : '1',
                foreign_debit: isForeign && isDebit ? foreignAmount : zeroForeign,
                foreign_credit: isForeign && !isDebit ? foreignAmount : zeroForeign,
                party_id: l.party_id || null,
                tax_code_id: l.tax_code_id || null,
                dimension_id: l.dimension_id || null,
            };
        });
}

/**
 * What the entry page sends to save a draft: the fields that it edits, the rest as it is stored, and the
 * time of the draft that it shows, because a draft that changed since then is not saved.
 */
export function buildDraftUpdate(params: {
    entry: JournalEntryDetail;
    entryDate: string;
    description: string;
    reference: string;
    lines: JournalDraftLine[];
    functionalCurrency: string;
}) {
    const { entry, entryDate, description, reference, lines, functionalCurrency } = params;
    const entryCurrency = entry.currency_code || functionalCurrency;
    const exchangeRate = entry.lines?.[0]?.exchange_rate || '1';

    return {
        expected_updated_at: entry.updated_at,
        entry_date: entryDate,
        description: description.trim(),
        reference: reference.trim() || null,
        party_id: entry.party_id ?? null,
        currency_code: entryCurrency,
        exchange_rate: entryCurrency !== functionalCurrency ? exchangeRate : null,
        lines: buildJournalPayloadLines({ lines, entryCurrency, functionalCurrency, exchangeRate }).map((line) => ({
            ...line,
        })),
    };
}

/** Why a draft was not saved or posted. A draft that someone else changed is shown again as they left it. */
export function draftError(errors: Record<string, string>, action: 'save' | 'post'): string {
    const reason = saveError(errors, action === 'save' ? 'Could not update draft' : 'Could not post entry');
    if (reason !== 'This entry has changed since it was read.') return reason;
    const outcome = action === 'save' ? 'your changes were not saved' : 'it was not posted';
    return `Someone else changed this entry, so ${outcome}. The page now shows the latest version.`;
}

export function buildPayJournalLines(params: {
    mode: 'pay_in' | 'pay_out';
    bankAccountId: string;
    partyId: string;
    description: string;
    splits: PaySplitLine[];
    currency: string;
    functionalCurrency: string;
    exchangeRate: string;
}): JournalLineItem[] {
    const { mode, bankAccountId, partyId, description, splits, currency, functionalCurrency, exchangeRate } = params;
    const entryMinor = getCurrencyMeta(currency).minorUnits;
    const funcMinor = getCurrencyMeta(functionalCurrency).minorUnits;
    const isForeign = currency !== functionalCurrency;
    const zeroBase = minorUnitsToMoney(0n, funcMinor);
    const zeroForeign = minorUnitsToMoney(0n, entryMinor);

    const validSplits = splits.filter((s) => s.account_id && safeMoneyToMinorUnits(s.amount, entryMinor) > 0n);

    let totalBaseMinor = 0n;
    let totalForeignMinor = 0n;

    const splitLines: JournalLineItem[] = validSplits.map((split, idx) => {
        const { baseAmount, foreignAmount, rate } = toBaseAndForeignAmounts({
            enteredAmount: split.amount,
            entryCurrency: currency,
            functionalCurrency,
            exchangeRate,
        });
        totalBaseMinor += safeMoneyToMinorUnits(baseAmount, funcMinor);
        totalForeignMinor += safeMoneyToMinorUnits(foreignAmount, entryMinor);

        return {
            line_number: idx + 2,
            account_id: split.account_id,
            description: split.description.trim() || description || null,
            debit: mode === 'pay_out' ? baseAmount : zeroBase,
            credit: mode === 'pay_in' ? baseAmount : zeroBase,
            currency_code: currency,
            exchange_rate: isForeign ? rate : '1',
            foreign_debit: isForeign && mode === 'pay_out' ? foreignAmount : zeroForeign,
            foreign_credit: isForeign && mode === 'pay_in' ? foreignAmount : zeroForeign,
            party_id: partyId || null,
            tax_code_id: split.tax_code_id || null,
            dimension_id: split.dimension_id || null,
        };
    });

    const totalBase = minorUnitsToMoney(totalBaseMinor, funcMinor);
    const totalForeign = minorUnitsToMoney(totalForeignMinor, entryMinor);

    const bankLine: JournalLineItem = {
        line_number: 1,
        account_id: bankAccountId,
        description: description || null,
        debit: mode === 'pay_in' ? totalBase : zeroBase,
        credit: mode === 'pay_out' ? totalBase : zeroBase,
        currency_code: currency,
        exchange_rate: isForeign ? exchangeRate.trim() || '1' : '1',
        foreign_debit: isForeign && mode === 'pay_in' ? totalForeign : zeroForeign,
        foreign_credit: isForeign && mode === 'pay_out' ? totalForeign : zeroForeign,
        party_id: partyId || null,
        tax_code_id: null,
        dimension_id: null,
    };

    return [bankLine, ...splitLines];
}

export function buildTransferJournalLines(params: {
    fromAccountId: string;
    toAccountId: string;
    amount: string;
    description: string;
    currency: string;
    functionalCurrency: string;
    exchangeRate: string;
}): JournalLineItem[] {
    const { fromAccountId, toAccountId, amount, description, currency, functionalCurrency, exchangeRate } = params;
    const entryMinor = getCurrencyMeta(currency).minorUnits;
    const funcMinor = getCurrencyMeta(functionalCurrency).minorUnits;
    const isForeign = currency !== functionalCurrency;
    const zeroBase = minorUnitsToMoney(0n, funcMinor);
    const zeroForeign = minorUnitsToMoney(0n, entryMinor);

    const { baseAmount, foreignAmount, rate } = toBaseAndForeignAmounts({
        enteredAmount: amount,
        entryCurrency: currency,
        functionalCurrency,
        exchangeRate,
    });

    return [
        {
            line_number: 1,
            account_id: toAccountId,
            description: description || null,
            debit: baseAmount,
            credit: zeroBase,
            currency_code: currency,
            exchange_rate: isForeign ? rate : '1',
            foreign_debit: isForeign ? foreignAmount : zeroForeign,
            foreign_credit: zeroForeign,
            party_id: null,
            tax_code_id: null,
            dimension_id: null,
        },
        {
            line_number: 2,
            account_id: fromAccountId,
            description: description || null,
            debit: zeroBase,
            credit: baseAmount,
            currency_code: currency,
            exchange_rate: isForeign ? rate : '1',
            foreign_debit: zeroForeign,
            foreign_credit: isForeign ? foreignAmount : zeroForeign,
            party_id: null,
            tax_code_id: null,
            dimension_id: null,
        },
    ];
}

export function arePayloadLinesFunctionalBalanced(lines: JournalLineItem[], functionalCurrency: string): boolean {
    if (lines.length < 2) return false;
    const funcMinor = getCurrencyMeta(functionalCurrency).minorUnits;
    let debitSum = 0n;
    let creditSum = 0n;
    for (const line of lines) {
        const d = safeMoneyToMinorUnits(line.debit, funcMinor);
        const c = safeMoneyToMinorUnits(line.credit, funcMinor);
        if ((d > 0n && c > 0n) || (d <= 0n && c <= 0n)) {
            return false;
        }
        debitSum += d;
        creditSum += c;
    }
    return debitSum > 0n && debitSum === creditSum;
}

export function isInClosedPeriod(entryDate: string, closedThrough: string | null | undefined): boolean {
    if (!entryDate || !closedThrough) return false;
    return entryDate <= closedThrough;
}
