# Export to Buwiz Forms

Buwiz Forms reads one JSON format, `UniversalTaxPayload` (`crates/bir-core/src/integration/models.rs` in
`hexuria/buwiz-forms`). Books gives it in two ways:

- `GET /api/v1/workspaces/{slug}/tax-summary` with a workspace API token (`tax:read`). Forms sends `tin`,
  `period_start`, `period_end` and `target_form`. `from` and `to` also work for the period. The token stops working when
  the member who made it is removed from the workspace, and on its last day: after 90 days or 1 year, unless it was made
  with no end. An ended token gets 401. A token can ask 60 times a minute; after that the answer is 429.
- the export button on the BIR Tax Export page. This file has no `target_form`, so Forms finds the form itself.

`tests/fixtures/universal_tax_payload.json` is the shared sample. Books proves that it writes it
(`tests/forms_contract.rs`). Change it in both repositories together.

## Income categories

| Income category in Books | VAT classification | Category in Forms |
|---|---|---|
| Professional and Service Fees | any | `ProfessionalServices` |
| Sales of Goods and Services, Gross Sales, Gross Receipts, Rental Income | VATable or zero-rated | `BusinessVat` |
| Sales of Goods and Services, Gross Sales, Gross Receipts, Rental Income | Non-VAT | `BusinessNonVat` |
| Sales of Goods and Services, Gross Sales, Gross Receipts, Rental Income | VAT-exempt | `Other`, with the name in Books |
| Income Under Final Tax | any | `PassiveIncome` |
| Capital Gains | any | `CapitalGains` |
| all others | any | `Other`, with the name in Books |

VAT-exempt sales do not say whether the seller is registered for VAT, so Books does not choose a business category for
them. `atc_code_override` is the default ATC of the income account.

Forms needs a 2551Q code there to fill Form 2551Q. PT010 is the 3% tax of a seller who is not registered for VAT. Put it
only on Non-VAT sales. A workspace that starts as "No, it pays the 3% tax" has it on its sales accounts. Never put it on
interest, exchange gains or exempt sales, or if the business uses the 8% income tax rate.

Goods that a Non-VAT seller exports are exempt (Tax Code, section 109(1)(O); RR 16-2005, section 4.109-1(B)(1)(o)): use an
account with the category Exempt Sales and the label VAT-Exempt. The account lists for a business without VAT do not have
this account, so the seller adds it by hand. No BIR ruling was found that says if this also covers
services to clients abroad. Books keeps the 3% on them unless the user changes the labels.

Without a code, Forms leaves out `BusinessVat`, `PassiveIncome`, `CapitalGains` and any `Other` income marked VAT-exempt, and
names them in a warning. It refuses the file if other income has no code.

### How a list finds the accounts that a business already has

Every line of a list finds its account in one fixed order.

Pass 1, claims. A line claims an account of its type by: (1) its category mapping; (2) the account that its own tax codes
post to, the first code in the list's order that has one; (3) the line's exact name (with the names that already count for
the VAT lines). Active accounts come first in all three: only when no active account is found in (1) to (3) does a
deactivated one count, and then the line stops with the sentence that the account is deactivated. Two lines may claim the
same account.

Pass 2, numbers. A line with no claim takes the account on its own number only when that account has the line's type, has
no subtype or one that fits, and no other line claimed it in pass 1. The VAT lines and Owner's Draw never take an account
by number. In a list without VAT, the accounts of VAT (mapped, or posted to by a VAT tax code) count as claimed.

A line with neither creates its account on its number, or on the next free number when the number is taken, and the
preview says so.

An Owner's Draw line with no claim takes the only active account with that subtype. In a list without VAT, an account with
the name of a VAT line counts as claimed too.

## Tax withheld by customers (Form 2307)

Books keeps the two kinds of withheld tax in two accounts:

- **Percentage Tax Withheld** (subtype `percentage_tax_withheld`): creditable percentage tax (WB codes on Form 2307). It is
  `creditable_withholdings`, which Forms takes from the percentage tax on Form 2551Q. For PT010 sales the codes are WB080 and
  WB082 (listed on Form 2307). WB084 is final tax (listed on Form 2306): do not put it there.
- **Creditable Withholding Tax** (subtype `cwt_asset`): income tax, with WI and WC codes. Only an income tax return can use
  it, so it is in `metadata` as `creditable_income_tax_withheld`.

Both figures are what customers withheld in the period. An entry that uses the credit does not change them: it credits one
of these accounts, debits a tax payable account other than Output VAT, and has no debit on an income account. Any other
credit lowers them. A refund of a sale debits the income account, so it lowers them, also when it takes back the 3% tax.
A tax payable account is a liability account with the subtype `tax_liability` ("Taxes Payable") or with a tax mapping.

The VAT totals and the withheld tax to pay have no field in the format. They are text values in `metadata`.

## When there is no export

For the reasons below, the API answers 422 with `message`, `problems` and `unlabelled_income`. The page shows the same
reasons. A missing or wrong date in the request also gets 422, with only `message`.

- The country of the workspace is not the Philippines. The BIR Tax Export page is hidden there too.
- The workspace has no TIN with its branch code (12 to 14 digits; the export always has 14), or Forms asked for a
  different TIN.
- An income account in the period has no tax labels.
- The books are not in PHP, or the period is longer than 12 months.
- One kind of income, or the percentage tax withheld, is below zero.
- An income account has PT010, but its VAT label is not Non-VAT, it is marked VAT-exempt, or its category is
  exempt, under final tax or a capital gain.

Form 2551Q is only for a business that pays the 3% tax. With the 8% income tax rate, sales have no code, so Forms refuses
the file for that form.
