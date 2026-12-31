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

1. Claims among active accounts: its category mapping, then the account that its own tax codes post to, then the line's
   exact name. Two lines may claim the same account.
2. Its number. A line with no claim takes the active account on its own number when that account has the line's type and
   no subtype or a fitting one. An account that another line claimed still counts, because two lines may share one
   account; only an account that a strict line claimed belongs to that line alone. A strict line (in the Philippine
   lists: Input VAT 12000, Output VAT 21100, expanded withholding tax 21200, percentage tax 21300) takes the account on
   its own number only when a list made that account (`is_system`), its subtype fits and no other line claimed it: a
   list's own account stays the list's account after a rename. An account that the business added or imported itself on
   that number is left alone. In the general list these lines are not strict. Owner's Draw never takes an account by its
   number, and in every list an account that it claimed belongs to it alone. For the other lines, an account there with
   no subtype and another name is not used: the preview says that it gets no subtype and no category mapping, and the
   line gets no account.
3. Only when 1 and 2 found nothing does a deactivated account count: one that the line would claim as in 1, or the one
   on its number as in 2. Then the line stops with the sentence that the account is deactivated.
4. Otherwise the line makes its account on its own number. When that number is taken: a line that has a category mapping
   or tax codes, so that a later run finds it again, gets the next free number per on_conflict. A line that only its
   name would find again is left out, with one line in the preview, so that applying or changing a list again never adds
   a second account for it.

While the number of a line is empty, a deactivated account on another number that has only the line's name does not
count in 3. An Owner's Draw line with no claim takes the only active account with that subtype. In the 3% list, the 8%
list and the general list, an account that is mapped to input or output VAT, that a VAT tax code posts to, or that has
the name of one of these two VAT lines counts as claimed by a strict line. Of these three, only the general list has
lines on 12000 and 21100: its line on 12000 can still take the input VAT account, and its line on 21100 the output VAT
account.

Every line judges an account as it will be after the same run: with the subtype that the list gives it and the category
mappings that the list writes. So one run decides everything, and applying the same list again with the same on_conflict
adds nothing.

An active account that has a line's exact name and the line's type, and no subtype, gets the line's subtype, also when the
line itself uses another account through a mapping or a tax code. A name that a line claims in 1 counts as its exact name.
When only a mapping or a tax code leads to it and it has another name, the preview says that it gets no subtype and asks
to choose one. The preview says this once per account, also when two lines share it.

### What the preview says about the labels of an account

**Sales accounts.** The preview of a list looks at every active revenue account on 40100, 40200 and 40300, also when the list has no line on
that number. It also looks at the account that a sales line uses on another number.

Decided: the account of a sales line is checked wherever the line found it: on its number, by its name, through a category
mapping or through a tax code, under any name. The sales labels and PT010 decide what the tax export sends, so the real
sales account of the business must be checked. An account that two sales lines share is checked once, by its own number, or
as exempt sales when it is the account of the line on 40300.

Decided: the VAT list gives **Label** when the label differs from the label of the line. A list without VAT (3%, 8%) gives
it only for a label that a business without VAT cannot have: VATable or zero-rated. Exempt sales are right in a business
without VAT, and advice to change that label would put the 3% tax on them.

One exception: an account with another name that stays on 40300 in the VAT list holds ordinary sales. It gets the
sentence that it stays, and then the cells of 40100 and 40200, not those of 40300. So a VATable label without PT010 adds
nothing, and no sentence asks to make it VAT-exempt.

- **Label**: the account keeps its VAT label. Change it if the business changed its VAT registration.
- **Add**: the account has no tax code. Add PT010 if the business pays the 3% percentage tax.
- **Remove**: the account keeps PT010. The reason to remove it depends on the list: the business is registered for VAT (VAT
  list), its income does not take the 3% tax (3% list), or the business uses the 8% income tax rate (8% list).

| VAT label | PT010 | VAT list, 40100 and 40200 | VAT list, 40300 | 3% list, 40100 and 40200 | 3% list, 40300 | 8% list, 40100 and 40200 | 8% list, 40300 |
|---|---|---|---|---|---|---|---|
| Vatable | no | - | Label | Label, Add | Label | Label | Label |
| Vatable | yes | Remove | Label, Remove | Label | Label, Remove | Label, Remove | Label, Remove |
| Zero-rated | no | Label | Label | Label, Add | Label | Label | Label |
| Zero-rated | yes | Label, Remove | Label, Remove | Label | Label, Remove | Label, Remove | Label, Remove |
| VAT-exempt | no | Label | - | - | - | - | - |
| VAT-exempt | yes | Label, Remove | Remove | Remove | Remove | Remove | Remove |
| Non-VAT | no | Label | Label | Add | - | - | - |
| Non-VAT | yes | Label, Remove | Label, Remove | - | Remove | Remove | Remove |
| Non-VAT, but not sales that the 3% tax is on | no | Label | Label | - | - | - | - |
| Non-VAT, but not sales that the 3% tax is on | yes | Label, Remove | Label, Remove | Remove | Remove | Remove | Remove |
| None | no | - | - | Add | - | - | - |
| None | yes | Remove | Remove | - | Remove | Remove | Remove |

The cells of 40300 are for exempt sales: an account with the subtype Exempt Sales, or with a name that a list gives to its
line on 40300 (VAT-Exempt Sales, Tax-Exempt Sales). Another account on 40300 gets **Add** and **Remove** in the 3% list as on
40100 and 40200.

For other accounts, the income category says whether an account holds sales that the 3% tax is on:

| Income category | Sales that the 3% tax is on |
|---|---|
| Sales of Goods and Services, Gross Sales, Gross Receipts, Professional and Service Fees, Rental Income | yes |
| no category | yes |
| Exempt Sales, Tax-Exempt Income | no |
| Income Under Final Tax (bank interest, dividends) | no |
| Capital Gains | no |
| Other Taxable Income (exchange gains) | no |
| any other text, for example from an import | no |

An account with the label VAT-exempt, the VAT-exempt mark, the subtype Exempt Sales or one of those names is never such
sales, whatever its category. In the 3% list, an
account that is not such sales never gets **Add**, whatever its label, and it gets **Remove** when it has PT010.

An account with another code than PT010 counts as "no", but **Add** does not come for it. The general list has no labels,
so it gives none of these sentences.

**Other lines of the list that carry a VAT label.** The account that such a line uses gets **Label** when it has a label
that differs from the label of the line, and it is on the number of the line or has the name of the line. An account that
the line uses only through a mapping or a tax code, with another name on another number, gets none. These lines never give
**Add** or **Remove**.

| Line | Label of the line | VAT list | 3% list | 8% list |
|---|---|---|---|---|
| 12000 and 21100, input and output VAT | Vatable | Label if it differs | - | - |
| 21300, percentage tax | Non-VAT | Label if it differs | Label if it differs | Label if it differs |
| 50100, cost of goods sold | Vatable | Label if it differs | Label if it differs | Label if it differs |
| 60100 to 60400, expenses | Vatable | Label if it differs | Label if it differs | Label if it differs |
| 70100 and 80100, exchange gain and loss | Non-VAT | Label if it differs | Label if it differs | Label if it differs |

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
