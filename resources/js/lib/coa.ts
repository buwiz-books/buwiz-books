import type { AccountType, VatClassification } from '@/types/books';

export const ACCOUNT_TYPES = [
    'asset',
    'liability',
    'equity',
    'revenue',
    'expense',
    'cost_of_revenue',
    'other_income',
    'other_expense',
] as const satisfies readonly AccountType[];

export const SUBTYPES_BY_TYPE = {
    asset: [
        'account_receivable',
        'accrued_revenue',
        'asset_clearing',
        'bank_accounts',
        'cwt_asset',
        'fixed_assets',
        'goodwill',
        'intangible_assets',
        'inventory',
        'investments',
        'other_current_assets',
        'other_long_term_assets',
        'percentage_tax_withheld',
        'prepaid_expenses',
        'shareholder_loans',
        'tax_asset',
        'uncategorized_assets',
    ],
    liability: [
        'accounts_payable',
        'accrued_expenses',
        'convertible_notes',
        'credit_cards',
        'deferred_revenue',
        'liability_clearing',
        'long_term_debt',
        'other_current_liabilities',
        'other_long_term_liabilities',
        'payroll_liabilities',
        'short_term_debt',
        'tax_liability',
    ],
    equity: [
        'additional_paid_in_capital',
        'common_stock',
        'other_comprehensive_income',
        'owner_draw',
        'owners_equity',
        'preferred_stock',
        'retained_earnings',
        'safes',
        'treasury_stock',
        'uncategorized_equity',
    ],
    revenue: [
        'partner_revenue',
        'refunds_discounts',
        'sales_revenue',
        'subscription_revenue',
        'transaction_revenue',
        'uncategorized_income',
    ],
    expense: [
        'bad_debt_expense',
        'bank_fees',
        'business_application_software',
        'facilities',
        'general_operations',
        'insurance',
        'payroll_expenses',
        'professional_fees',
        'sales_marketing',
        'supplies_and_materials',
        'travel_entertainment',
        'uncategorized_expenses',
    ],
    cost_of_revenue: [
        'cost_of_goods',
        'cost_of_labor',
        'hosting_fees',
        'other_cost_of_revenue',
        'payment_processing_fees',
    ],
    other_income: ['credit_card_rewards', 'interests_dividends', 'other_miscellaneous_income'],
    other_expense: ['depreciation_amortization', 'interest_expense', 'other_miscellaneous_expenses', 'taxes'],
} as const satisfies Record<AccountType, readonly string[]>;

export type AccountSubtype = (typeof SUBTYPES_BY_TYPE)[AccountType][number];

