export interface JournalColumnMapping {
    reference_number: string;
    date: string;
    category_name: string;
    category_number: string;
    party: string;
    department: string;
    location: string;
    debit: string;
    credit: string;
    memo: string;
    description: string;
}

export interface BankColumnMapping {
    date: string;
    amount: string;
    description: string;
    party: string;
    department: string;
    location: string;
    reference: string;
}

/**
 * Picks the header that is one of the names, or else the first header that contains one. A name in `wholeOnly` is also
 * a part of other headers, such as "Account Name" or "Currency Code", so it counts only as the whole header.
 */
function findColumn(headers: string[], names: string[], wholeOnly: string[] = []): string {
    const lower = headers.map((h) => h.toLowerCase().trim());
    for (const name of [...names, ...wholeOnly]) {
        const exact = lower.indexOf(name);
        if (exact !== -1) return headers[exact];
    }
    for (const name of names) {
        const partial = lower.findIndex((h) => h.includes(name));
        if (partial !== -1) return headers[partial];
    }
    return '';
}

export function detectJournalColumns(headers: string[]): JournalColumnMapping {
    const find = (names: string[], wholeOnly?: string[]) => findColumn(headers, names, wholeOnly);
    const detected = {
        reference_number: find(['reference #', 'reference_number', 'reference', 'ref #', 'journal #', 'entry #']),
        date: find(['date', 'entry date', 'entry_date', 'posting date']),
        category_name: find(['category name', 'category_name', 'account name', 'account', 'category']),
        category_number: find(['category number', 'category_number', 'account number', 'account code'], ['code']),
        party: find(['party', 'payee', 'vendor', 'customer'], ['name']),
        department: find(['department', 'dept']),
        location: find(['location', 'branch']),
        debit: find(['debit', 'debit amount', 'dr']),
        credit: find(['credit', 'credit amount', 'cr']),
        memo: find(['memo', 'notes', 'header memo']),
        description: find(['description', 'line description', 'particulars']),
    };
    if (detected.category_name && detected.category_name === detected.category_number) {
        detected.category_name = '';
    }
    return detected;
}

export function detectBankColumns(headers: string[]): BankColumnMapping {
    const find = (names: string[], wholeOnly?: string[]) => findColumn(headers, names, wholeOnly);
    return {
        date: find(['date', 'posting date', 'trans date', 'transaction date']),
        amount: find(['amount', 'net amount', 'value', 'total']),
        description: find(['description', 'memo', 'narrative', 'details', 'particulars']),
        party: find(['party', 'payee', 'vendor', 'customer', 'counterparty'], ['name']),
        department: find(['department', 'dept']),
        location: find(['location', 'branch', 'site']),
        reference: find(['reference', 'ref', 'check', 'ref #', 'reference number']),
    };
}
