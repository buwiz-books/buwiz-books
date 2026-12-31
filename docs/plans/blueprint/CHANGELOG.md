# Changes to the plan

Newest first. One line for each change: what changed, in which file, and why. A choice between options also gets a row in [decisions.md](decisions.md).

## 2027-01-01

- A model without both token prices is never called, not only with a monthly money limit, because the limit of the day needs the price of every call: [steps/step-1.md](steps/step-1.md#11-what-the-ai-may-cost-in-one-day).

## 2026-12-31

- **shops keeps its GCash place** (gcash_place_id), found while building pull request 4b of step 1.
- **A fix or an Undo takes the old entry back in full and posts the new one in full** (BP-38), in [engine.md](engine.md#9-undo-and-fixing), [spec.md](spec.md), [example.md](example.md) and [steps/step-1.md](steps/step-1.md). So a fix lands on the right day and month, the tax summary nets it, and a bank file finds it.
- **For bank matching, a card fix is an amendment and an Undo is a reversal** (BP-39), in [engine.md](engine.md#9-undo-and-fixing) and [steps/step-1.md](steps/step-1.md#3-the-journal-is-ready-for-cards). Bank matching has no rule of its own for card entries, so there is one behaviour to know and to test.
- A picture counts as 25,000 tokens in the estimate of an AI call, not 5,000, so that the estimate of a page is not far below what it costs: [steps/step-1.md](steps/step-1.md#11-what-the-ai-may-cost-in-one-day).

## 2026-12-25

- **The plan is written into this folder** (BP-20). It carries what the pictures and the notes of 2026-12-23 and 2026-12-24 say: the engine first, six steps, step 1 as 15 pull requests.
- **New in the writing:**
  - The rules of the Philippines got numbers, PH-01 to PH-27, each with its sources: [rules-ph.md](rules-ph.md).
  - The decisions got numbers, BP-01 to BP-37. The ones the owner has not confirmed are marked as proposed: [decisions.md](decisions.md).
  - The defaults got numbers, D-01 to D-10: [open-questions.md](open-questions.md).
  - The numbers of the three evenings moved from the list of step 1 to [example.md](example.md).
  - The person who keeps the books of all three example businesses is called "the keeper".
- **Corrected by a second reading, before the first commit:**
  - `page.make` is in step 2, not in step 6. A person can make a page as soon as sessions exist: [spec.md](spec.md#step-2-your-own-sessions).
  - There is a thirteenth kind of blank, Record, for a receipt or a question: [engine.md](engine.md#3-actions-and-blanks).
  - A debt between two businesses is built in step 3, as one save in each business (BP-37): [steps/step-3.md](steps/step-3.md).
  - From step 2 the message of the Inbox takes over the 8 am question of step 1: [engine.md](engine.md#10-questions-and-what-the-app-tells).
  - Step 1 asks about a gap in the drawer from 100 on, as the owner picked (BP-15).
  - Step 1 says what it does with the older open work: [steps/step-1.md](steps/step-1.md#older-open-work).