export const SUBTYPE_LABELS: Record<AccountSubtype, string> = {
    // Asset
    account_receivable: 'Account Receivable',
    accrued_revenue: 'Accrued Revenue',
    asset_clearing: 'Asset Clearing',
    bank_accounts: 'Bank Accounts',
    cwt_asset: 'Creditable Withholding Tax (2307)',
    percentage_tax_withheld: 'Percentage Tax Withheld (2307)',
    fixed_assets: 'Fixed Assets',
    goodwill: 'Goodwill',
    intangible_assets: 'Intangible Assets',
    inventory: 'Inventory',
    investments: 'Investments',
    other_current_assets: 'Other Current Assets',
    other_long_term_assets: 'Other Long-Term Assets',
    prepaid_expenses: 'Prepaid Expenses',
    shareholder_loans: 'Shareholder Loans',
    tax_asset: 'Tax Assets (such as Input VAT)',
    uncategorized_assets: 'Uncategorized Assets',
    // Liability
    accounts_payable: 'Accounts Payable',
    accrued_expenses: 'Accrued Expenses',
    convertible_notes: 'Convertible Notes',
    credit_cards: 'Credit Cards',
    deferred_revenue: 'Deferred Revenue',
    liability_clearing: 'Liability Clearing',
    long_term_debt: 'Long-Term Debt',
    other_current_liabilities: 'Other Current Liabilities',
    other_long_term_liabilities: 'Other Long-Term Liabilities',
    payroll_liabilities: 'Payroll Liabilities',
    short_term_debt: 'Short-Term Debt',
    tax_liability: 'Taxes Payable',
    // Equity
    additional_paid_in_capital: 'Additional Paid-In Capital',
    common_stock: 'Common Stock',
    other_comprehensive_income: 'Other Comprehensive Income',
    owner_draw: "Owner's Draw",
    owners_equity: "Owner's Equity",
    preferred_stock: 'Preferred Stock',
    retained_earnings: 'Retained Earnings',
    safes: 'SAFEs',
    treasury_stock: 'Treasury Stock',
    uncategorized_equity: 'Uncategorized Equity',
    // Revenue
    partner_revenue: 'Partner Revenue',
    refunds_discounts: 'Refunds & Discounts',
    sales_revenue: 'Sales Revenue',
    subscription_revenue: 'Subscription Revenue',
    transaction_revenue: 'Transaction Revenue',
    uncategorized_income: 'Uncategorized Income',
    // Operating expenses
    bad_debt_expense: 'Bad Debt Expense',
    bank_fees: 'Bank Fees',
    business_application_software: 'Business Application & Software',
    facilities: 'Facilities',
    general_operations: 'General Operations',
    insurance: 'Insurance',
    payroll_expenses: 'Payroll Expenses',
    professional_fees: 'Professional Fees',
    sales_marketing: 'Sales & Marketing',
    supplies_and_materials: 'Supplies & Materials',
    travel_entertainment: 'Travel & Entertainment',
    uncategorized_expenses: 'Uncategorized Expenses',
    // Cost of revenue
    cost_of_goods: 'Cost of Goods',
    cost_of_labor: 'Cost of Labor',
    hosting_fees: 'Hosting Fees',
    other_cost_of_revenue: 'Other Cost of Revenue',
    payment_processing_fees: 'Payment Processing Fees',
    // Other income
    credit_card_rewards: 'Credit Card Rewards',
    interests_dividends: 'Interests & Dividends',
    other_miscellaneous_income: 'Other Miscellaneous Income',
    // Other expenses
    depreciation_amortization: 'Depreciation & Amortization',
    interest_expense: 'Interest Expense',
    other_miscellaneous_expenses: 'Other Miscellaneous Expenses',
    taxes: 'Taxes',
};

/** The subtypes that the templates, the shops, the reports and the demo use beside the ones to choose from. */
export const TEMPLATE_SUBTYPE_LABELS: Readonly<Record<string, string>> = {
    // Asset
    cash: 'Cash',
    petty_cash: 'Petty Cash',
    cash_and_bank: 'Cash & Bank',
    cash_equivalents: 'Cash Equivalents',
    e_wallet: 'E-Wallet',
    bank: 'Bank',
    checking: 'Checking Account',
    savings: 'Savings Account',
    money_market: 'Money Market Account',
    accounts_receivable: 'Accounts Receivable',
    prepaid_expense: 'Prepaid Expense',
    fixed_asset: 'Fixed Asset',
    accumulated_depreciation: 'Accumulated Depreciation',
    intangible_asset: 'Intangible Asset',
    investment: 'Investment',
    // Liability
    credit_card: 'Credit Card',
    short_term_loan: 'Short-Term Loan',
    // Equity
    owner_equity: 'Owner Equity',
    // Income
    sales: 'Sales',
    service_revenue: 'Service Revenue',
    exempt_sales: 'VAT-Exempt Sales',
    interest_income: 'Interest Income',
    fx_gain: 'Foreign Exchange Gain',
    // Expenses
    cogs: 'Cost of Goods Sold',
    operating_expense: 'Operating Expense',
    rent: 'Rent',
    utilities: 'Utilities',
    depreciation: 'Depreciation',
    fx_loss: 'Foreign Exchange Loss',
    cash_over_short: 'Cash Short or Over',
};

export interface SubtypeOption {
    value: AccountSubtype;
    label: string;
}

export function subtypeOptionsForType(type: AccountType): SubtypeOption[] {
    return SUBTYPES_BY_TYPE[type].map((value) => ({ value, label: SUBTYPE_LABELS[value] }));
}

/** An import can bring a subtype of its own, which is shown in words. */
export function subtypeLabel(subtype: string | null | undefined): string {
    if (!subtype) return '';
    return (
        SUBTYPE_LABELS[subtype as AccountSubtype] ??
        TEMPLATE_SUBTYPE_LABELS[subtype] ??
        subtype
            .split('_')
            .map((word) => word.charAt(0).toUpperCase() + word.slice(1))
            .join(' ')
    );
}

