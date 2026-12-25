# The plan on one page

**Status:** the owner set the direction (BP-13) and agreed to the earlier plan page (BP-14). The six steps as they are written here are proposed, see [decisions.md](decisions.md). Nothing is built yet.

## 1. What Buwiz Books is

A shop owner says what happened today. The app keeps the books, the stock and the tax numbers, and it asks only what it does not know.

- It is for the owner of a small business first: a shop with a drawer and a phone, and nobody who studied accounting.
- It is AI native. The first screen is a box to speak or type. A person never has to know on which page a thing belongs.
- It grows with the business: more shops, more people, VAT, other countries. Nobody should have to change apps.
- It keeps the records. Buwiz Forms keeps none: it fills and files the forms. Books hands the checked numbers to it.

## 2. The direction: the engine first

The owner set this on 2026-12-24 (BP-13):

- What must be right and must last is the mechanics: the actions and their rules, the database, the jobs.
- Screens differ from person to person, and most can be made on demand. So they are not designed one by one.
- The screens that are fixed stay simple.
- Most things happen by themselves: journal entries, reports, tax sheets.
- Each person works in their own way. So people set up their own sessions and workflows, in one place.

**Four blocks. The whole app is made of them.**

| Block | What it is | The owner's words for it | In the code today |
|---|---|---|---|
| Action | One thing the app can do, with named blanks | TMP, quick action | TMP operations in `src/assistant/tmp.rs`: 19 fixed ones |
| Card | How the app shows or asks | gen-ui | Ten ready cards |
| Session | A person's own page: its buttons, its chat, who may see what | custom chat session | Not there: all chats are the same |
| Runs by itself | The same thing without a person, at a time or when something happens | routines, jobs, crons, workflow | Five timed tasks in `src/console/mod.rs` |

The **harness** is the loop around them: hear the words, pick the action, fill the blanks, knock at the door, show the card. [engine.md](engine.md) says how each part works.

**The proof is one evening.** At closing time the phone asks. The shop owner says one sentence. One card comes back. One press on Save writes the journal, with Undo. All four blocks are in it in their first form: an action, a card, a fixed page that becomes a session in step 2, and a job that asks by itself. That is [step 1](steps/step-1.md).

**Then the work stops for seven evenings with real people.** If the evening is used on five of the seven, the plan goes on. If not, the evening is changed, not the engine.

## 3. One app, one core, parts

It becomes a big app. It stays one app.

- **The core is always on:** the books, money, people, papers, questions, chats, products, sales and costs.
- **Parts come on when a business needs them:** Philippine taxes, Stock, Bills and plans, Sales from other programs. Later: hours, payroll, an own cash register.
- **Parts are compiled in.** They are packages inside one program. There are no plugins at run time and no WebAssembly. A customer can install nothing.
- **One server and one database.** The parts are not separate apps with separate databases. Nothing has to be copied from one to another.
- **Nobody sees the word "part" or "module".** A person sees three doors: Inbox, Records, Taxes. A new part comes on after one question. It adds one row in Records and its questions in the Inbox. It never adds a menu.
- **The first screen stays the box to speak or type.** Each part has one page of its own: one sentence, one number, one button, then the list.
- **A mini app is only another window** on the same server and the same data. None is built now. The server is made so that one can come later.
- **The app of today stays.** The books, bank matching, reports, month close and tax export are kept. The old screens are not drawn again. They stand behind one line in Records: "For the bookkeeper".
- The name stays Buwiz Books for now.

## 4. The six steps

