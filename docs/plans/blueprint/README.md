# The blueprint

This folder is the plan Buwiz Books is built from, from 2026-12-25 on. It says what comes next, in which order, and why. Everything that is on `main` today stays. The new things are built next to it.

**Status, 2026-12-25:** a plan. Nothing in this folder is built yet. No step starts before the owner says "start". Merging this folder is not that word.

## In one line

A shop owner says what happened today. The app keeps the books, the stock and the tax numbers, and it asks only what it does not know.

## The plan in ten lines

1. **The engine comes first.** Four blocks make the whole app: an *action* (what the app can do), a *card* (how it shows or asks), a *session* (a person's own page, with its own buttons, chat and access), and *runs by itself* (the same thing without a person).
2. **Screens are not designed one by one.** A person asks, keeps the card they like, and that is their screen. The few fixed screens stay simple.
3. **Every change to the books goes through one door.** It checks who it is, if they may, if every blank is right, if it came before, if the month is open, and if it may save alone or must ask.
4. **The app saves alone only when two proofs from two sources agree.** One proof needs one press. Some things always need a press. The app never pays and never erases.
5. **The proof of the engine is one evening.** The phone asks at closing time. One sentence comes back as one card. One press writes the journal. One Undo takes it back.
6. **Then six steps**, each ending with something a person can press: one evening, own sessions, costs and the bank, the month and the BIR, goods and other programs, make your own.
7. **After step 1 the work stops for seven real evenings.** Used on five of the seven, the plan goes on. If not, the evening changes, not the engine.
8. **One app, one server, one database.** A small core, and parts that are compiled in. No plugins at run time.
9. **No country rule in the core.** Philippine tax rules are lines of data with a first day and a source.
10. **No date.** It launches when one full month with the pilot businesses passes ten checks.

## Read in this order

| File | What it holds | It owns |
|---|---|---|
| [blueprint.md](blueprint.md) | The plan on one page | The order of the steps, what is never built, when it is solid, where each wish lives |
| [engine.md](engine.md) | How the engine works | The door, actions, cards, sessions, workflows, the rule for saving alone, Undo |
| [spec.md](spec.md) | The one list | Every new table, action and job, once, by step |
| [steps/step-1.md](steps/step-1.md) | Step 1 as 15 pull requests | Files, migrations, routes, tests and "done when" of each |
| [steps/step-2.md](steps/step-2.md) to [steps/step-6.md](steps/step-6.md) | The later steps as outlines | The rules of each feature and its "ready when" |
| [rules-ph.md](rules-ph.md) | Philippine rules, checked on 2026-12-24, with sources | Dates, rates, limits, and what is done by hand until step 4 |
| [example.md](example.md) | The example: three invented businesses on one invented day | The people, the shops and the amounts that texts, tests and pictures share |
| [decisions.md](decisions.md) | What was decided, when, and by whom | The decision log |
| [open-questions.md](open-questions.md) | What is not known or not decided | Each open point, with the default in use |
| [pictures.md](pictures.md) | Links to the drawn pages | Which picture shows which part of the plan |
| [CHANGELOG.md](CHANGELOG.md) | Every change to this plan | The history |

## Where things stand

| Step | What a person gets | Plan | Built |
|---|---|---|---|
| [1. One evening](steps/step-1.md) | A shop owner closes a day with one sentence. | Exact list: 15 pull requests | 0 of 15 |
| Stop | Seven real evenings. Five of seven, or the evening changes. | — | — |
| [2. Your own sessions](steps/step-2.md) | Ask, keep the card, choose the buttons. A helper sends, the owner of the business says yes. | Outline | — |
| [3. Costs and the bank](steps/step-3.md) | A photo, a file. What fits is saved alone. | Outline | — |
| [4. The month and the BIR](steps/step-4.md) | The month closes. The tax sheet is ready. | Outline | — |
| [5. Goods and other programs](steps/step-5.md) | The shelf moves with each sale. Customers get their bills. | Outline | — |
| [6. Make your own](steps/step-6.md) | Say a whole wish, try it, turn it on. | Outline | — |
| One real month | All pilot businesses, for one full month. | [Ten checks](blueprint.md#8-when-it-is-solid) | — |

An outline becomes an exact list, like step 1, just before its step starts. It is written against the code as it is on that day.

## How this plan changes

This plan is meant to be changed. These rules keep it one plan.

1. **This folder is the plan of record.** Where a picture, a chat or an older file says something else, this folder wins.
2. **One fact lives in one file.** The table above says which file owns what. Other files link to it and do not repeat it.
3. **A change to the plan is a pull request on this folder.** It changes the file that owns the fact and adds one line to [CHANGELOG.md](CHANGELOG.md).
4. **A choice between options is a decision.** It also gets a row in [decisions.md](decisions.md). A decision that is replaced stays in the list, marked with the row that replaced it.
5. **Code that departs from the plan changes the plan in the same pull request.** The plan and `main` never say two things.
6. **After each merged pull request of a step,** its row in the step file gets the pull request number, and the count in the table above goes up.
7. **After each step,** the step file gets a short part "What we learned". Then the outlines of the later steps are read again and corrected.
8. **An answered question** moves into the file that owns the fact. In [open-questions.md](open-questions.md) it goes to the answered list, with the day.
9. **The example stays the same everywhere.** [example.md](example.md) owns the names and amounts of the story. A new person or amount is added there first. A test may use other inputs.
10. **The pictures follow the plan.** When the plan changes, the page that draws it is drawn again, and [pictures.md](pictures.md) keeps the link.

## What this plan never holds

This repository is public. So this folder holds no real names, no real amounts, no address of a server and no key. Every person, shop and amount in the examples is invented.

## The older plans in `docs/plans`

- [review-spec.md](../review-spec.md) and [verification-and-ci-plan.md](../verification-and-ci-plan.md) are rules, not plans. They hold for every pull request that is built from this folder, together with `AGENTS.md` at the root.
- [v1-decisions.md](../v1-decisions.md) stays the record of what v1 is. Where this plan adds to it, such as a new role in step 2, the step that does it says so.
- The open work listed in [the index of plans](../README.md) is not cancelled. It waits while this plan runs. When the exact list of a step is written, it says which older item it finishes or replaces.

## Words

| Word | Meaning |
|---|---|
| The owner | The person who decides about this plan. |
| Business | One set of books and one tax number. In the code: a workspace. |
| Shop | A place that sells, inside a business. A business can have many. |
| Place of money | A drawer, the box at home, GCash, a bank account. In the code: a financial account. |
| Action | One thing the app can do. It has a name and blanks. |
| Blank | One value an action needs, with a kind: money, a day, a person. |
| Card | How the app shows something or asks something. |
| Session | A person's own page: its buttons, its chat, and who may see what. The table is called `pages`. |
| Workflow | One to eight actions in a row that run by themselves. The table is called `routines`. |
| The door | The one way in for every change. |
| Receipt | The proof of one change. Undo reads it. |
| Proof | One source that says a thing: a person's words, a paper, the bank, a cash register. |
| Helper | A person who works in a shop and may only send things in. The role comes in step 2. |
| The keeper | In the example: the person who keeps the books for all three businesses. |