export const SUBTYPE_OPTIONS_BY_TYPE: Record<AccountType, SubtypeOption[]> = Object.fromEntries(
    ACCOUNT_TYPES.map((type) => [type, subtypeOptionsForType(type)]),
) as Record<AccountType, SubtypeOption[]>;

const PHILIPPINE_SUBTYPES = new Set<string>(['cwt_asset', 'percentage_tax_withheld', 'operating_expense_deductible']);

/** The subtypes to choose from. Outside the Philippines, the ones for BIR forms stay only on a category that has one. */
export function subtypeOptions(type: AccountType, isPhilippine: boolean, current: string): SubtypeOption[] {
    return SUBTYPE_OPTIONS_BY_TYPE[type].filter(
        (o) => isPhilippine || o.value === current || !PHILIPPINE_SUBTYPES.has(o.value),
    );
}

export const ACCOUNT_TYPE_LABELS: Record<AccountType, string> = {
    asset: 'Asset',
    liability: 'Liability',
    equity: 'Equity',
    revenue: 'Revenue',
    expense: 'Operating Expenses',
    cost_of_revenue: 'Cost of Revenue',
    other_income: 'Other Income',
    other_expense: 'Other Expenses',
};

interface BirCategoryOption {
    value: string;
    label: string;
}

const BIR_INCOME_OPTIONS: ReadonlyArray<BirCategoryOption> = [
    { value: 'sales_of_goods_and_services', label: 'Sales of Goods and Services' },
    { value: 'gross_sales_goods', label: 'Gross Sales — Goods' },
    { value: 'gross_receipts_services', label: 'Gross Receipts — Services' },
    { value: 'professional_and_service_fees', label: 'Professional and Service Fees' },
    { value: 'exempt_sales', label: 'Exempt Sales' },
    { value: 'rental_income', label: 'Rental Income' },
    { value: 'other_taxable_income', label: 'Other Taxable Income' },
    { value: 'capital_gains', label: 'Capital Gains' },
    { value: 'income_under_final_tax', label: 'Income Under Final Tax (bank interest, dividends)' },
    { value: 'exempt_income', label: 'Tax-Exempt Income' },
];

const BIR_EXPENSE_OPTIONS: ReadonlyArray<BirCategoryOption> = [
    { value: 'cost_of_sales', label: 'Cost of Sales / Services' },
    { value: 'operating_expenses', label: 'Operating Expenses' },
    { value: 'rent_expense', label: 'Rent Expense' },
    { value: 'professional_fees', label: 'Professional Fees Paid' },
    { value: 'utilities_expense', label: 'Utilities Expense' },
    { value: 'other_deductible_expense', label: 'Other Deductible Expense' },
    { value: 'operating_expense_deductible', label: 'Allowable Itemized Deduction' },
    { value: 'non_deductible_expense', label: 'Non-Deductible Expense' },
    { value: 'capital_asset', label: 'Capital / Depreciable Asset' },
];

const ALL_BIR_OPTIONS = [...BIR_INCOME_OPTIONS, ...BIR_EXPENSE_OPTIONS];

/** The categories for one kind of account. A saved category of the other kind stays in the list, so a save keeps it. */
export function birCategoryOptions(isIncome: boolean, current: string): BirCategoryOption[] {
    const options = isIncome ? BIR_INCOME_OPTIONS : BIR_EXPENSE_OPTIONS;
    const saved = ALL_BIR_OPTIONS.filter((o) => o.value === current && !options.includes(o));
    return [...options, ...saved];
}

export const VAT_CLASSIFICATION_OPTIONS: ReadonlyArray<{ value: VatClassification; label: string }> = [
    { value: 'vatable', label: 'VATable (12%)' },
    { value: 'vat_exempt', label: 'VAT-Exempt' },
    { value: 'zero_rated', label: 'Zero-Rated (0%)' },
    { value: 'non_vat', label: 'Non-VAT' },
];

export function birIncomeCategoryLabel(value: string | null | undefined): string {
    if (!value) return '';
    return ALL_BIR_OPTIONS.find((o) => o.value === value)?.label ?? value;
}

export function vatClassificationLabel(value: string | null | undefined): string {
    if (!value) return '';
    return VAT_CLASSIFICATION_OPTIONS.find((o) => o.value === value)?.label ?? value;
}
