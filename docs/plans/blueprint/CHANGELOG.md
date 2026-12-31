# Changes to the plan

Newest first. One line for each change: what changed, in which file, and why. A choice between options also gets a row in [decisions.md](decisions.md).

## 2026-12-31

- **A fix or an Undo takes the old entry back in full and posts the new one in full** (BP-38), in [engine.md](engine.md#9-undo-and-fixing), [spec.md](spec.md), [example.md](example.md) and [steps/step-1.md](steps/step-1.md). So a fix lands on the right day and month, the tax summary nets it, and a bank file finds it.
- **For entries saved by a card, bank matching decides for each line, not for the whole entry** (BP-39), in [steps/step-1.md](steps/step-1.md#3-the-journal-is-ready-for-cards). A new line with the same amount and date stands in for the old one. Lines that cancel on one day are left out. So a bank check keeps its matches after a fix in a closed month, and a transfer follows the check of each bank account. All other entries keep their behaviour.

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
