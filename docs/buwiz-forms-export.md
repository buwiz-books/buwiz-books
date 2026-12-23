# Export to Buwiz Forms

Buwiz Forms reads one JSON format, `UniversalTaxPayload` (`crates/bir-core/src/integration/models.rs` in
`hexuria/buwiz-forms`). Books gives it in two ways:

- `GET /api/v1/workspaces/{slug}/tax-summary` with a workspace API token (`tax:read`). Forms sends `tin`,
  `period_start`, `period_end` and `target_form`. `from` and `to` also work for the period.
- the export button on the BIR Tax Export page. This file has no `target_form`, so Forms finds the form itself.

`tests/fixtures/universal_tax_payload.json` is the shared sample. Books proves that it writes it
(`tests/forms_contract.rs`). Change it in both repositories together.

## Income categories

| Income category in Books | VAT classification | Category in Forms |
|---|---|---|
| Professional and Service Fees | any | `ProfessionalServices` |
| Sales of Goods and Services, Gross Sales, Gross Receipts | VATable or zero-rated | `BusinessVat` |
| Sales of Goods and Services, Gross Sales, Gross Receipts | Non-VAT | `BusinessNonVat` |
| Sales of Goods and Services, Gross Sales, Gross Receipts | VAT-exempt | `Other`, with the name in Books |
| all others | any | `Other`, with the name in Books |

VAT-exempt sales do not say whether the seller is registered for VAT, so Books does not choose a business category for
them. `atc_code_override` is the default ATC of the income account.

Forms needs a 2551Q code there to fill Form 2551Q. PT010 is the 3% tax of a seller who is not registered for VAT. Put it
only on Non-VAT sales. Never put it on interest, exchange gains or exempt sales, or if the business uses the 8% income tax
rate.

## Tax withheld by customers (Form 2307)

`creditable_withholdings` is always 0. Forms takes that amount from the percentage tax on Form 2551Q, but the 2307 account
in Books holds income tax (WI and WC codes), which only an income tax return can use. The amount is in `metadata` as
`creditable_income_tax_withheld`. Percentage tax withheld (WB codes) must be typed in Forms.

The VAT totals and the withheld tax to pay have no field in the format. They are text values in `metadata`.

## When there is no export

For the reasons below, the API answers 422 with `message`, `problems` and `unlabelled_income`. The page shows the same
reasons. A missing or wrong date in the request also gets 422, with only `message`.

- The workspace has no TIN with its branch code (12 or 13 digits), or Forms asked for a different TIN.
- An income account in the period has no tax labels.
- The books are not in PHP, or the period is longer than 12 months.
- One kind of income is below zero.
- An income account has PT010, but its VAT label is not Non-VAT, or it is marked VAT-exempt.
