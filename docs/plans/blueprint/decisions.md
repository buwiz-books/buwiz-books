# Decisions

What was decided, on which day, and by whom. A change of a row here is a change of the plan.

- **Decided** rows are choices of the owner. They stand until the owner changes them.
- **Proposed** rows were made by the plan, to follow the owner's direction. The owner has not said yes to each of them. Each one can be changed by its number.
- A row that is replaced stays in the list, with the number of the row that replaced it.
- Days are written as year-month-day.

## Decided by the owner

| No. | Day | Decision | Where it lives |
|---|---|---|---|
| BP-01 | 2026-12-24 | There is no date. The app launches when it is solid. A few pilot businesses use it first. | [blueprint.md](blueprint.md#8-when-it-is-solid) |
| BP-02 | 2026-12-23 | The web app keeps the records. Buwiz Forms keeps none. | [blueprint.md](blueprint.md#1-what-buwiz-books-is) |
| BP-03 | 2026-12-23 | The first customer is an owner alone, without a bookkeeper. | [blueprint.md](blueprint.md#1-what-buwiz-books-is) |
| BP-04 | 2026-12-23 | The AI may do more alone. Later it may also send the tax returns that a taxpayer switched on. The plan keeps this with one condition: the BIR must approve the app for each form, and say yes in writing to sending alone. Until then the taxpayer presses. | [steps/step-4.md](steps/step-4.md) |
| BP-05 | 2026-12-24 | One core, and parts that extend it. The parts are compiled in. No plugins that load at run time. | [blueprint.md](blueprint.md#3-one-app-one-core-parts) |
| BP-06 | 2026-12-24 | Stock is the first part, and every sale takes it down. The plan keeps the rule and moved the place: stock needs products and sales first, so it is in step 5. | [steps/step-5.md](steps/step-5.md) |
| BP-07 | 2026-12-24 | The app is not the official book for the BIR at the start. A business keeps the books it has now. | [rules-ph.md](rules-ph.md), rule PH-26 |
| BP-08 | 2026-12-24 | The Inbox: one question at a time. The questions open first. A message comes once a day, at a time the person picks. An answer can be ticked "always do this". What a new sender sends waits until somebody says yes. "Later" means tomorrow morning. | [steps/step-2.md](steps/step-2.md), [engine.md](engine.md#10-questions-and-what-the-app-tells) |
| BP-09 | 2026-12-24 | The menu: the box to speak or type comes first, with three doors behind it. The second door is called Records. A new part comes in after one question. The six books for the BIR stand in Taxes. Two shops are shown together. | [steps/step-2.md](steps/step-2.md) |
| BP-10 | 2026-12-24 | The app is built around talking to the AI: chat sessions, voice and the camera. | [engine.md](engine.md#6-sessions) |
| BP-11 | 2026-12-23 | A business has a country, and the BIR screens are hidden outside the Philippines (merged as #192). A country is described once, in one list, and the pages read that list. No page asks "is this the Philippines?" by itself. | [blueprint.md](blueprint.md#5-whose-tax-is-it), [engine.md](engine.md#15-rules-for-all-new-code) |
| BP-12 | 2026-12-23 | A tax profile changes over the years. A change counts from a day on, and an old return keeps the profile of its time. | [blueprint.md](blueprint.md#5-whose-tax-is-it) |
| BP-13 | 2026-12-24 | The engine comes first: actions with blanks, cards made when they are needed, the loop around them, the backend, the database and the jobs. The screens stay simple. People set up their own sessions. Everything runs by itself where it can. | [blueprint.md](blueprint.md#2-the-direction-the-engine-first), [engine.md](engine.md) |
| BP-14 | 2026-12-24 | The owner agreed to the plan page with these picks: the evening message first. Costs and tax before products and stock. Recipes right after the first full month. The tax profile lives in Books first. Other people come in only after one full month with the pilot businesses. The name stays "Buwiz Books" for now. | [blueprint.md](blueprint.md#4-the-six-steps) |
| BP-15 | 2026-12-24 | The answers that the owner saved on the feature pages. They are listed below. | The step files |
| BP-16 | 2026-12-23 | No code before the plan is agreed and the framework upgrade is merged. The upgrade is merged (#193). No step starts before the owner says "start". | [README.md](README.md) |
| BP-17 | 2026-12-23 | Books connects to Buwiz Forms directly. Save files for the BIR's own program are the older way: they come later, as a second way. | [steps/step-4.md](steps/step-4.md), [open-questions.md](open-questions.md) |
| BP-18 | 2026-12-24 | No own cash register now. Sales come in from other programs, as a message to an address or as a file. No mini app now, but the design stays ready for one. | [steps/step-5.md](steps/step-5.md), [blueprint.md](blueprint.md#3-one-app-one-core-parts) |
| BP-19 | 2026-12-24 | A detail that can be made up is made up and shown. The owner changes what they do not like. | [open-questions.md](open-questions.md#defaults-in-use) |
| BP-20 | 2026-12-25 | The plan lives in this folder: markdown, with links to the pictures, made to be changed. A plan comes before building. | [README.md](README.md) |

### BP-15: the answers saved on the feature pages

| Page | Answers |
|---|---|
| My businesses | When one business pays for another, it is a debt between them. The total of a helper waits for a yes. A person who is new to the app sees three big buttons. All shops are open at the start. |
| The evening message | It asks when the gap is 100 or more. One total a day is enough. It answers in the language the person speaks. It asks once, at closing time. |
| Close the month | The app asks on day 3. A person who keeps the books of several businesses closes the month of each. A paper that comes late: the app asks, this month or the old one. One file for an accountant: yes. |
| Products | The list is not needed at the start. A thing needs no picture. A price without a day starts today. Recipes come later. |
| Stock | Rice by a good guess: yes. A count once a month, of five things. |
| Sales from other programs | A file and an own address first, then a ready link for Loyverse. A count that a program sends waits for a yes. The register is right for the sales, the person for the cash. Sales go in by themselves after a good test. |
| Who owes me | All picks of the plan. |

One note on the evening message: the plan adds one question at 8 the next morning, when the day is still open. The owner has not seen that as a pick. From step 2 it is part of the one Inbox message of the day.

## Proposed by the plan

The owner agreed to the plan page (BP-14) before the turn to the engine (BP-13). These rows were written after that turn. Until the owner says something else, they stand.

| No. | Day | Proposal | Where it lives |
|---|---|---|---|
| BP-21 | 2026-12-24 | Six steps in this order, and a stop after step 1 for seven real evenings. | [blueprint.md](blueprint.md#4-the-six-steps) |
| BP-22 | 2026-12-24 | One door for every change, with six checks, and one save for the work, the entry and the receipt. | [engine.md](engine.md#2-the-door) |
| BP-23 | 2026-12-24 | One rule for saving alone: two proofs from two sources. No levels to set. In step 1 everything is one press. | [engine.md](engine.md#8-alone-or-ask-first) |
| BP-24 | 2026-12-24 | The list of things that always need a press, and a limit that starts at 20,000. | [engine.md](engine.md#8-alone-or-ask-first) |
| BP-25 | 2026-12-24 | The app never pays and never erases. | [engine.md](engine.md#8-alone-or-ask-first) |
| BP-26 | 2026-12-24 | The tax day of a sale never moves. | [engine.md](engine.md#9-undo-and-fixing) |
| BP-27 | 2026-12-24 | The AI never writes a number. A model may fill a card only after an exam of 40 sentences. | [engine.md](engine.md#4-numbers), [engine.md](engine.md#12-the-ai) |
| BP-28 | 2026-12-24 | A session is a shortcut for the person, and a wall for a helper and for another program. | [engine.md](engine.md#6-sessions) |
| BP-29 | 2026-12-24 | A workflow has one to eight steps in a row, without branches. A press turns on one exact version. | [engine.md](engine.md#7-runs-by-itself) |
| BP-30 | 2026-12-24 | With the BIR: what the app does now, later and never. | [steps/step-4.md](steps/step-4.md) |
| BP-31 | 2026-12-24 | Step 1 is 15 pull requests. Six of them can be built side by side. | [steps/step-1.md](steps/step-1.md) |
| BP-32 | 2026-12-24 | Ten checks say when the app is solid. | [blueprint.md](blueprint.md#8-when-it-is-solid) |
| BP-33 | 2026-12-24 | The list of things that are never built. | [blueprint.md](blueprint.md#4-the-six-steps) |
| BP-34 | 2026-12-24 | A helper is a new role, in step 2. | [steps/step-2.md](steps/step-2.md) |
| BP-35 | 2026-12-24 | On a phone the app is the web app on the Home Screen. A separate phone app is not planned. | [steps/step-1.md](steps/step-1.md) |
| BP-36 | 2026-12-25 | The older open work in [the index of plans](../README.md) waits while this plan runs. | [README.md](README.md) |
| BP-37 | 2026-12-25 | When one business pays for another, each business gets its own save, and both carry the same pair number. The door still opens one business at a time. | [steps/step-3.md](steps/step-3.md) |
| BP-38 | 2026-12-31 | A fix or an Undo takes the old entry back in full and posts the new one in full, each on its own day. Nothing is erased. | [engine.md](engine.md#9-undo-and-fixing) |
| BP-39 | 2026-12-31 | For entries saved by a card, bank matching looks at each line on a bank account, not at the whole entry. All other entries keep their behaviour. For one fix there are up to three lines: the old one, its take-back and the new one. A save after an Undo is one fix too. The first rule that fits counts. 1. The new line has the amount and the date of the old one: it stands in for it, and the old line and its take-back are left out. 2. The old line and its take-back have the same date: these two are left out. 3. The take-back and the new line cancel on the same date: these two are left out. 4. Else every line can be matched. A matched line is never left out. When the take-back has the date of the old entry, a match goes along to a new line that fits, or is removed. When the take-back has a later date, the match stays. A finished bank check never changes. | [steps/step-1.md](steps/step-1.md#3-the-journal-is-ready-for-cards) |

## Replaced

| What | Day | Replaced by |
|---|---|---|
| A wish to finish in less than three weeks | 2026-12-24 | BP-01 |
| The first order of the plan, in eleven parts, with the features one by one. Its features and rules stay. | 2026-12-24 | BP-13, BP-21 |
| Screens that are picked page by page, each in three designs. The mechanics of those pages stay. | 2026-12-24 | BP-13 |
| A proposal that the app never sends a tax return | 2026-12-23 | BP-04 |
| One Undo, which writes only the difference. It was the first half of BP-26. | 2026-12-31 | BP-38 |
