# Step 4: The month and the BIR

**Status:** outline, not started. It gets an exact list of pull requests, like [step 1](step-1.md), just before it starts. Aim: ready before Monday, April 26, 2027, the safest day to say the 8% again.

The month closes. The tax sheet is ready.

Pictures: [The month and the BIR](https://claude.ai/artifact/FzuzbaZB3vXM59HBRPaRgG). Older pictures of parts of it: [Close the month](https://claude.ai/artifact/BceYEszsB2UkRLg8N2PfED), [Taxes](https://claude.ai/artifact/9cvxFojtbVNwhzkAoyKVvB), [Tax profile](https://claude.ai/artifact/Q26fr4xth6nXKMQkAasMFv), [Six books](https://claude.ai/artifact/R6VAEC26wJ7TDm997mQ5KN), [2307 papers](https://claude.ai/artifact/WF3ygRm2dtveDii8mcdwUV). They are private pages, see [pictures.md](../pictures.md).

Until this step is built, every BIR day is done by hand. [rules-ph.md](../rules-ph.md#by-hand-until-step-4) has the list.

## What a person gets

- **The month closes with one press.** Before that, the app says what is missing.
- **The tax sheet is ready, to the peso.** Each box shows where its number comes from.
- **The person named on the BIR paper** looks at it, presses "I checked it", sends it in the BIR's own program, and pays. The app keeps the proof.
- **All due days,** with reminders 14, 7, 3 and 1 day before.
- **The 2307 papers:** the ones to wait for, and the ones to give.
- **The 8% question,** each year.
- **The books for the BIR,** as ways to look at the one journal.
- **"Take all my books out":** one file, for an accountant or for the owner of the business.

## The example

The 3% tax of the Carwash for October to December 2026.

1. 91 days are in. Every open day has a number. On December 25 the shop was closed, and the app knows it.
2. Each line of the bank has its partner in the books. What did not fit was one question.
3. Three months are closed. Nobody can change them by accident.
4. The sheet is ready, like the BIR form: 397,100 × 3% = 11,913.
5. By Monday, January 25, 2027, Luz looks at it, sends it and pays. The name on the BIR paper is Luz's, so nobody else can press.

Before December could close, two things were missing. "December 14 has no number. Were you closed?" And: "₱1,200 went out of the bank on December 22. What was it?"

## The rules

**Closing a month**

- The app checks the running month every night, at 1 am. It asks only what it does not know.
- It starts to close the last month on day 3, and it waits for the light and water bills.
- Eight checks. Among them: every open day has a number or "we were closed"; each bank line has a partner; the money fits, to the centavo; the light and water bills are here; no question is open for the tax. The exact eight are fixed in the exact list of this step.
- At most ten questions for one month, and never more than three on one day. What nobody knows goes on a list and does not block the closing.
- Closing is a press. After three clean months the app asks once if it may do it alone.
- A person who keeps the books of several businesses can close the month of each.
- A closed month can not be changed by accident. Opening it again is always a press, with a reason.
- **A paper that comes late:** the app asks. Open the old month again, or write it in this month? If a form was sent already, the app names the form to correct.

**The tax sheet**

- A sheet is made from the closed months. Then it is counted a second time, from the sales. Both numbers stand on it.
- Checked numbers are frozen. One sheet for each form and period.
- Only the person on the BIR paper can press "I checked it".
- The checked sheet goes to Buwiz Forms, which has the official forms already. Nothing is typed twice. The export exists today, see [buwiz-forms-export.md](../../../buwiz-forms-export.md).
- "It is sent" keeps the day, a screenshot and the reference.

**What the app may do with the BIR**

| | |
|---|---|
| Now | It fills every number. The numbers go to Buwiz Forms. It tells the day. It keeps the proof. The taxpayer sends it in the BIR's own program. |
| Later, with a certificate from the BIR | One press sends it. The answer of the BIR comes back by itself. The small monthly ones go alone, if the BIR says yes in writing. |
| Never | Pay for somebody. Send the yearly return alone. Choose 8% or normal. Sign for somebody else. |

**Rules are data**

- The tax rules of a country are one data file in the repository. Each rule has its first day and its source. There is no "if Philippines" in the code.
- The day a sale counts for the tax is its own field, `tax_day`. Undo and fixes never move it to another quarter. It exists since step 1.
- A tax label has a first day. So a label that changes in January does not move December.
- A cost counts in the month and year it belongs to.
- Due days are worked out from the rules and the holidays. They are not stored. The new list of holidays is one question a year. The BIR moves due days at the last moment, so a due day must be quick to change.

**The 8%**

- It ends each December. If the owner of a business says nothing, the normal tax counts for the whole year.
- It is said again by the first quarter form or the first income tax form. The app asks each owner from March on.
- The app never chooses, and it never says "best". There is one answer for each year, and it is never copied to the next.

**Papers**

- The 2307 from a customer: the quarter on the paper decides. "Which 2307 are missing?" says what each one is worth.
- Rent: before the app keeps 5% of a rent, it asks once if the landlord gave a sworn paper that nothing must be kept back.
- The BIR paper of the business itself changes over the years. A change is a photo and a press, and it counts from a day on. Old returns keep the old paper.

**The books for the BIR**

- One journal, all the books. A business with VAT keeps six books, a small one mostly four. They are all ways to look at the same entries. They stand under Taxes.
- The paper books go on until the BIR has registered this app for that business.

## How it is built, in this order

1. The tax rules of a country are one data file in the repository, each rule with its first day and its source. No "if Philippines" in the code.
2. The day a sale counts for the tax is its own field, `tax_day`. Undo and fixes never move it to another quarter.
3. Eight checks for a month, also: are the light and water bills here? At most ten questions, three on one day. What nobody knows goes on a list and does not block.
4. A cost counts in the month and year it belongs to. A late paper opens the month again, or the app names the form to correct.
5. The 8% must be said again each year, by the first quarter form or the first income tax form. The app asks each owner from March on.
6. Before it keeps 5% of a rent, the app asks once if the landlord gave a sworn paper that nothing must be kept back.
7. A sheet is made from the closed months, then counted a second time from the sales. Both numbers stand on it.
8. The sheet goes to Buwiz Forms, which has the official forms already. Nothing is typed twice.
9. Due days are worked out from the rules and the holidays. The new list of holidays is a question once a year.

## It is ready when

- [ ] The sheet, the books and the report show the same number, or the app names the late paper
- [ ] A tax label changed in January does not move December
- [ ] Each sheet is counted two times, from the books and from the sales
- [ ] Nobody but the person on the BIR paper can press "I checked it"

## What it adds

6 new tables, 14 actions and 3 jobs. All of them are in [the one list](../spec.md#step-4-the-month-and-the-bir).

## What the earlier steps leave for this step

- `tax_day` and the tax labels on each sale are there since step 1. The 3% of a day is not booked before this step.
- From this step, Undo also asks first when a return was sent.
- The 2307 that a customer owes, from "They paid" in step 2.

## Open points

- Every rule in [rules-ph.md](../rules-ph.md) is checked again before this step is built. Two limits may change in January 2027.
- How a year with a VAT start in the middle is filed is not known.
- Sending a return from the app needs an approval of the BIR for each form. Stopping the paper books needs the registration of the app for that business.
- Lists for the BIR as files, and eBIRForms save files, have no place yet. Neither has mixed income, a tax number with branches, or a company with companies below it. See [open-questions.md](../open-questions.md).

## What we learned

Written when this step is done.
