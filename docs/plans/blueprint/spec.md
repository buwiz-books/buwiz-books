# The one list

Every new table, every action and every job, once. The step files and the pictures take their names from here. Nothing in this list is built yet.

**How to read it**

- A *pack* is the package in the code where a thing lives: The engine, The day and costs, Goods, Other programs, Month and tax.
- An action *only shows*, *changes a setting*, *writes in the books* or *goes out*. [engine.md](engine.md#3-actions-and-blanks) says what that means.
- The rule of an action says who may do it, and when it needs a press. [engine.md](engine.md#8-alone-or-ask-first) has the one rule behind them.
- A table is listed under the step that makes it. Fields that a later step adds are listed under that later step.
- For step 1 the exact columns, keys and checks are in [steps/step-1.md](steps/step-1.md). If the two differ, that is a mistake: both are corrected in the same change.
- "You" in this list is the person who uses the app.

## Counts

| | Step 1 | Step 2 | Step 3 | Step 4 | Step 5 | Step 6 | All |
|---|---|---|---|---|---|---|---|
| New tables | 11 | 4 | 3 | 6 | 10 | 0 | 34 |
| Changes to old tables | 6 | 5 | 3 | 0 | 0 | 0 | 14 on 11 tables |
| Actions | 9 | 17 | 11 | 14 | 18 | 0 | 69 |
| New jobs | 5 | 4 | 6 | 3 | 3 | 0 | 21 |

The five timed tasks of today stay, on two rows. 8 old tables go away. Both lists are at the end.

## Step 1: One evening

Jen closes a day with one sentence. The rules of this step are in [steps/step-1.md](steps/step-1.md).

### New tables (11)

| Table | Pack | Fields | Why |
|---|---|---|---|
| `action_receipts` | The engine | action, action_version, effect, repeat_key, request_hash, blanks, before, records, started_by, actor_id, why, undoes_receipt_id | One proof for each change. Rows are only added: the app login may insert and read, not change or delete. Unique: business + action + repeat_key. “before” keeps the old version, so Undo and Put it back need no other table. |
| `questions` | The engine | kind, action, blanks, missing, words, why, choices, proofs, same_key, seen_hash, for_user_id, for_right, state, later_until, answer, answered_by, receipt_id | The one Inbox. The prepared slip stays on the server: the phone sends only its number and what was changed. Before saving, the numbers are read again. words and why hold the name of the text, so it shows in English or Tagalog. |
| `messages_out` | The engine | question_id, receipt_id, to_user_id, way, subject_key, state, tries, next_try_at, no_use_after, last_error, sent_at | Messages to people. Written in the same save, sent by a job. A knock is of no use when the evening is over, so it stops by itself. News for other programs keeps its own table, webhook_deliveries. |
| `phones` | The engine | user_id, address, keys, phone_name, last_ok_at, gone_at | One row for each phone that may get a knock. It belongs to a person, not to a business: one phone serves all three. A phone that does not answer any more is taken off. |
| `shops` | The day and costs | name, colour, dimension_id, income_account_id, drawer_place_id, box_place_id, gcash_place_id, closes_at, day_ends_at, open_days, stays_in_drawer, asks_user_id, closed_on | One tax number is one set of books. Shops live inside it. A shop is closed, never deleted. |
| `shop_days` | The day and costs | shop_id, day, state, start_amount, counted_amount, should_be, said_total, gap, gap_answer, stays_for_tomorrow, sure, saved_by, saved_at, rev | One row for each shop and day: open, waiting (from a helper, step 2), saved or rest. It also holds the drawer count. The row is made and locked before a day is saved, so two phones can not save the same day. |
| `sales` | The day and costs | shop_id, shop_day_id, till, kind, state, day, happened_at, total, taken, discount, tax_total, currency, person_id, inside_sale_id, due_on, paper_number, income_account_id, income_category, vat_class, sure, came_from, rev, replaces_id, created_by | Every sale from everywhere: the total of a day, one unpaid wash, a bill, a register receipt. A bill is only a sale with a last day. The tax label is copied into the sale, so an old sale never changes. |
| `money_lines` | The day and costs | group_id, day, shop_id, shop_day_id, place_id, direction, amount, why, person_id, sale_id, cost_id, state, came_from, created_by | All money that moved, in one table. Who owes me = the open part of the sales. A payment is never a sale. |
| `costs` | The day and costs | shop_id, shop_day_id, day, person_id, what, account_id, total, currency, state, came_from, rev, replaces_id, created_by | One bill, receipt or market trip. counts_on: the light bill of December counts in December, also when it comes on January 15. home_amount is the part for the house. What I owe is worked out, never stored. |
| `entry_sources` | The day and costs | journal_id, receipt_id, record_type, record_id, version, part, takes_back | The bridge to the journal. A part says what the books should show. When it changed, one helper takes the old entry back and posts the new one in full. takes_back marks the entries that take back. Unique for the new entry: record + version + part. Step 3 adds pair_id, for a debt between two businesses. |
| `learned_answers` | The day and costs | topic, their_words, words_key, shop_id, account_id, person_id, place_id, always, starts_on, answered_by, taken_back_at | “Dodong”, “the box at home”, “the light bill is 60% shop”. Asked once. Only a person who may do the action can teach it, with a Forget button. |

### Old tables that get something (6)

- `workspaces`: is_practice: a practice business sends nothing out
- `workspaces`: ai_daily_budget_usd: the most the AI may spend in one day, it starts at 1.00
- `users`: locale: English or Tagalog, empty until the person picks
- `journal_headers`: tax_day: the day it counts for tax, never changed
- `journal_lines`: no new field. Each new line carries its shop in the place that exists
- `financial_accounts`: shop_id

### Actions (9)

| Action | In words | Pack | Does | Blanks | Rule |
|---|---|---|---|---|---|
| `undo` | Undo | The engine | writes in the books | receipt | Step 1: everybody who may book. From step 2: the one who did it, or somebody who may say yes for that shop. It asks when the month is closed, from step 4 also when a return was sent. |
| `question.answer` | Answer a question | The engine | changes a setting | question, answer, only this time or always | Whoever has the right for the action behind it. |
| `shop.save` | Add or change a shop | The day and costs | changes a setting | name, colour, closing time, open days, drawer, box at home, GCash, what stays for tomorrow, who closes | Only the owner. A closed shop keeps its old days. |
| `day.close` | Close the day | The day and costs | writes in the books | shop, day, drawer_start, drawer_now, paid_out [what, amount, person, from], wallet_in [place, amount], not_paid [person, amount], old_debts_paid [person, amount, place], i_took, money_in_no_sale [why, amount, person, place], said_total, stays_for_tomorrow | Same when: shop + day. In step 1 always one press. Later: two proofs alone, one proof one press, from a helper your yes. Costs written earlier that day are on the card already. The same thing with the same amount is asked once. |
| `day.fix` | Fix a day | The day and costs | writes in the books | shop, day, only what changes | Shows was and will be. Takes back what changed and posts it again. Another day is Undo and a new save. In a closed month it is written today and keeps its tax day. |
| `day.rest` | We were closed | The day and costs | changes a setting | shop, day, every week or once | Free, unless there is money on that day. |
| `day.show` | How was the day? | The day and costs | only shows | shop, day or week or month | For one day it never says “profit”. |
| `start.numbers` | What do you have today? | The day and costs | writes in the books | shop, first_day, places [place, amount], owed_to_us [person, amount], we_owe [person, what, amount], deposits [person, amount] | Every line may stay empty: “not known yet”. |
| `cost.save` | Save a cost | The day and costs | writes in the books | shop, day, what, amount, paid from, who got it | In step 1 typed or said: one press. After the day is saved, a cost from the drawer goes through “Fix a day”. From step 3 also from a photo and the bank: alone when two of these agree, your words, the paper, the bank. New supplier: one press. |

### Jobs (5)

| When | What | How | If it did not run | Name in the code |
|---|---|---|---|---|
| Each minute | Send what waits | Tries again after 1, 5 and 30 minutes. A knock stops when the evening is over. | The question stays on the page. | `send_messages` |
| 3 am | Check the receipts | Does each receipt still fit the books? | You get one question. | `check_receipts` |
| 6 am | Copy everything | The server makes a locked copy, another machine fetches it. Once a month we bring one back as a test. | The other machine sees that it is missing. From step 2 it writes to you. | `backup` |
| 8 am | A day is missing | “Yesterday: closed, or shall we type the total?” Once. From step 2 the message of the Inbox asks it. | The day stays on the list. | `day_missing, one call each minute together with ask_for_the_day` |
| Closing time | Ask how the day was | One knock on the phone of the person who closes. | The 8 am question comes. | `ask_for_the_day` |

## Step 2: Your own sessions

You ask, keep the card and choose the buttons. A helper sends, you say yes. The rules of this step are in [steps/step-2.md](steps/step-2.md).

### New tables (4)

| Table | Pack | Fields | Why |
|---|---|---|---|
| `pages` | The engine | for_user_id, name, purpose, actions, only_these, quick, fixed_blanks, who, screen, state, version, starter_key, changed_by_user, made_by | A session is one row here. Its cards are saved as action + blanks + look, never as a drawing. Not called “sessions”: that table holds the logins. |
| `own_notes` | The engine | list_name, day, shop_id, person_id, number, words, made_by | For “Write it down”. Your own numbers. They never touch the books, the tax or the stock. |
| `routines` | The engine | page_id, name, start_kind, start_rule, steps, version, approved_version, approved_by, runs_as, is_on, next_run_at | One to eight steps in a row, made of actions. Your press turns on one exact version. Any change turns it off until somebody with all the rights turns it on again. |
| `routine_runs` | The engine | routine_id, version, steps, slot_key, state, step_no, results, question_id, tries, next_try_at | What people see as “What it did”. Unique: routine + slot_key. The key is the shop’s day, week or month, never the hour, so it can not run twice. |

### Fields it adds to tables of an earlier step

- `action_receipts`: yes_by, page_id, run_id
- `questions`: page_id, run_id
- `messages_out`: run_id, to_address
- `sales`: goes_back_to_id

### Old tables that get something (5)

- `workspaces`: stopped_at: the big stop
- `workspace_members`: the role “helper”, may_say_yes, shop_ids
- `parties`: keeps_tax_rate. also_called and same_as_id when two names must become one
- `assistant_threads`: page_id, day
- `assistant_turns`: answer, way, question_ids

### Actions (17)

| Action | In words | Pack | Does | Blanks | Rule |
|---|---|---|---|---|---|
| `page.make` | Make a page | The engine | changes a setting | name, for whom, buttons, cards, only_these | Everybody for themselves. For somebody else only the owner or an admin, and it is a question to them. |
| `page.keep` | Keep this | The engine | changes a setting | card, page | Everybody, on their own page. |
| `page.change` | Change this page | The engine | changes a setting | page, buttons, cards, order, only_these | Everybody their own. For somebody else it is a question to them. |
| `page.put_back` | Put it back | The engine | changes a setting | page, version | Everybody their own. |
| `tell` | Tell somebody | The engine | goes out | person inside the business, words, card | Quiet inside the business. Outside it always needs a press. |
| `ask` | Ask somebody | The engine | changes a setting | person, question, kind of answer, until when | The answer fills a blank of the next step. |
| `write_down` | Write it down | The engine | changes a setting | list name, day, shop, person, number or words | Never touches the books. |
| `routine.make` | Do this every … | The engine | changes a setting | what starts it, steps, shop | It starts turned off. |
| `routine.try` | Try it on yesterday | The engine | only shows | routine, days | It only prepares. Nothing is saved. |
| `routine.switch` | Turn it on, turn it off | The engine | changes a setting | routine, version | Turning on always needs a press. Turning off never. |
| `stop.all` | Stop everything | The engine | changes a setting | none | One press, also by voice. |
| `person.let_in` | Let somebody in | The engine | changes a setting | person, what they may do, which shops | Always one press, only the owner. |
| `sale.add` | One sale | The day and costs | writes in the books | shop, day, thing or words, amount, paid where or not yet, person | Asks: is this already in the total of the day? |
| `sale.back` | Money back or a lower price | The day and costs | writes in the books | sale, amount, from which place, can we sell it again | Always one press. The money goes back today, the old sale stays on its day. A wash can not come back to the shelf. |
| `money.move` | Move money | The day and costs | writes in the books | from, to, amount, day, why | “I took 300” is drawer to me. Alone when both sides are seen. |
| `owed.show` | Who owes me? | The day and costs | only shows | person, shop, only late | Not for helpers. |
| `owed.paid` | They paid | The day and costs | writes in the books | person, amount, place, day, for which bill, kept back for the BIR | Alone when the bank and one bill agree, to the centavo and with the name. When less came than the bill says, it always asks. |

### Jobs (4)

| When | What | How | If it did not run | Name in the code |
|---|---|---|---|---|
| Each minute | What is due? Start it | One call for all workflows. It also starts again what got stuck. | The next minute does it. | `routines_tick + AdvanceRoutineJob` |
| 7 am, or the hour the person picks | The message of the Inbox | At most three questions, for all shops together. What is due, what runs out. It takes over the 8 am question of step 1. | It comes when the server is back. | `morning` |
| Each hour | Did everything run? | What was missed runs now, only the newest time. | A watcher at another place calls you. | `did_it_run` |
| Every 5 minutes, from outside | Is the app alive? | A small service at another place looks at it. | It writes to you. | `watcher` |

## Step 3: Costs and the bank

A photo, a file. What fits is saved alone. The rules of this step are in [steps/step-3.md](steps/step-3.md).

### New tables (3)

| Table | Pack | Fields | Why |
|---|---|---|---|
| `papers` | The day and costs | kind, file_hash, taken_at, shop_id, person_id, what_was_read, not_sure_about, belongs_to_type, belongs_to_id | A photo or file, kept once. Unique: file_hash. A paper may only fill blanks, never pick an action. |
| `paper_files` | The day and costs | paper_id, content_type, size, bytes | The picture itself, apart, so lists stay fast. |
| `repeats` | The day and costs | direction, person_id, shop_id, what, amount, currency, day_of_month, first_month, last_month, next_on, who_makes_the_bill, state | We pay rent each month, a customer pays us each month: the same thing with another direction. |

### Fields it adds to tables of an earlier step

- `action_receipts`: proofs
- `sales`: repeat_id, repeat_month
- `costs`: counts_on, home_amount, due_on, has_paper, tax_total, outside_number, repeat_id, repeat_month
- `learned_answers`: share
- `entry_sources`: pair_id, the same number in both businesses when one pays for another

### Blanks it adds to actions of an earlier step

- `cost.save`: for which month, not paid yet, due on, paper, part for the home, kept back for the BIR and its code, paid for another business

### Old tables that get something (3)

- `workspaces`: ask_above: your limit, it starts at 20,000
- `reconciliation_matches`: one book line may have many bank lines
- `statement_lines`: line_key against doubles

### Actions (11)

| Action | In words | Pack | Does | Blanks | Rule |
|---|---|---|---|---|---|
| `log.today` | What the app did | The engine | only shows | day or week, shop, only without my yes | Everybody who may see the business. |
| `entry.explain` | Why is this here? | The engine | only shows | receipt | The words, the proofs and the photo. |
| `paper.read` | Read this photo | The day and costs | changes a setting | photo or file, shop | It books nothing. It fills the blanks of one of a few cards. |
| `cost.paid` | This bill is paid | The day and costs | writes in the books | bill, amount, place, day | It only writes down that you paid. It never pays. |
| `cost.show` | What did we spend? | The day and costs | only shows | shop, time, kind, only without a paper | Not for helpers. |
| `owe.show` | What do I owe? | The day and costs | only shows | shop, until which day | Not for helpers. |
| `repeat.save` | Every month | The day and costs | changes a setting | we pay or we get, person, what, amount, day, first month | It only prepares cards. |
| `file.load` | Load a bank or GCash file | The day and costs | changes a setting | file, place | The same file twice adds nothing. |
| `file.match` | Find what these lines are | The day and costs | writes in the books | place, days | Looks for money that was said, then a bill, then your rule, then it asks. Never the amount alone. |
| `money.where` | Where is my money? | The day and costs | only shows | day | Each place, with the last proof and its day. |
| `entry.fix` | Wrong account, shop or person | The day and costs | writes in the books | receipt, right value, only this time or always | Offers to repair the others that were done the same way. |

### Jobs (6)

| When | What | How | If it did not run | Name in the code |
|---|---|---|---|---|
| When it comes | Read a photo | Fills the blanks. It saves nothing. | It waits as “not read yet”. | `paper.read` |
| When it comes | Match a bank or GCash file | Looks for money that is already there. | The lines wait in the list. | `file.match` |
| 2 am | Try the open bank lines again | A new bill may fit now. | Tomorrow again. | `file.match` |
| Sunday | What I did alone | “41 things. Here are the biggest five.” | Next Sunday shows two weeks. | `week_card` |
| Day 1 | Rent, light and other bills we pay | Prepares the cards. If one does not come by its day, it asks. | The next morning does it. | `repeats` |
| Day 2 | Where is the bank file? | Asks for the file of last month. | Again on day 5. | `ask_for_files` |

## Step 4: The month and the BIR

The month closes, the tax sheet is ready. The rules of this step are in [steps/step-4.md](steps/step-4.md).

### New tables (6)

| Table | Pack | Fields | Why |
|---|---|---|---|
| `tax_profiles` | Month and tax | person_id, starts_on, tin, branch, rdo, person_or_company, vat, registered_taxes, taxpayer_user_id, what_for, rate_key, confirmed_by | From a day on. No person means: us. taxpayer_user_id is the only one who may press “I checked it”. |
| `tax_year_choices` | Month and tax | year, way, chosen_with, chosen_on, locked_at | 8%, real costs or 40%. For one year. Never copied to the next. |
| `account_tax_labels` | Month and tax | account_id, starts_on, income_category, vat_class, atc_code | The tax label with a first day. So a change in January does not change last quarter. |
| `tax_papers` | Month and tax | direction, person_id, quarter, quarter_on_paper, atc, base, amount, state, paper_id | The 2307: one we wait for, one we must give. |
| `tax_returns` | Month and tax | form, period, state, boxes, numbers_hash, rule_ids, checked_by, proof_paper_ids, fixes_return_id | One sheet for each form and period. Checked numbers are frozen. |
| `month_closes` | Month and tax | month, state, checks, questions_open, frozen_numbers, numbers_hash, closed_by, closed_at, opened_again_reason | What was checked, what was not known, and the numbers the report showed. |

### Actions (14)

| Action | In words | Pack | Does | Blanks | Rule |
|---|---|---|---|---|---|
| `tax_paper.save` | The 2307 is here | Month and tax | changes a setting | customer, quarter, base, amount, photo | The quarter on the paper decides. |
| `tax_paper.show` | Which 2307 are missing? | Month and tax | only shows | quarter, person | Says what each one is worth. |
| `month.check` | Is the month ready? | Month and tax | only shows | month | Runs every night. |
| `month.close` | Close the month | Month and tax | writes in the books | month | One press. After three clean months the app asks once if it may do it alone. |
| `month.open_again` | Open a closed month | Month and tax | writes in the books | month, reason | Always a press. |
| `report.make` | Show me the month | Month and tax | only shows | month, compare with | The frozen numbers. |
| `books.take_out` | Take all my books out | Month and tax | goes out | from day, to day | Always a press. |
| `tax.due` | What is due? | Month and tax | only shows | from today, days | It works out the days. It does not store them. |
| `tax.make_sheet` | Make the tax sheet | Month and tax | changes a setting | form, period | Alone. A sheet changes nothing. |
| `tax.check_sheet` | I checked it | Month and tax | changes a setting | sheet | Only the person on the BIR paper. |
| `tax.hand_over` | To Buwiz Forms | Month and tax | changes a setting | checked sheet | One press. |
| `tax.proof` | It is sent | Month and tax | changes a setting | sheet, day, screenshot, reference | One press. |
| `tax.year_choice` | 8% or normal for this year? | Month and tax | changes a setting | year, way | Always the taxpayer. It never says “best”. |
| `tax.profile_change` | My BIR paper changed | Month and tax | changes a setting | photo, what changed, from which day | Always a press. |

### Jobs (3)

| When | What | How | If it did not run | Name in the code |
|---|---|---|---|---|
| 1 am | Check the running month | Is every open day here? Does each bank line have a partner? Does the money fit? | The morning says so. | `night_check` |
| Day 3 | Start to close the last month | Works through the checks each morning. It waits for the light and water bills. At most ten questions, three on one day. | It goes on where it stopped. | `month_end` |
| After the quarter | Make the tax sheets | And the papers for your landlord. | Reminders 14, 7, 3 and 1 day before. | `tax_sheets` |

## Step 5: Goods and other programs

The shelf moves with each sale. Your customers get their bills. The rules of this step are in [steps/step-5.md](steps/step-5.md).

### New tables (10)

| Table | Pack | Fields | Why |
|---|---|---|---|
| `sale_lines` | The day and costs | sale_id, line_no, variant_id, name_as_said, quantity, unit, unit_price, discount, total, tax_key, tax_amount, back_on_shelf | What was sold. Name and price are copied, so old sales never change. An unknown name keeps its money. |
| `cost_lines` | The day and costs | cost_id, line_no, variant_id, name_as_said, quantity, unit, unit_cost, total, account_id, shop_id, for_home | What was bought. A line with a counted thing puts the shelf up. |
| `products` | Goods | name, kind, option1_name, option2_name, option3_name, option_values, tax_key, income_account_id, same_as_id, put_away_at | Goods, a service, a dish or a monthly plan. At most three differences, such as size and colour. |
| `product_variants` | Goods | product_id, value1, value2, value3, code, barcode, unit, count_how, repeat_every_month, tell_under, put_away_at | The line with a price and a count: “Shirt, black, M”. |
| `variant_prices` | Goods | variant_id, price, currency, starts_on, set_by | A price from a day on. Old sales keep their price. |
| `variant_parts` | Goods | variant_id, part_variant_id, quantity, starts_on | First only packs: one case is 24 bottles. Recipes use the same table later. |
| `stock_moves` | Goods | variant_id, shop_id, quantity, reason, how_sure, happened_at, as_of_day, unit_cost, source_type, source_id, source_rev, source_line | A list that only grows. What is left = the last count plus everything after it. |
| `stock_months` | Goods | variant_id, shop_id, month, quantity_left, average_cost, value, rev | The closed month of each thing. |
| `connections` | Other programs | public_id, name, shop_id, till, kind, state, counts_from, secret_encrypted, switched_on_by, last_message_at | One address and one secret for each program. The secret decides which business it is, never the message. |
| `messages_in` | Other programs | connection_id, kind, outside_id, rev, read_hash, body, happened_at, received_at, result, reason_in_words, record_type, record_id, tries, next_try_at | Saved before anything else happens. Unique: connection + kind + outside_id + rev, so a sale that is sent twice counts once. It can become a sale, money back, or a count. |

### Fields it adds to tables of an earlier step

- `action_receipts`: outside_id
- `sales`: connection_id, outside_id, outside_rev
- `learned_answers`: connection_id, variant_id
- `repeats`: variant_id, it points to the plan, so a new price reaches the monthly bill

### Actions (18)

| Action | In words | Pack | Does | Blanks | Rule |
|---|---|---|---|---|---|
| `thing.save` | Add or change a thing | Goods | changes a setting | name, kind, up to 3 differences, prices, unit, count it or not | One press. A photo of the price board makes many. |
| `thing.price` | New price | Goods | changes a setting | thing, price, from which day | One press. |
| `thing.same` | These two are the same | Goods | changes a setting | the one to keep, the other | Always one press. |
| `thing.show` | What do we sell? | Goods | only shows | kind, word, shop | Everybody. |
| `stock.show` | How many are left? | Goods | only shows | thing, shop, only what runs low | Says exact, about, or not known yet. Never below zero. |
| `stock.count` | I counted | Goods | changes a setting | shop, thing, how many, when | A count always wins. |
| `stock.lost` | Something happened to it | Goods | changes a setting | thing, how many, why, shop | It never says “stolen” by itself. |
| `link.make` | Connect a program | Other programs | changes a setting | name, shop, till, first day that counts | Always a press. Shows the key once. |
| `link.switch` | Test, On, Stop | Other programs | changes a setting | connection, new state | On needs a press. Stop never. |
| `link.new_key` | New secret key | Other programs | changes a setting | connection | Always a press. |
| `message.take` | Take in one message | Other programs | writes in the books | filled from the message: number, version, time, things, total, how paid | For 7 days you check its sales in the evening, then alone. A count of the shelf always waits for your yes. |
| `sales_file.load` | Load a sales file | Other programs | writes in the books | file, connection | Shows first what it would do. |
| `name.answer` | What is this? | Other programs | changes a setting | their word, our thing | The money counts at once. The shelf waits for your answer. |
| `link.log` | What came in | Other programs | only shows | connection, day | Each message in one plain line. |
| `tell.out` | Tell another program | Other programs | goes out | address, which news | Never names, phones or debts. |
| `bill.make` | Make a bill | Other programs | writes in the books | person, things or words, amount, last day | Always one press. It is not a BIR invoice: write that one in your booklet and type its number here. |
| `owed.remind` | Write a reminder | Other programs | changes a setting | person, bills, language | It writes. You send it from your phone. |
| `owed.give_up` | They will never pay | Other programs | writes in the books | person, bill, why | Always a press. |

### Jobs (3)

| When | What | How | If it did not run | Name in the code |
|---|---|---|---|---|
| When it comes | Take a sale from another program | Saved first, counted after. | “What came in” shows it, with Try again. | `message.take` |
| Day 1 | Bills for our customers | Makes them ready. You press once. | A bill can not be made twice. | `customer_bills` |
| Last evening | Count five things | The ones that moved most. It takes a minute. | It asks the next evening. | `ask_for_count` |

## Step 6: Make your own

Say a whole wish, try it, turn it on. Also for somebody else. The rules of this step are in [steps/step-6.md](steps/step-6.md).

### New tables (0)

None. This step only puts the other blocks together.

### Actions (0)

None. `page.make`, `routine.make`, `routine.try` and `routine.switch` come with step 2.

## Jobs of today that stay

| When | What | How | If it did not run | Name in the code |
|---|---|---|---|---|
| Each minute | Repair bank papers and chats that got stuck | Three small jobs that are there today. The third goes when its table `assistant_runs` goes. | The next minute does it. | `sweep_stale_apply_proposals_task, recover_completed_extraction_bridges_task, recover_stale_assistant_runs_task` |
| Each minute | Send news for other programs that got stuck | A delivery that has had no job for 5 minutes gets one again. | The next minute does it. | `queue_waiting_deliveries_task` |
| Each hour | Throw away old bank papers and chats | There today. Chats will be kept. Only the sentence of an evening still goes after 30 days. | Next hour. | `purge_expired, sweep_expired_threads_task` |

## Old tables that go (8)

Each step takes out the old way that it replaces. These tables belong to the assistant of today. They go one by one, when the step that replaces their work is merged. The exact list of that step says which.

- `assistant_approvals`
- `assistant_write_reviews`
- `assistant_write_receipts`
- `assistant_reconciliation_receipts`
- `assistant_ephemeral_refs`
- `assistant_memory_proposals`
- `assistant_runs`
- `assistant_memories`