| Step | What a person gets | What is in it |
|---|---|---|
| **[1. One evening](steps/step-1.md)** | The shop owner closes a day with one sentence. | The safe floor: only invited people, a nightly copy that was really brought back, a daily limit for the AI. The door, first with one cost typed in boxes. Setting up a shop. The day in boxes, then in words, in Tagalog and English. Undo. The message on the phone. All businesses on one page. |
| **Stop** | Seven real evenings. | Five of seven, or the evening changes. |
| **[2. Your own sessions](steps/step-2.md)** | Ask, keep the card, choose the buttons. A helper sends, the owner of the business says yes. | The Inbox, the helper, sessions, the three small buttons (Keep this, Make it a button, Do this every …), workflows, who owes me, Tell, Ask, Write it down, Stop everything. |
| **[3. Costs and the bank](steps/step-3.md)** | A photo, a file. What fits is saved alone. | Reading papers, bank and GCash files, matching, the bills paid each month, the first things the app saves alone, the list "What the app did". |
| **[4. The month and the BIR](steps/step-4.md)** | The month closes. The tax sheet is ready. | Closing a month, the 3% sheet, the 8% choice, 2307 papers, all due days. Aim: before April 26, 2027. |
| **[5. Goods and other programs](steps/step-5.md)** | The shelf moves with each sale. Customers get their bills. | Products with sizes and colours, packs, stock, sales from other programs, bills for customers. |
| **[6. Make your own](steps/step-6.md)** | Say it, try it, turn it on. | A whole wish in one sentence becomes a workflow, or a page for somebody else. |
| **Then** | One full month with all pilot businesses. | The paper notebooks go on next to it. When section 8 is true, it is solid. |

Rules of the order:

- Each step ends with something a person can press.
- Each step takes out the old way that it replaces.
- Stock needs products and sales first. The tax sheet needs the evening first.
- Each step gets an exact list of pull requests just before it starts. Step 1 has its list.

Earlier picks of the owner that stand, in another place:

- Stock was picked as the first part. It is still wanted early, but it needs sales and products first. So it is in step 5.
- The AI may send the returns that are switched on. This is kept. But the BIR must approve the app for each form first, and for sending alone the app needs their yes in writing. Until then the taxpayer presses.

**Right after the first full month:** recipes, on the table that packs use; one Buwiz login and one shared tax profile, so Forms and Books connect without a token that a person copies by hand; ready links for Loyverse, then Shopify and WooCommerce; e-mail coming in.

**Later:** clock in and out, then payroll; an own cash register; live talk; sending returns; mini apps in Buwiz Bot; VAT returns; equipment and loans; a second country.

**Never:**

- choose the 8% for somebody
- send another owner's return for them
- pay somebody
- print something that looks like a BIR invoice without an approval
- use a total over several owners for tax
- stop a sale because the stock says zero
- say that somebody stole
- a second database for a part
- plugins that customers install

## 5. Whose tax is it

- One set of books is one tax number. Two shops of the same person stand inside one business. Another person's shop is always its own business.
- One person can keep the books for several businesses. But each owner sends their own tax return, from their own account and with their own e-mail. The terms of the BIR's filing program allow only a person's own returns, or those of an accredited tax agent. See [rules-ph.md](rules-ph.md).
- "All my businesses" shows and links. It never saves anything, and it never adds up two owners for tax.
- The tax profile is the source of truth for tax. Each change in it starts on a day, not on a new year: a new BIR paper in June does not change May. Only the income tax choice, 8% or not, is for a whole year.
- The tax profile lives in Books first. Later it moves to the Buwiz account, and Books and Forms both read it.
- The core has no Philippine rule in it. The Philippine part answers four questions for the core: which accounts, which tax on this line on this day, which days are due, which words to show. Every rule is a line of data with a first day and a source. Another country is another part.

## 6. Who may see what

- The person named on the BIR paper owns that business. They can always see everything, take all data out, and stop anybody's access.
- A person who is new to the app starts with one page: the name of the shop, one number, three buttons, and the box to speak or type.
- A helper sees only what they sent. What a helper sends never goes into the journal by itself: the person who says yes does that.
- Words or a photo without a business stay on the phone until the person presses a name.
- The server opens one business at a time and checks the person each time.

## 7. What is there today, and what is new

The code was read at commit `68378e3`.

- **There today:** the books, accounts, bank matching, reading bank statements, reports, closing a month, the tax export to Buwiz Forms, an assistant with 19 fixed operations, all switched off, ten ready cards, five timed tasks, signed messages to other programs. More than 100 tables.
- **New:** 34 tables, 69 actions and 21 jobs. The five timed tasks of today stay. Eleven old tables change, eight go away. They come step by step: the first evening needs eleven tables. [spec.md](spec.md) lists each one.
- **Not a rewrite.** New parts are packages in the one program. The steps of a workflow run in a small runner of our own, because a step and its work must be one save.
- **Also in step 1:** a business without VAT gets a list of accounts without VAT accounts, and a wash is booked as a sale.

## 8. When it is solid

One full month with all pilot businesses, and then:

1. No day is missing, and every day is the same as in the notebook, or the difference has a reason.
2. Bank, GCash and each drawer are the same as counted.
3. One 3% sheet and one 8% sheet are the same as made by hand, to the peso.
4. Each shop owner closes seven evenings in a row without calling for help.
5. Everybody sees only what is theirs. Every page is tried as a helper.
6. Nothing counts twice: said, photographed and in the bank file is one cost. One message sent three times is one sale.
7. A wrong amount, a wrong day and a wrong business can each be repaired on the phone.
8. Each time five things are counted, the shelf is the same as the app, or the difference has a reason.
9. Yesterday's copy comes back on another machine with the same totals. One evening works without the AI.
10. A shop owner who has never seen the app closes a day while nobody helps.

Then other people may come in. There is no date.

## 9. Hard to change later

These four are costly to change once data is in. All other picks are easy to change.

1. One tax number is one set of books.
2. One server and one database.
3. The shape of the product list: a thing, its kinds, a price from a day on.
4. The evening message comes first.

## 10. Where each wish lives

Every wish of the owner has a place. A wish without a place yet is in [open-questions.md](open-questions.md).

| The wish | Where it lives | When |
|---|---|---|
| A guided chat, or one card without a chat, on the same blanks | [engine.md, actions](engine.md#3-actions-and-blanks) | Step 1 |
| The journal writes itself | [Step 1](steps/step-1.md) | Step 1 |
| An app on the phone for costs and bills | The same app, as an icon on the Home Screen. No separate app. | Step 1 |
| A quick action: one button with the blanks filled | "Make it a button", [engine.md, cards](engine.md#5-cards) | Step 2 |
| A chat session for one job, with chosen buttons and its own access | [engine.md, sessions](engine.md#6-sessions) | Step 2 |
| A dashboard for each person that nobody has to design | [engine.md, cards](engine.md#5-cards) | Step 2 |
| A list, bars or one number, by the screen and by taste | One card, several looks: [engine.md, cards](engine.md#5-cards) | Step 2 |
| One Inbox where all attention goes | [Step 2](steps/step-2.md) | Step 2 |
| Workflows, each person their own | [engine.md, runs by itself](engine.md#7-runs-by-itself) | Step 2. A whole wish in one sentence: step 6 |
| Reports that come by themselves | "Do this every …", and the Sunday card | Steps 2 and 3 |
| Costs by photo, bank and GCash files | [Step 3](steps/step-3.md) | Step 3 |
| Everything automatic where it is safe | [engine.md, alone or ask first](engine.md#8-alone-or-ask-first) | Step 3 |
| Closing a month | [Step 4](steps/step-4.md) | Step 4 |
| Filing at the BIR | The sheet is ready to the peso and the taxpayer presses. Sending alone only when the BIR says yes in writing. | Step 4 |
| Buwiz Forms connected to Books | The checked sheet goes there. Nothing is typed twice. The export exists today: [buwiz-forms-export.md](../../buwiz-forms-export.md). | Step 4 |
| The six BIR books | Views of the one journal, under Taxes | Step 4 |
| A tax profile that changes over the years | `tax_profiles`, each change from a day on | Step 4 |
| Webhooks that change the count | One address and one secret for each program: [Step 5](steps/step-5.md) | Step 5 |
| A product catalogue with sizes, colours and prices | [Step 5](steps/step-5.md) | Step 5 |
| Services and subscriptions, with nothing to count | A kind of product. A monthly plan has its bill ready each month. | Step 5 |
| Bills for customers | [Step 5](steps/step-5.md) | Step 5 |
| A cash register (POS) | Not built. Any register can send its sales. Ready links come after the first full month. | Step 5, then after the first full month |
| Recipes | On the table that packs use | After the first full month |
| One Buwiz login, one tax profile for Books and Forms | Then Forms and Books connect without a token that a person copies by hand. | After the first full month |
| Clock in and out, payroll | Until then "helper 500" in the evening sentence is enough. | Later |
| Buwiz Bot and mini apps | Another window on the same server. Nothing is built twice. | Later |
| Other countries | No country rule in the core, from the first day. A second country is another part. | Design: now. A second country: later |
| VAT returns | For when a business grows over three million. | Later |

## 11. By hand until step 4

The app can not do any tax work before step 4. Until then all BIR days are done by hand, and the paper books go on. [rules-ph.md](rules-ph.md#by-hand-until-step-4) has the list.
