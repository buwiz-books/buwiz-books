# Step 1: One evening, in 15 pull requests

**Status:** exact list, not started. 0 of 15 pull requests are merged. Nothing is built before the owner says "start".

Written on December 24, 2026. The code was read at commit `68378e3` of `main`. A second reader checked 64 statements of the first version against the code. Five were wrong and twelve were too weak. The text below has the corrections. Nobody has run anything yet: see "Not checked".

"Exists" means: the file is there at this commit. "New" means: this step makes it. Evidence is written as path:line at this commit. Names come from [the one list](../spec.md#step-1-one-evening). The people and the amounts come from [the example](../example.md). They are invented. "The keeper" is the person who keeps the books for all three businesses.

Pictures: [One evening](https://claude.ai/artifact/X3EHHh972sUNwesND2LwHS) and [Actions](https://claude.ai/artifact/PLPA7w2TFRK1qS55xbZWm5). They are private pages, see [pictures.md](../pictures.md).

## What a person can do after step 1

1. At closing time the phone asks "How was today?". If the day stays open, it asks once more at 8 in the morning.
2. Jen says one sentence in Tagalog or English, or she fills boxes. One card comes back with 3,850 sold.
3. She presses Save. The journal gets four entries for the day, and one small entry for the box at home. One Undo takes everything back.
4. The Carwash and the Software close their day too, with the same boxes.
5. The keeper sees all three on one page: 13,050, only to look at. Nothing is ever saved without a press.

## It is ready when

- [ ] Jen closes the day in less than two minutes
- [ ] 40 evening sentences, five times each, and not one wrong amount
- [ ] After Undo every sum is as before
- [ ] Only invited people can come in
- [ ] Ice typed in the morning and said in the evening is one cost
- [ ] No old page can change a day that was saved
- [ ] Two phones can not save the same day

## The stop after step 1

Seven evenings when the shop is open, with a real shop owner and a real drawer. If the evening is used on five of the seven, step 2 starts. If not, the evening is changed, not the engine.

## The pull requests

Size counts code and tests together: S is up to about 300 lines, M up to about 900, L up to about 1,800. It is a guess.

| No. | Title | Size | Needs | What you can try after it | Merged as |
|---|---|---|---|---|---|
| 1 | Only invited people come in | M | nothing | Open the app in a private window: there is no "Create an account". Invite Jen: she comes in. | — |
| 2 | The app on your phone, in English and Tagalog | M | nothing | Put Books on your Home Screen, choose Tagalog, open it the next day: you are still signed in. | — |
| 3 | The journal is ready for cards | L | nothing | Nothing new to see. The old pages and reports are the same. | — |
| 4a | Lists of accounts for a business without VAT | S | nothing | Make a new business without VAT: its list has no VAT account, and one account for what the owner takes. | — |
| 4b | The door, with two actions: a shop and a cost | L | 3, 4a | Nothing new to see. The tests save "Ice 90" and count the entries. | — |
| 5 | Undo, and every sum is as before | M | 4b | Nothing new to see. The tests compare each report before and after Undo. | — |
| 6 | The first cards on the phone: shop, cost, Undo | L | 2, 5 | Make a practice business and a shop. Save "Ice 90", tap Save twice: one entry. Press Undo. | — |
| 7 | A copy each night that really comes back | M | nothing | Bring one copy back on another machine. It says "Same". | — |
| 8 | The sum, the first numbers and Close the day | L | 5 | Nothing new to see. The tests close the three evenings: 3,850, 4,200 and 5,000. | — |
| 9 | The page Today: close the day with boxes | L | 6, 8 | Close a day of each business with boxes. Fix the market to 1,400. Press Undo. Press "We were closed". | — |
| 10 | All my businesses, and one question at a time | M | 9 | See 13,050 and "Jen closed the Carinderia". Answer once what "ice" is. | — |
| 11 | What the AI may cost in one day | M | nothing | Set the most money for one day in the AI settings. | — |
| 12 | Cut the numbers, check the answer, 40 sentences | M | 8 | Nothing new to see. The 40 sentences run without any AI. | — |
| 13 | One sentence fills the card | L | 9, 10, 11, 12 | Type or say the evening in Tagalog. The card comes back with 3,850. Press Save. | — |
| 14 | The phone asks at closing time, and once at 8 | L | 2, 10 | Your phone rings at closing time. A tap opens Today. | — |

1, 2, 3, 4a, 7 and 11 can be built side by side. They need no answer from the owner, only "start". 2 is the first one that shows something new. 7 comes before real numbers go in. 11 comes before the AI reads a sentence. The number is the order of merging.

### Rules for all 15

- Each one can be merged alone. After it, main works and the old pages look the same.
- One door for every change: who is it, may they do this, is every blank filled, did it come before, is the month open, alone or ask first.
- The check, the work, the journal entry and the receipt are one database transaction. No mail, no push and no AI call happens inside it.
- Money is NUMERIC(20,8) in the database and Decimal in the code. The browser sends money as text. It never calculates.
- No country check in new code. A country rule is a line of data with a first day and a source.
- Every new table: `id UUID PRIMARY KEY`, filled by the app. `workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE`. `created_at TIMESTAMPTZ NOT NULL DEFAULT now()`. `UNIQUE (workspace_id, id)`. A link to another table of a business is a double key `(workspace_id, x_id) REFERENCES x (workspace_id, id) ON DELETE RESTRICT`. ENABLE and FORCE ROW LEVEL SECURITY. `CREATE POLICY tenant_isolation_<table> ON <table> FOR ALL TO app_runtime USING (workspace_id = current_workspace_id()) WITH CHECK (workspace_id = current_workspace_id())`. A user is `BIGINT REFERENCES users(id)`. Below, only the other columns are written.
- A table that must keep its rows takes the rights it does not need away from the app login, with its own REVOKE in the migration that makes it. Evidence: database/migrations/2026_12_05_000009_enable_strict_rls_and_app_runtime.rs:36-40, tests/rls_and_schema_audit.rs:34-93.
- A migration is a Rust file with `pub async fn migrate(tx: &mut Transaction<'_>)`. In SQL text the braces are written twice. The newest one today is 2027_02_01_000003. Ours are numbered by pull request. If 11 is merged before 8, the framework still runs the older number later.
- Every pull request runs `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test`. With front-end files also `npm run types:check`, `npm run check`, `npm run build` and `npm run test:frontend`.
- Pictures are 360 wide and desktop, light and dark, with a short recording. They come from the test browser, never from a personal browser. They show only the example.
- A new field on User, Workspace or FinancialAccount breaks every place that builds this type from a fixed list of columns. It compiles, and then it fails when it runs, also for an Option (laravel-rust-database 0.5.0, src/db/row.rs:22). So look for all those lists first, also in tests/.
- A `pub(crate)` function that nobody uses yet carries `#[cfg_attr(not(test), expect(dead_code, reason = "..."))]`. A `pub` function, or one that is used, must not carry it: then the lint fails.
- Every pull request says its verification impact, as .github/pull_request_template.md asks.

### Defaults in use

This list is planned on nine defaults that the owner has not confirmed: D-01 to D-08, and D-10. They are in [open-questions.md](../open-questions.md#defaults-in-use). A change there changes this list.

## 1. Only invited people come in

**Why.** After this step real numbers go into the app. Accounts and businesses are opened by invitation. The rule is a setting on the server and needs no code change later.

**Files**

| Path | State | What |
|---|---|---|
| src/config/services.rs | exists | New section SignUp. BOOKS_SIGN_UP may be missing. BOOKS_FOUNDERS is a list of addresses. It lives only on the server. |
| src/sign_up.rs | new | mode_for(environment, setting): missing means open in local and testing, invited everywhere else. An unknown word means invited. is_founder(email). may_open_account(email): open mode, a founder, or a living invitation for this address. |
| src/lib.rs | exists | Declare the module. |
| src/http/handlers/auth.rs | exists | register, request_otp and verify_otp ask may_open_account. The sentence is "Ask the owner of your business for an invitation." |
| src/http/handlers/workspaces.rs | exists | store: in invited mode only a founder opens a business. In open mode everybody can, because 46 old test files open one as a normal person. create gets mayCreate by the same rule. |
| src/http/middleware/handle_inertia_requests.rs | exists | Share sign_up_open. |
| resources/js/pages/Welcome.tsx, resources/js/pages/Auth/Login.tsx | exists | Hide "Create an account" when sign_up_open is false. |
| resources/js/pages/Workspaces/Create.tsx | exists | Without mayCreate: "You are in no business yet. Ask the owner for an invitation." |
| resources/js/types/books.ts | exists | The new shared field. |
| README.md | exists | Two rows for the settings. |
| tests/invited_only.rs | new | The tests below. |
| tests/invitations.rs | exists | One more test. |

**Migration.** None.

**Routes.** No new route.

**Tests**

- `a_stranger_gets_no_account`: four ways in, 0 rows in users.
- `an_invited_person_opens_an_account_and_joins`: Jen is invited as owner of the Carinderia: 1 user more, 1 member more.
- `an_old_or_taken_back_invitation_opens_nothing`: 422 two times, 0 new users.
- `only_a_founder_opens_a_business`: in invited mode the founder gets 201 three times, Jen gets 403, there are still 3 businesses. In open mode Jen gets 201.
- `a_live_server_is_invited_only_without_any_setting`: production and staging give invited, local and testing give open, a wrong word gives invited.

**Done when**

- All old tests for sign-in, invitations and passwords are green without a change.
- BOOKS_FOUNDERS is set on the server before the deploy. Without it nobody can open a new business. People with an account keep working.

**Evidence.** src/routes/web.rs:27-41, 47-66. src/http/handlers/auth.rs:195-227 (register), 282-304 (request_otp), 306-367 (verify_otp), 174-193 (where a person without a business lands). src/http/handlers/workspaces.rs:113-230 (store), 232-246 (create). src/http/handlers/invitations.rs:114 (7 days), 118 (one open per address). src/config/services.rs:9-17. resources/js/pages/Welcome.tsx:32-35. resources/js/pages/Auth/Login.tsx:393-396. resources/js/pages/Invitations/Show.tsx:151 (the invited way in stays).

## 2. The app on your phone, in English and Tagalog

**Why.** Jen will open this app every evening on her phone, not on a desktop. It needs an icon, her language, and a sign-in that stays. A phone gets a knock only from an app on the Home Screen (iPhone, from iOS 16.4). This is also the first thing you can see.

**Files**

| Path | State | What |
|---|---|---|
| lang/fil.json | new | One flat file. The English text is the key, Tagalog is the value. Server and pages read the same file. |
| resources/js/lib/texts.ts, resources/js/lib/texts.test.ts | new | t(text, values) and useTexts(). A missing text shows English. |
| src/http/middleware/set_language.rs | new | Language of the request: the person, else the browser, else English. |
| src/http/middleware/mod.rs, src/app.rs | exists | Add it to the web list. |
| src/http/middleware/handle_inertia_requests.rs | exists | Share locale and locale_chosen. |
| src/models/user.rs | exists | Field locale: Option<String>. |
| src/http/handlers/auth.rs | exists | locale in the three column lists that build a User. A code sign-in is remembered, with a tick that is on. After sign-in the page of the link opens. |
| src/http/handlers/language.rs | new | GET /account and PATCH /account/language. |
| src/http/handlers/mod.rs, src/routes/web.rs | exists | Module and routes. |
| resources/js/layouts/SimpleLayout.tsx | new | One column on a phone, two from 1024 px. No assistant. |
| resources/js/components/SimpleMenu.tsx, resources/js/components/SimpleMenu.test.tsx | new | Today, All my businesses, Language, This phone, For the bookkeeper, Sign out. A line shows only when its page exists. |
| resources/js/pages/Account/Show.tsx | new | Name and language. The first page in the new frame. |
| resources/js/components/assistant/AssistantLayout.tsx | exists | Not on pages in the new frame. |
| resources/js/components/AppSidebar.tsx | exists | One line: My account. |
| resources/js/pages/Auth/Login.tsx | exists | "Stay signed in on this phone" also for the code. |
| public/manifest.webmanifest, public/icons/icon-192.png, public/icons/icon-512.png, public/icons/apple-touch-icon.png | new | Name Buwiz Books, short name Books, start at /home, standalone. |
| public/sw.js, public/offline.html, resources/js/lib/serviceWorker.ts | new | The service worker keeps one page only: "No internet". It never keeps a page with amounts. |
| resources/js/components/AddToHomeScreen.tsx | new | Three steps for the iPhone. |
| resources/views/app.html | exists | Language of the page, manifest, icon. |
| README.md | exists | The folders public/ and lang/ go to the server with the program. |
| tests/language.rs, tests/home_screen.rs | new | The tests below. |
| tests/auth_and_workspaces.rs | exists | Three more tests. |
| tests/rbac_and_last_owner.rs, tests/phase4_inertia_settings_timezone_smoke.rs | exists | locale in the column list that builds a User (lines 14 and 311). |

**Migration.** `2027_02_02_000001_add_locale_to_users.rs`: `ALTER TABLE users ADD COLUMN locale TEXT NULL CHECK (locale ~ '^[a-z]{2,3}$')`. Empty means: not chosen yet. The app asks once, at the first opening.

**Routes.** GET /account. PATCH /account/language.

**Tests**

- `every_text_on_the_new_pages_has_tagalog`: 0 texts are missing in lang/fil.json.
- `a_person_picks_tagalog_and_it_stays`: the page has lang fil. Another person still has en.
- `an_unknown_language_is_refused`: xx gives 422, the field stays empty.
- `sign_in_with_a_code_still_builds_a_user`: all three column lists fit the User.
- `a_code_sign_in_is_remembered`: 3 hours later the person is still signed in.
- `without_the_tick_it_is_not_remembered`: 3 hours later the person signs in again.
- `a_guest_lands_on_the_page_of_the_link`: a link to another website is still refused.
- `the_menu_has_one_line_for_the_bookkeeper`: exactly 1 link to the old pages.
- `the_manifest_is_complete`, `the_service_worker_is_served_from_the_root`, `the_service_worker_keeps_one_page_only`: 1 stored page after 3 visits.

**Done when**

- The icon opens the app without the browser bar on one Android phone and one iPhone.
- Without internet the offline page comes.
- Old pages look the same, except one line in the side menu.

**Evidence.** resources/views/app.html:2 (fixed lang), 4-8 (no manifest). src/models/user.rs:6-19. src/http/handlers/auth.rs:318, 338, 358 (column lists), 363-366 (code sign-in), 229-234 (password sign-in remembers), 240-247 (redirect). src/http/middleware/handle_inertia_requests.rs:119-127. src/app.rs:34-38. resources/js/app.tsx:14-29. resources/js/components/assistant/AssistantLayout.tsx:14-23. README.md:199. public/ holds only favicon.ico. There is no lang/ folder.

## 3. The journal is ready for cards

**Why.** A card saves through the door. So the journal must know four things first: the day that counts for tax, which entries belong to the door, the proof of each save, and how to take an entry back and post it again.

**Files**

| Path | State | What |
|---|---|---|
| database/migrations/2027_02_03_000001_add_tax_day_and_keep_door_entries.rs | new | See below. |
| database/migrations/2027_02_03_000002_create_action_receipts_and_entry_sources.rs | new | See below. |
| src/accounting/journal.rs | exists | create_door_entry: takes one place (location) for each line, an optional tax_day and an optional replaces (the id of the entry that a fix took back). It writes all three while the entry is still a draft, with source 'system', and then posts at once, because after posting the database refuses a change. With replaces, the bank matches of the old entry move to the new one, with the function of an amendment. take_back_door_entry posts the exact opposite of an entry, with its lines as they are, also when an account is not active any more. It writes reverses_journal_id while the new entry is still a draft. link_take_back then sets only reversed_by_journal_id on the old entry, after the new one is posted. take_back_door_entry refuses an entry that is matched in a finished bank check, as an amendment does. is_door_entry. fetch_header_for_update answers for 'system': "This entry was saved with a card. Take it back there." |
| src/accounting/reports.rs | exists | tax_summary reads COALESCE(jh.tax_day, jh.entry_date) in its five queries. No other report changes. |
| src/actions/mod.rs, src/actions/books.rs | new | show(record, version, parts): compares each part with the entry that stands for it, by account, person, tax code, place, amount and day. The same means no entry. A part that changed is taken back in full: the old entry gets its exact opposite, and the two are linked. Then one new entry with all lines is posted. A part that goes back to nothing is only taken back. The new entry says which entry it replaces. A save after an Undo replaces nothing: it is a new entry. The activity log and the listeners hear of a fix as of an amendment, and of an Undo as of a reversal: announce_amendment, once for each entry that is taken back. A take-back has the entry date of the old entry. When a fix does not change the day of the record, the new entry gets the same entry date as the take-back (the date of the entry it replaces, or today when that month is closed), and keeps the tax day. Only a first save, a save after an Undo, or a real change of the record's day uses the day of the record (or today when that month is closed). For bank matching a fix is an amendment and an Undo is a reversal (BP-39): the same functions, the same refusals, and the bank code stays as it is. |
| src/actions/books_tests.rs | new | Tests inside the crate. Everything that needs create_door_entry stands here. |
| src/lib.rs | exists | pub mod actions. |
| src/http/handlers/transactions.rs | exists | show gets savedByCard. |
| resources/js/pages/Transactions/Show.tsx | exists | For such an entry: no Void, no Amend, one line "Saved with a card. Change it there." |
| tests/tax_summary.rs | exists | Three more tests, with entries made in plain SQL. |
| tests/door_entries.rs, tests/action_tables.rs | new | The tests below. They stand outside the crate, so they make a 'system' entry with plain SQL: first a draft with its lines, then posted. |

**Migration 1.** `ALTER TABLE journal_headers ADD COLUMN tax_day DATE`. No default, no fill of old rows. `CREATE INDEX idx_journal_headers_ws_tax_day ON journal_headers (workspace_id, (COALESCE(tax_day, entry_date)))`. Write two functions again. enforce_journal_header_immutability: tax_day never changes after posting. For a posted entry with source 'system' the only change is reversed_by_journal_id from empty to a value. enforce_journal_line_immutability: for a posted entry with source 'system' every UPDATE of a line is refused. Both raise with ERRCODE check_violation, as today. Start from the newest text of each function: the line function is in 2027_02_01_000045_keep_lines_in_their_entry.rs. It looks at the old and at the new entry of a line, and refuses a move when one of them is posted or void. Keep that. The balance function in the same file also looks at both entries. The links of journal_lines to the entry, account, person, tax code, department and place are double keys already.

**Migration 2**

- `action_receipts`: action TEXT NOT NULL. action_version INTEGER NOT NULL CHECK (> 0). effect TEXT NOT NULL CHECK (IN 'set','book','send'). repeat_key TEXT NOT NULL, 8 to 120 letters. request_hash TEXT NOT NULL, 64 hex letters. blanks JSONB NOT NULL. before JSONB. records JSONB NOT NULL DEFAULT '[]'. started_by TEXT NOT NULL DEFAULT 'person' CHECK (IN 'person','job'). actor_id BIGINT NOT NULL REFERENCES users(id) ON DELETE RESTRICT. why TEXT. undoes_receipt_id UUID, double key to action_receipts. CHECK ((action = 'undo') = (undoes_receipt_id IS NOT NULL)). UNIQUE (workspace_id, action, repeat_key). Unique index (workspace_id, undoes_receipt_id) WHERE it is not empty. Index (workspace_id, created_at DESC).
- `entry_sources`: journal_id UUID NOT NULL, double key to journal_headers. receipt_id UUID NOT NULL, double key to action_receipts. record_type TEXT NOT NULL. record_id UUID NOT NULL. version INTEGER NOT NULL CHECK (> 0). part TEXT NOT NULL. takes_back BOOLEAN NOT NULL DEFAULT false. UNIQUE (journal_id). Unique index (workspace_id, record_type, record_id, version, part) WHERE NOT takes_back: a version of a part has one new entry, next to its take-backs. The key to action_receipts is checked at the end of the save, because the receipt says how many entries there are.
- `REVOKE UPDATE, DELETE ON action_receipts, entry_sources FROM app_runtime`. Rows are only added. Without the right UPDATE, PostgreSQL also refuses SELECT ... FOR UPDATE and FOR SHARE on these two tables. So nobody locks a receipt row, see 5.

**Routes.** No new route.

**Tests**

- `tax_summary::an_entry_counts_in_the_quarter_of_its_tax_day`: 750 kept back on December 5, 2026, taken back on January 18, 2027 with tax_day December 5. October to December goes from 750 to 0. January to March stays 0.
- `tax_summary::an_entry_without_a_tax_day_counts_on_its_entry_date`: 397,100 stays in October to December.
- `tax_summary::a_posted_tax_day_never_changes`.
- `door_entries::void_amend_and_edit_are_refused`: three times 422, the cost account still shows 90.
- `door_entries::a_batch_change_leaves_the_door_entry_and_changes_the_others`.
- `door_entries::the_database_refuses_too`: plain SQL with the app login can not change it.
- `door_entries::a_bank_match_is_still_allowed`.
- `door_entries::the_entry_page_says_how_to_change_it`.
- `books_tests::a_changed_part_is_taken_back_and_posted_again`: 1,500, then 1,800: the second entry is 1,500 the other way, linked to the first. The third is 1,800. Then nothing: 1,800 the other way. The account ends at 0. A part that stays the same gets no entry.
- `books_tests::a_second_fix_stays_in_the_month_of_the_first`: 90 on December 5, December is closed. Fixed to 100 on January 18 and to 110 on February 3: January 18 has 20 more, February 3 nothing. The same when December is opened again before the second fix: December keeps its 90.
- `books_tests::a_changed_day_moves_the_new_entry_to_that_day`: from December 5 to December 7, while December is open: the new entry is on December 7.
- `books_tests::a_record_on_another_day_moves_its_entry`: 90 goes from January 17 to January 18. The old day ends at 0, the new day has 90.
- `books_tests::a_corrected_tax_without_a_tax_code_ends_at_nothing`: 120, then 100, then nothing. The tax summary shows 120, 100 and nothing.
- `books_tests::an_entry_on_an_inactive_account_is_still_taken_back`: the take-back is posted, a new entry is refused.
- `books_tests::after_a_month_is_opened_again_each_entry_is_taken_back_on_its_own_date`: 90 on December 5. December is closed, and the fix to 100 is written on January 18. December is opened again and the cost is taken back. The sum is 0, and each take-back is linked to one entry.
- `books_tests::a_bank_file_finds_the_corrected_cost`: 1,500 is corrected to 1,800. A row of 1,800 finds the new entry. A row of 1,500 finds nothing.
- `books_tests`, bank matching, each once by a person with an amendment and once by a card: `a_fix_of_a_matched_payment_is_an_amendment_for_the_bank_check` (the match goes to the new entry), `a_fix_of_an_open_payment_is_an_amendment_for_the_bank_check` (1,500 is fixed to 1,800: only the 1,800 is offered), `a_fix_in_a_closed_month_is_an_amendment_for_the_bank_check`, `an_undo_is_a_reversal_for_the_bank_check` (both lines can be matched), `an_undo_of_a_matched_payment_keeps_the_match`.
- `books_tests`, what an amendment may not do, a card may not do: `a_fix_that_no_amendment_may_do_writes_nothing` (a match in an open bank check fits no new line), `a_finished_bank_check_keeps_its_payments`. The same sentence, 0 new entries, the match stays.
- `books_tests::a_save_after_an_undo_is_a_new_entry_for_the_bank_check`: the old line and its take-back are both matched. After a new save both matches stay, and the new entry is offered once.
- `books_tests::a_correction_by_a_card_tells_what_one_by_a_person_tells`, `an_undo_tells_what_a_reversal_tells`, `a_fix_of_two_parts_tells_of_each_original`, `a_fix_that_fails_tells_nothing`: the same log rows and events, with the ids of the original, the reversal and the replacement.
- `books_tests::books_that_are_closed_until_today_take_nothing`: one clear sentence, 0 entries, 0 bridge rows.
- `books_tests::the_same_again_posts_nothing`: 0 entries.
- `books_tests::every_line_keeps_its_shop`: 90 on that shop, 0 after it is taken back.
- `books_tests::a_closed_month_writes_today_and_keeps_the_tax_day`: closed through December 31, 2026, today is January 18, 2027. The take-back and the new entry have entry_date January 18 and tax_day December 5.
- `books_tests::a_full_take_back_links_the_two_entries`: the new one says which entry it reverses, the old one says by which it is reversed, both are posted.
- `books_tests::a_part_that_fails_leaves_nothing`: 100 against 99: 0 entries, 0 bridge rows.
- `action_tables::the_app_login_can_not_change_or_delete_a_receipt`, `one_key_gives_one_receipt`, `the_app_login_can_not_change_or_delete_a_bridge_row`, `a_version_of_a_part_has_one_new_entry`, `one_receipt_is_taken_back_once`, `another_business_sees_nothing`.

**Done when**

- The old tests in tests/tax_summary.rs, tests/forms_contract.rs, tests/journal_engine.rs and tests/rls_and_schema_audit.rs are green without a change.
- Entry number, event and log line come from the old code. There is no second way to write an entry.
- show is pub(crate) and carries the mark for "not used yet". 4b takes it away. create_door_entry and take_back_door_entry are used by show, so they have no mark. is_door_entry is used here already, so it has no mark.

**Evidence.** src/accounting/journal.rs:409-508 (the one writer), 425 (month check), 1465-1506 (lines without a place), 1508-1549 (post), 1551-1568 (fetch_header_for_update), 1088-1242 (amend), 67-88 (inputs). src/accounting/reports.rs:1277, 1328-1329, 1429-1430, 1515-1516, 1543-1544, 1566-1567. database/migrations/2026_12_06_000001_phase2_ledger_amendments_and_analytical_edits.rs:37-168 (both functions). database/migrations/2026_12_12_000001_ledger_source_and_location_dimension.rs:7-8 ('system'), 15-16 (place on a line). database/migrations/2027_01_07_000002_allow_migration_journal_target_ownership.rs:241-262 (the source never changes).

## 4a. Lists of accounts for a business without VAT

**Why.** The three example businesses have no VAT. A business without VAT gets a list without the three VAT accounts, and every list gets an account for what the owner takes. This is small and stands alone, so the door in 4b is easier to read.

**Files**

| Path | State | What |
|---|---|---|
| src/accounting/coa.rs | exists | The two lists without VAT lose 12000, 21100 and 40300. The mappings input_vat and output_vat are left out at both places, 651-654 and 931-934, because apply_coa_preset stops when one still names an account that is missing (657-665). All lists get 30300 Owner's Draw and the mapping core:owner_draw. |
| src/accounting/accounts_service.rs | exists | expected_account_type_for_mapping learns owner_draw. |
| tests/accounts_presets_and_import.rs | exists | Four more tests. |

**Migration.** None. **Routes.** None.

**Tests**

- `a_business_without_vat_has_no_vat_accounts`, `a_vat_business_keeps_its_vat_accounts`, `changing_the_list_deletes_no_account`, `every_list_has_an_account_for_what_the_owner_takes`.

**Done when**

- A business of today keeps every account it has. Only a new business, or a change of the list, sees the new one.
- The four old test files that touch these accounts are green (see "Not checked").

**Evidence.** src/accounting/coa.rs:213-237, 250-261, 274-285, 322-357, 487-560 (the mappings), 568-605 (the list for each kind), 651-665, 931-960. src/accounting/accounts_service.rs:81-97. src/accounting/reports.rs:72 (owner_draw is known).

## 4b. The door, with two actions: a shop and a cost

**Why.** This is the one way in for every change. Two small actions prove it: shop.save makes a shop with its places of money, cost.save saves "Ice 90". Everything later uses the same door.

**The door, in its order.** 1. Who is it: the member and the role are held until the save ends. 2. May they: can_post_journals for a booking, the owner for a shop. 3. Does every blank have the right form. 4. Did it come before: first the key, then "the same cost again?". 5. Is the month open. A new cost in a closed month is refused. Undo and a fix may write it back today, so for them the door also looks at today: when today is closed too, the answer is refused: "The books are closed until this day. Ask the person who closed them." 6. A press of a person is the yes. A job may not book in step 1. Only after check 4 it looks up if a place, a person or an account still exists.

**Look first, then save.** The call has a field save, true or false. With false the door runs the checks and the sum, writes nothing, and answers ready with the lines and a seen_hash. With true the page sends seen_hash back. When the numbers changed in between, the door asks.

**Files**

| Path | State | What |
|---|---|---|
| database/migrations/2027_02_04_000001_create_shops_costs_and_money_lines.rs | new | See below. |
| src/actions/kinds.rs | new | Kinds of blanks: Money, Number, Day, Words, Shop, Person, Place, Choice, YesNo. One check for each. Record, the kind for a receipt or a question, comes with 5. |
| src/actions/mod.rs | made in 3 | The list as data: name, version, words, blanks, effect, who may. A match without a wildcard, so an action without its function does not compile. |
| src/actions/door.rs | new | The checks, then the work, then receipt and bridge, in one with_workspace_context. Answers: ready, done, already_done, already_taken_back, needs_blank, question, refused. All except done write nothing. |
| src/actions/receipts.rs | new | Find by key, compare the hash, write receipt and bridge. The hash is made from the checked values, so "1,500" and "1500" are the same. |
| src/actions/shop_save.rs | new | Makes the location, the places of money and the missing accounts, and finds them again by their mapping. |
| src/actions/cost_save.rs | new | Writes one row in costs and one in money_lines, and says one part for the journal: the cost against the place it was paid from. |
| src/actions/cost_words.rs | new | First the one open expense account with exactly the typed name, with or without "Expense". Then one small table: words to a mapping. Market and palengke: cost of the food. Helper, washer and sweldo: Helpers' Pay. Light and water: Utilities. Every other word: Operating Expenses. A step counts only when it gives exactly one open account. |
| src/accounting/accounts_service.rs | exists | expected_account_type_for_mapping learns helpers_pay, drawer_gap, customer_deposits and borrowed. A helper finds a mapping or makes account and mapping. |
| src/accounting/period_close.rs | exists | closed_through(workspace_id): gives the date back, so the door can ask. |
| src/lock_order.rs | exists | lock_action_key. A door writer takes level 0, the member row, this token, then the old levels. |
| src/models/day.rs | new | Row types Shop, Cost, MoneyLine and ShopPlace (id, account_id, name, account_kind, shop_id). The column shop_id is read only through ShopPlace. FinancialAccount and its column lists do not change, because seven places in src/ build it from a fixed list, two of them for the bank check page. |
| src/models/mod.rs | exists | Declare the module. |
| src/http/handlers/acts.rs | new | Reads the JSON, calls the door, answers with JSON. |
| src/http/handlers/mod.rs, src/routes/web.rs | exists | Module and one route. |
| tests/action_kinds.rs, tests/shop_setup.rs, tests/cost_save.rs, tests/act_twice.rs | new | The tests below. |

**Migration**

- `shops`: name TEXT NOT NULL. colour TEXT NOT NULL. dimension_id UUID NOT NULL, double key to dimensions. income_account_id UUID NOT NULL, double key to accounts. drawer_place_id, box_place_id and gcash_place_id UUID, double keys to financial_accounts. closes_at TIME NOT NULL. day_ends_at TIME NOT NULL DEFAULT '04:00'. open_days TEXT NOT NULL DEFAULT '1234567' CHECK (open_days <> '' AND open_days ~ '^1?2?3?4?5?6?7?$'), 1 is Monday. stays_in_drawer NUMERIC(20,8) NOT NULL DEFAULT 0 CHECK (>= 0). asks_user_id BIGINT REFERENCES users(id) ON DELETE SET NULL. closed_on DATE. updated_at. Unique index (workspace_id, lower(name)) WHERE closed_on IS NULL.
- `costs`: shop_id UUID NOT NULL, double key to shops. day DATE NOT NULL. person_id UUID, double key to parties. what TEXT NOT NULL, 1 to 120 letters. account_id UUID NOT NULL, double key to accounts. total NUMERIC(20,8) NOT NULL CHECK (> 0). currency VARCHAR(3) NOT NULL. state TEXT NOT NULL DEFAULT 'counted' CHECK (IN 'counted','replaced','taken_back'). came_from TEXT NOT NULL DEFAULT 'boxes'. rev INTEGER NOT NULL DEFAULT 1 CHECK (> 0). replaces_id UUID, double key to costs. created_by BIGINT. updated_at. Index (workspace_id, shop_id, day).
- `money_lines`: group_id UUID NOT NULL. day DATE NOT NULL. shop_id UUID NOT NULL, double key. place_id UUID NOT NULL, double key to financial_accounts. direction TEXT NOT NULL CHECK (IN 'in','out'). amount NUMERIC(20,8) NOT NULL CHECK (> 0). why TEXT NOT NULL CHECK (IN 'start','sale','cost','owner_took','owner_put','old_debt','deposit','borrowed','moved','gap'). person_id UUID, double key. cost_id UUID, double key. state and came_from as in costs. created_by BIGINT. updated_at. Indexes (workspace_id, place_id, day), (workspace_id, group_id), (workspace_id, cost_id).
- `financial_accounts`: ADD COLUMN shop_id UUID, double key to shops.
- `REVOKE DELETE ON shops, costs, money_lines FROM app_runtime`. A row is replaced or taken back, never erased.

**Routes.** POST /w/{slug}/act with action, version, repeat_key, save, seen_hash, blanks, answers. Every answer of the door is 200. No login 401, no right 403, a business that is being moved 409, a broken body 422.

**shop.save makes.** The drawer of the first shop is Cash on Hand (10100). The bank is Cash in Bank (10200) and is shared. One account can hold only one place of money (UNIQUE (workspace_id, account_id)), so each further shop gets its own drawer account with the next free number, named after the shop. Cash on Hand becomes the drawer of a shop only while nothing has moved in it: no money line of any shop, this shop included, and no first number. Otherwise the shop gets a drawer account of its own. A line that was taken back counts too: its entries stay in the history of the account. A shop that has its drawer keeps it, whatever moved there since. New places: Box at Home (kind cash), GCash (kind ewallet, account subtype e_wallet). New accounts: Helpers' Pay (expense), Drawer Short or Over (other expense). Customer Deposits (liability) comes only when it is first needed. A shop without a drawer, like the Software, has an empty drawer_place_id.

**When two names are the same.** This is the rule of the door: two names that look the same are the same name. An import keeps its own rule: the same letters in any letter case, without the spaces at the ends. The key of a name: unseen signs left out, NFC, runs of whitespace (the no-break spaces too) to one space, trimmed, lower case, the apostrophes and quotes U+2018 U+2019 U+201A U+201B U+2032 to `'` and U+201C U+201D U+201E U+2033 to `"`, the dashes U+2010 to U+2015 and U+2212 to `-`, and nothing else.

**cost.save blanks.** Shop, day, what, amount, paid from, who got it. The last one may stay empty. The rest waits for step 3, with the photo and the bank: for which month, not paid yet, the day it is due, the paper, the part for the home, tax kept back and its code. Each of them brings its own column then. A cost is not after today, and today is the day of its shop: before day_ends_at it is still the day before.

**Tests**

- `action_kinds::*`: one table for each kind. "1,500" and "1500" are the same money. "1,50" is refused.
- `shop_setup::a_new_shop_gets_places_and_accounts`, `saving_the_shop_twice_makes_no_second_account`, `only_the_owner_sets_up_a_shop` (403 for four roles), `a_wash_goes_to_sales_not_professional_fees` (40100, never 40200).
- `shop_setup::a_second_shop_gets_its_own_drawer`: two shops, two drawer accounts, one bank.
- `shop_setup::a_vat_business_is_told_to_wait`: when the income account has the label vatable, nothing is saved, and the sentence says why. No country is checked.
- `cost_save::ice_paid_from_the_drawer`: Operating Expenses 90 against Cash on Hand 90. 1 cost, 1 money line, 1 receipt, 1 bridge row.
- `cost_save::save_pressed_twice_gives_one_entry`: done, then already_done. 90, not 180.
- `cost_save::the_same_key_with_another_amount_is_refused`: 90, then 95. The answer shows the saved 90.
- `cost_save::the_same_cost_with_a_new_key_is_asked`: with yes there are 180.
- `cost_save::a_day_in_a_closed_month_is_refused`, `a_missing_blank_writes_nothing`: 0 rows each.
- `cost_save::a_bookkeeper_a_viewer_and_a_stranger_can_not_save`, `a_place_or_supplier_of_another_business_is_refused`: 0 rows each.
- `cost_save::a_look_writes_nothing`: save false gives ready and 0 rows.
- `cost_save::a_receipt_that_can_not_be_written_takes_the_entry_back_too`: 0 entries, 0 costs, 0 money lines.
- `act_twice::two_saves_at_the_same_moment_give_one_entry`: two real connections, one done, one already_done, 90.

**Done when**

- Rows are counted in every test: entries, costs, money lines, receipts, bridge.
- A person who loses the role between the card and Save is refused inside the transaction.
- The pull request fills in the part about two saves at once and repeats.
- The bank check page opens as before (tests/accounting_invariants.rs:207-212 stays green).
- The commits stand in this order: kinds, tables, door, shop.save, cost.save. So it can be read piece by piece.

**Evidence.** src/tenancy/mod.rs:38-117 (one transaction). src/models/workspace.rs:75-77, 157-172. src/lock_order.rs:1-25, 139-149. src/accounting/category_resolver.rs:12-55. src/accounting/accounts_service.rs:81-97, 150-157. src/accounting/reconciliation.rs:260-332, 411, 1343 and src/http/handlers/reconciliations.rs:431-436, 1498-1503 (the fixed lists of FinancialAccount). src/accounting/money.rs:115. src/accounting/reports.rs:182 (e_wallet counts as cash). database/migrations/2026_12_05_000005_create_core_supporting_tables.rs:49-62 (kind ewallet, one account for each place). database/migrations/2026_12_05_000004_create_accounts_and_categories_tables.rs:78-85 (mapping_type has no list of allowed words). src/assistant/draft_preview.rs:640-818 (the same style today). tests/support/external_database.rs:30-44.

## 5. Undo, and every sum is as before

**Why.** Undo is what makes one press safe. It never deletes. It takes back in full what still stands.

**Files**

| Path | State | What |
|---|---|---|
| src/actions/kinds.rs | made in 4b | The kind Record: a receipt or a question, named by its id. The kind looks only at the form. The action finds it, and only inside the business. |
| src/actions/undo.rs | new | One blank: receipt. The key is the id of that receipt, and any other key is a broken body (422). It checks that nothing newer changed the thing, asks when the month is closed, takes the entries back, sets the rows to taken_back and writes a receipt with undoes_receipt_id. It never locks the receipt row, because the app login has no right to change it. It takes the key token of the receipt, then the row of the cost (from 8 on of the shop day too), then the workspace row, so that the month stays as it is, and then it reads. The unique index on undoes_receipt_id is the last wall. |
| src/actions/mod.rs, src/actions/cost_save.rs, src/actions/receipts.rs | made in 3 and 4b | Each action says how it is taken back, or that it can not be, in its row of the list (taken_back). Undo matches it without a wildcard. A late repeat answers already_taken_back. A check function: every 'system' entry has one bridge row. Every receipt says in records how many entries it made, and the bridge has exactly that many. 0 is allowed, because a fix of only a name posts nothing. A receipt that names no number is a problem too. |
| src/console/mod.rs | exists | check_receipts once a night. The scheduler counts in UTC, so 19:00 UTC is 3 am in Manila. In this pull request it only writes a report line. From 10 on it also asks one question. |
| tests/support/report_snapshot.rs | new | Reads all reports into one value. A row with 0 is no row. |
| tests/support/undo.rs | new | Presses Undo, and checks after each one: the old lines and entries are the same, every entry and every receipt fits the bridge, and the same Undo again writes nothing. |
| tests/undo.rs, tests/undo_reports.rs | new | The tests below. |
| tests/act_twice.rs | made in 4b | One more test. |

**Migration.** None.

**Routes.** No new route. Undo goes through POST /w/{slug}/act.

**What can be undone, by whom, and what each case answers.** This table is the rule. `undo::every_row_of_the_table_gives_its_answer` walks every row. Whoever may book (owner, admin, accountant) can undo, also what somebody else saved. There is no time limit. Every answer except done writes nothing, and a look gives the same answer as a save.

| The receipt | The answer | What it says |
|---|---|---|
| The first save of a shop | refused | "A shop is not taken back. Change the shop instead." |
| A fix of a shop | refused | The same |
| A cost | done | One entry the other way, on the date of the old one. The cost and its money line are taken_back, and the cost gets the next rev. Both entries and all rows stay, and the place that paid stays used by that shop. |
| An Undo | refused | "An Undo is not taken back. Save it again instead." |
| Something newer changed the cost (another rev or state) | refused | "Something newer changed this cost. Take that back first." |
| Taken back already | already_done | The receipt of the first Undo |
| The month of the entry is closed | question closed_month | "The books are closed until 2027-01-18. Write this today, 2027-01-20? It still counts for tax on 2027-01-18." |
| The same, with the answer write_today | done | The entry is written today and keeps the tax day. |
| The books are closed until today | refused | "The books are closed until today. Open them first, or do this tomorrow." The answer write_today does not help. |
| The person may not book | 403 | |
| A receipt of another business | refused | "This receipt is not in this business." |
| A question and not a receipt | refused | The same |

**A finished bank check.** It does not stop the Undo of a payment that is not matched in it. A payment that is matched in it is refused with the sentence of the journal, until the check is opened again, as for every other entry (BP-39).

**Tests.** Start: 397,100 in the bank from sales of December 20, 2026. Rent 15,000 on January 5, 2027, paid from the bank.

- `profit_and_loss_is_the_same_after_undo`: January costs 0, 15,000, 0.
- `balance_sheet_is_the_same_after_undo`: we have 397,100, 382,100, 397,100.
- `trial_balance_ends_the_same_after_undo`: the bank ends at 397,100. The movements grow from 397,100 to 427,100, because both entries stay. The test says so.
- `general_ledger_ends_the_same_after_undo`: 3 lines, not 1.
- `cash_flow_is_the_same_after_undo`, `dashboard_is_the_same_after_undo`, `category_pages_are_the_same_after_undo`, `the_largest_cost_and_the_assistant_sums_are_the_same_after_undo`.
- `tax_summary_and_forms_are_the_same_after_undo`: the base for October to December stays 397,100. Tax that was kept back is tested in 3 (750 goes back to 0 in its own quarter), and again in step 3, when cost.save gets that blank.
- `a_closed_month_stays_as_it_is`: the rent is from December 5, 2026, December is closed, today is January 18, 2027. December costs stay 15,000, January shows -15,000. The new entry has tax_day December 5.
- `today_is_closed_too`: the books are closed until today. Undo is refused, 0 rows.
- `save_undo_and_save_again_gives_one_live_cost`: 90.
- `undo_pressed_twice_posts_one_entry`: 0, not -90. `a_late_repeat_after_undo_answers_already_taken_back`. `a_closed_month_asks_first`. `undo_works_after_a_finished_bank_check`: December is finished, and the rent of January is taken back. A rent that is matched in a finished check waits until it is opened again. `only_a_person_who_may_book_can_undo`.
- `the_check_finds_an_entry_without_a_receipt`: 0 problems, then 1. `a_receipt_without_an_entry_is_no_problem_when_it_says_so`: 0 problems.
- `act_twice::undo_and_a_late_save_at_the_same_moment`: the account always ends at 0. `two_undos_at_the_same_moment_post_one_entry`: done and already_done. `an_undo_waits_for_a_newer_change_of_the_cost_and_is_refused`. `an_undo_waits_for_the_closing_of_the_month_and_is_asked`.

**Done when**

- Each report test compares the whole report, not one sum.
- No amount in the journal is changed or deleted.

**Evidence.** src/accounting/journal.rs:807-808, 1111-1112, 1190-1196, 1719-1741. src/accounting/reports.rs:467, 646, 817, 917, 1132, 1277, 1626 (the reports), 528-529. src/accounting/ledger_read.rs:912-961. tests/statements_tie.rs:82-221. tests/journal_engine.rs:756. src/console/mod.rs:5-22.

## 6. The first cards on the phone: shop, cost, Undo

**Why.** Now the door gets a face. Three small cards are enough for all of step 1: a card to save, a question, a saved card with Undo.

**Files**

| Path | State | What |
|---|---|---|
| database/migrations/2027_02_06_000001_add_is_practice_to_workspaces.rs | new | See below. |
| resources/js/components/act/SaveCard.tsx, QuestionCard.tsx, SavedCard.tsx, Blank.tsx | new | All in resources/js/components/act. Only the few blanks of step 1, all in sight. One big Save. |
| resources/js/components/act/cards.test.tsx | new | Tests. |
| resources/js/lib/act.ts, resources/js/lib/act.test.ts, resources/js/types/act.ts | new | Makes the key on the phone before the first send. Keeps key and numbers until a clear answer comes. |
| resources/js/pages/Today/Show.tsx | new | Starts with one card: "Add a cost". It grows in 9 and 13. |
| resources/js/pages/Today/Shop.tsx | new | Name, closing time, open days, drawer, box, GCash, what stays for tomorrow, who closes. |
| src/http/handlers/today.rs, src/http/handlers/shops.rs | new | The two pages with their lists, each with its `show`. |
| src/http/handlers/mod.rs, src/routes/web.rs | exists | Module and two routes. |
| src/http/middleware/person_of_page.rs | new | Only the person that the page was made for gets an answer. |
| resources/js/lib/csrf.ts | exists | The header with that person. |
| src/models/workspace.rs, src/http/middleware/workspace.rs, src/http/middleware/handle_inertia_requests.rs, src/http/handlers/workspaces.rs | exists | is_practice, also in the three column lists that build a Workspace (src/http/middleware/workspace.rs:30, src/http/handlers/workspaces.rs:187, 710). It is written only when the business is made. |
| tests/rbac_and_last_owner.rs | exists | is_practice in the column list that builds a Workspace (lines 27-28). |
| src/webhooks/mod.rs, src/http/handlers/ai_connections.rs, src/http/handlers/invitations.rs | exists | A practice business can not make a key or an address for another program or an AI provider, and nobody is invited to it. The rule is `Workspace::assert_may_send`. |
| resources/js/pages/Workspaces/Settings.tsx, resources/js/components/settings/AiSettingsTab.tsx | exists | In a practice business the sentence stands in place of the button for an invitation and for an AI connection. The words about provider keys are left out. The card of the models says the same sentence. |
| resources/js/components/shared/AiNotice.tsx | exists | In a practice business every notice about missing AI says that sentence, with no link to the AI settings. |
| resources/js/pages/Workspaces/Create.tsx | exists | One tick: "Only for practice. Nothing goes out." |
| resources/js/layouts/AppLayout.tsx, resources/js/layouts/SimpleLayout.tsx | exists, made in 2 | One line: "Practice. Nothing goes out." |
| resources/js/pages/Transactions/Show.tsx | exists | The line from 3 gets the button Undo. |
| resources/js/lib/money.ts, resources/js/types/books.ts | exists | An option for no centavos. Types. |
| lang/fil.json | made in 2 | The new texts. |
| resources/js/lib/randomKey.ts, resources/js/lib/phoneStorage.ts | new | The key, also on plain http and for a typed entry. The storages of the tab and the phone, which never stop a card. |
| resources/js/lib/signOut.ts, resources/js/lib/mayKeep.ts | new | Sign out takes the cards off the phone. Whether this tab may keep a card. |
| resources/js/pages/Today/Today.test.tsx | new | The two pages with their cards. |
| resources/js/components/PracticeLine.tsx | new | The line that both layouts show. |
| resources/js/components/SimpleMenu.tsx, resources/js/components/LanguageButtons.tsx, src/http/handlers/language.rs | made in 2 | The line "Today". The language goes back to the page. |
| src/http/handlers/transactions.rs | exists | The entry page gets the ID of the receipt, for its Undo. |
| tests/act_page.rs, tests/practice_business.rs | new | The tests below. |
| tests/support/act_page.rs, tests/support/practice.rs | new | The checks that every test of the two files runs. |

**Migration.** `ALTER TABLE workspaces ADD COLUMN is_practice BOOLEAN NOT NULL DEFAULT FALSE`. Every business of today stays a real one.

"Nothing goes out" covers what a person can connect or send from inside the business: keys, connections to other programs (AI providers too) and invitations. The server's own services (its AI models, its sign-in mails) are not part of it.

**Routes.** GET /w/{slug}/today, which gives the day, the shops with their places and the people to a request for JSON. GET /w/{slug}/shop, which gives only the shops, the people who can close them and the first numbers to a request for JSON. Both give a list for a card only to a role that has the card (8).

**What a card does with an answer.** This table is the rule. `act.test: the table of the answers` walks every row, and after each one the same check runs: every request of one card has one key, nothing is saved that was not shown, the tab holds the key and the numbers until a receipt of that key is on the card, and the phone holds them exactly while the card is locked.

| After a press comes | The card shows | Key and numbers in the tab |
|---|---|---|
| ready (the press was only a look) | The lines, and "Is this right? Press again." | kept |
| done, already_done | The saved card, with the values of the receipt | dropped. The next card is empty and has a new key. |
| already_taken_back | The saved card, "Taken back" | dropped. The numbers stay in the boxes, with a new key. Those of an evening are kept under it at once. |
| refused with a receipt (saved before, with other values) | The saved card with what was saved, and the sentence of the door | the same |
| needs_blank | The sentence at each blank. For the lines of a list the answer has `lines` too: the position from 1 on, the blank of the line, and its sentence. The card shows that sentence at exactly that box, without the number of the line | kept |
| question another_one | The question. Yes looks again with the answer. No ends the card, because the person says that this cost is there already. In an evening No goes back to the boxes, because the cost is one line of it. | kept, with the answer. After No dropped, and an empty card has a new key. An evening is kept. |
| question closed_month | The question. Yes looks again with the answer, No goes back. | kept, with the answer |
| question look_again | The question and the new lines. Its Save saves these. | kept |
| refused | The sentence of the door | kept |
| No answer: lost, later than 30 seconds, 5xx, or not an answer of the door | "No answer yet. Save again.", and the card is locked. After a press that only looked: "No answer yet. Your numbers are kept. Press again.", and the card is open. Only "No answer yet. Try again." when nothing holds the card. | kept. A locked card also on the phone. |
| 401, or 403 with `X-CSRF-Error: token-mismatch` | "You are signed out. Your numbers are kept." and Sign in. Only "You are signed out." when neither the tab nor the phone holds the card. | kept |
| Every other 403, 409, 422 | The sentence of the server | kept |

**Where a card is kept.** This table is the rule.

| Where | What it holds | Until |
|---|---|---|
| The tab (sessionStorage: one tab, survives a reload) | The card that this tab shows, once it was typed on or pressed: key, blanks, answers, and whether it is locked. A card of the evening with nothing on it only for the boxes that stay on it | a receipt, "Leave it", "No" to "another one?", another shop, Sign out in this tab, or the tab is closed |
| The phone (localStorage: every tab) | Only a card whose save was sent and has no opening answer (a locked card): its key and exactly what was sent. It is written before the request leaves, and is read-only for everybody. | its opening answer, "Leave it", Sign out |

Decided: a typed card belongs to one tab, because two tabs that share it change it under each other. Price: the typed numbers of a tab that is closed are gone; only a save without an answer outlives its tab.

What follows from it:

| When | The card |
|---|---|
| Two tabs type | Each has its own card with its own key. A tab never shows or changes the open card of another tab. |
| A page opens | Shows a locked card of its kind from the phone, the oldest first. It can be the one of another tab: "Save again" sends the same request, which is safe. Else the card of this tab, else an empty one. |
| A locked card of another tab is shown | The card of this tab waits in the tab. The next card is found as when a page opens: another locked card first, then the card of this tab, then an empty one. When the locked card opens without a receipt, it goes on under its key, and lives in memory while the other one waits. |
| The page is loaded again during a save, or after it got no answer | Is locked, also when the phone could not be written, because the tab holds the lock too. |
| The tab can not be written | Lives in memory. The tab holds no older numbers of it. |
| The browser's "Duplicate tab" copies the card of the tab with its key (a known limit) | The two tabs share one key, and the door answers the second save with "saved before, with other values". |
| "Your numbers are kept" | Is said only when the tab or the phone holds the card. |

What a card does when something around it changes. Each row has its test in `act.test`, `cards.test` or `Today.test`.

| When | The card | Key and numbers |
|---|---|---|
| A shop is on the saved card, and the person goes on | Carries the ID of that shop, also after "saved before, with other values". A correction changes the shop and makes no second one. | the typed numbers stay after "other values", with a new key |
| The person takes another shop, or "New shop" | Is another card: the blanks of that shop, or empty ones. Nothing of the card before stays. | dropped, with a new key |
| The page opens, also from the history of the browser, is seen again, its window gets the focus, or the day of a shop ends | A page of cards does not trust what the history gives back: it asks its own address with a plain request for JSON for everything that it shows. Today: the day, the shops, their places and the people, also before the next card. Shops: the shops, the people and the first numbers. A failure, also without a session, keeps what is there. A card that is locked or has something typed on it is not replaced. An untouched card is always the card that a fresh page would show, and is made again from what arrives. A cost: with two shops "Which shop?" has nothing picked, and the only shop is picked with its drawer. A shop: the newest of its shop, or the first shop when there was none. | kept |
| It is after midnight, and the day of a shop has not ended | The day a card fills in is a day the door accepts: the shop day. Today takes the earliest "today" of the open shops, from the same `shop_today` as the door, and asks again when the day of any shop changes. A business without a shop has the day of its time zone. | as they were |
| The business has a new day | The page knows when its day ends: each answer carries the seconds until then. On Today and on Shops it is the day of the shops, by the table "When a page with the day of a shop asks again" in 8, and without a shop the day of the time zone of the business. The page sets one timer from the newest answer and asks again just after that moment, so a page on a screen that is always on has the new day. Every request for the newest values goes the same way, whatever started it: when it brings no day, the page asks again every 60 seconds until an answer sets the timer of the day. A page that asks by itself (seen again, focus, the timer) does nothing while its newest request has no answer yet; a button always sends its own. The page waits 5 seconds when it asks by itself or for the next cost ("Add a cost"), and then goes on with what it has. A press that needs the answer waits 30 seconds, as for a save: "Load again", "Shops", "Go on", and what Save, Undo and "Close the day" ask of the page. Each request says which of the two it is. `SavedDay.test: a press waits for an answer of the page that takes 8 seconds` Only an untouched card follows it: nobody typed or pressed on it, and it was not kept. Every other card stays on its own day, also after a reload or on a later day, and the door says what is wrong with that day. | kept |
| The card catches up with the business | An untouched card always. Every other card stays as it is, also its choices. Never right after an answer: the answer to a press is shown on exactly the card that was sent. | as on the card |
| The door shows a shop with another `updated_at` than the card was filled from | "This shop was changed. Load it again." and one button, no Save. | dropped when it is loaded again, with a new key |
| The card asks for the shops again ("Load again", "Shops") | Gets them with a plain request for JSON, which never leaves the page. Every failure, a redirect and an answer without a list say "No answer yet. Try again." A 401, or a 403 with `X-CSRF-Error: token-mismatch`, says "You are signed out." with Sign in, and "Your numbers are kept." only when the tab or the phone holds this card. The button is there again. | as they were |
| The blanks are replaced as a whole: a card brought back, the next card, another shop, load again | Ignores every answer that is still on its way, because it belongs to the card before. | of the new card |
| A person, a place or a shop is not offered any more | The choice stays on every card, also in a line of an evening and after a change of another blank, until the person takes another one or empties it. A blank that holds a value always has its field, also when nothing else is offered (who got it, paid from, which shop, stays in the drawer), the card shows the mark "—" (`GoneMark`: in a list, among chips, or over an empty text field, for a screen reader "Not offered any more"), and the door refuses it with its sentence. A field that was there because of its value stays for the life of the card when it is emptied (who got it). A mark is never the value of a field: a text field holds only what the person types, so the first letter takes the place of the choice, and Backspace empties it. `Boxes.test: the mark of a person who is not offered any more` | kept, with the choice |
| A blank changes | The tab holds what is on the card now, so a reload brings back the newest numbers. | written again, under the same key |
| The answer to a save is missing | Is locked: every blank, chip and choice is read-only, also after a reload. The same request again is offered: "No answer yet. Save again." | kept, with the lock, in the tab and on the phone |
| "Save again" got no answer that opens the card | Has one way out, "Leave this one". It asks "It may be saved. Look at the entries first. Leave it?" with "Leave it" and "Keep". "Leave it" starts an empty card. A card that was saved and is typed again meets the question "another one?" (a cost), or is refused for its name (a shop). | dropped when it is left, with a new key |
| A locked card gets an answer | Opens only after an answer that the door gives after it looked for the receipt. To the save: done, already_done, already_taken_back, refused, question. To the look after a reload: only the receipt, because a look does not wait for a save that is still on its way. It is the receipt of what stands, also when somebody else saved it, and the card then says what the door said. This holds for every action. `act.test: the receipt opens a locked card` Nothing else opens it: needs_blank, 401, 403, 409, 422, 5xx, no answer. | as in the table above |
| A request that the person started is on its way: a save, an Undo, the next card, a shop that is loaded again | Offers nothing else: the blanks, the chips and the other buttons are held back. During a save the blanks are read-only and not disabled, so the focus and the keyboard of the phone stay. The answer of an Undo always shows: "Taken back", or the sentence of the door on the saved card. An Undo without an answer holds the next card back until it has one. A clear no (401, 403, 409, 422) is an answer, also after a try without one: the next card is free, and the sentence stays. | as in the table above |
| The door asks for a blank, or asks a question | The focus goes to the first blank that is missing, or to the question. After "No" it goes to the button that comes back, such as Save, and after "Keep" to "Leave this one". | as in the table above |
| The page or a card reads something by itself: a load, a focus of the window, the timer, a kept card that looks | The focus stays where it is, and so do the keyboard and the place on the page. Only a press moves the focus (Save, Undo, Load again, Go on, Keep, Leave), to the result of that press, once, with the drawing of that result. When the numbers of the saved day come later, the focus is on its day already, and the numbers are said as a status. `SavedDay.test: only a press moves the focus` | as they were |
| The answer to a press comes while the person types in another card | The focus and what was typed stay in that field. `DayCard.test: a card that the person types on while another one gets its answer` | as they were |
| An Undo gets no answer, or the person is signed out | Says "No answer yet. Press Undo again.", or only "You are signed out." with Sign in. | nothing is kept for an Undo |
| An Undo is done, or was done before | "Taken back" stands in place of the button, also when the page does not load again after it. | nothing is kept for an Undo |
| The person signs out | Pressing Sign out takes this person's cards off the phone and the card of this tab, at once, and they are never put back. A second tap while a sign-out is running does nothing. Decided: the press itself takes the cards, whether or not the server then signs the person out. Reason: on a shared phone nothing may bring them back. Price: after a sign-out that fails, the person is still signed in without the kept cards; a locked one too; a cost that is typed again meets the door's "another one?" question. A session that ends by itself keeps both. | dropped. The cards of other people stay. |
| A card is pressed after a Sign out on this phone | A tab writes cards to the phone only if the server showed it this person after the last Sign out on this phone. Sign out writes the time of the press for this person, with no amount and no word. Each tab remembers, in memory only, when it asked for the last page on which the server showed this person as signed in. A page from the history of the browser and a part of a page do not count. A Sign out in the future, because the clock of the phone was set back, is ignored. `mayKeep` decides it, for the phone only. The card works as always, and its lock is in its tab. | in the tab. On the phone again after the server showed the person. |
| Somebody else is signed in by now, in another tab of the browser | A card is saved only by the person it was made for. Every request of a card (look, save, Undo) and every plain request for the newest values carries the ID of the person that the page was made for, in the header `X-Books-Person`. The server compares it with the person who is signed in before anything else, also before the business is looked up. Another person, or no header, gets 401: nothing is read and nothing is written. The card says "You are signed out." with Sign in, which opens the page of the person who is signed in. `require_person_of_page` decides it for the door and for the JSON of Today and Shops. Opening a page needs no header. | as for every 401. The cards of the other person stay theirs. |
| The person opens the menu | Has the line "Today" of the business of the page. On a page without a business it is the one that the line for the bookkeeper opens, and without a business there is no line. On Today it is marked as the current page. | as they were |
| The person picks a language on the page | Is there again after it. The form sends the path of the page, and the server opens only a path of this app, else /account. | as they were |
| The page is on plain http | The key comes from `crypto.getRandomValues`. | kept |
| The storage of the browser is full or blocked | Works as always. | only in memory, so a reload forgets them |
| An amount has more digits than the currency | Every digit that is not zero shows: 90.555, 0.001, 90.00. | kept |

- The shop of a shop card is what the card is about and no choice, so it is never emptied: the door says when it is closed.
- Without a connection nobody can start another card of the same kind before the first one has its answer, or is left.
- A press saves only what the door showed for exactly these blanks. The card looks by itself when the person stops typing, so one press is the rule and a fast thumb presses twice.
- A look without a press shows only what is ready or saved. A number that is half typed is no mistake yet.
- After a reload the card looks with the same key: a save that landed comes back as the saved card, and else a locked card stays locked.
- A second press on the way sends nothing.
- The key of an Undo is the ID of the receipt, so nothing is kept for it. A shop has no Undo.
- A place is offered for a shop only when `cost.save` takes it. `tests/support/act_page.rs` asks the door about every place each time a test opens the page.

**Tests**

- `act.test: no answer keeps the key and the numbers`: three requests, one key.
- `act.test: a reload before the answer sends the same key`. `act.test: a new key comes only after done`. `act.test: a double tap sends one request`.
- `cards.test: the server's amount is shown`: 90.00 from the receipt, also when the box says 95.
- `cards.test: a refused save keeps what was typed`.
- `act.test: a locked card sends the same request again`: every answer, and which of them opens the card.
- `act.test: a kept card keeps what is on the card now`. `act.test: a locked card can be left after a second try without an answer`.
- `language::only_a_path_of_this_app_is_opened_after_the_language`: a table of paths.
- `act_page::an_open_page_gets_the_day_the_shops_and_the_people`. `act_page::the_day_ends_at_midnight_in_the_zone_of_the_business`. `act_page::after_midnight_the_card_has_the_day_that_the_door_takes`.
- `act_page::the_page_opens_for_a_person_who_may_book`: a bookkeeper and a viewer see no Save.
- `act_page::only_open_places_of_this_business_are_offered`.
- `practice_business::no_key_and_no_address_for_other_programs`: 422 and 0 rows. `no_ai_connection_in_a_practice_business`: 422, for a new one and for a change. `nobody_is_invited_to_a_practice_business`: 422 and no mail. `practice_stays_practice`: the settings can not change it.

**Done when**

- The recording shows: Save without internet, internet on, Save again, one entry, Undo.
- The Carinderia, the Carwash and the Software can be set up as shops.
- Every button is at least 44 high and works with the keyboard.

**Evidence.** resources/js/components/ui/Combobox.tsx. resources/js/components/transactions/constants.tsx:5, 8. resources/js/lib/csrf.ts:10-16. resources/js/lib/money.ts:46, 164-185. resources/css/app.css:64-69, 98-111, 229-234, 285. src/http/handlers/workspaces.rs:184-187, 248-265. src/models/workspace.rs:117-132. src/http/middleware/workspace.rs:28-33. src/webhooks/mod.rs:236, 276. src/http/json.rs:53-60. tests/frontend_routes.rs:14-42. resources/js/components/assistant/Cards.test.tsx:1-40.

## 7. A copy each night that really comes back

**Why.** After this, real numbers go in. Each night a copy is made, and once a month one is brought back as a test. The job is backup in the one list, at 6 am. The cron of the server runs it, not the app.

**Files**

| Path | State | What |
|---|---|---|
| scripts/backup/backup.sh | new | One read-only transaction. pg_dump and the totals see the same moment. Roles are written without passwords. The file is locked with a public key (age) before it is stored. It stops at the first problem. |
| scripts/backup/totals.sql | new | Rows for each table, posted entries with debit and credit for each business, stored papers, row rules, triggers. No names. |
| scripts/backup/restore-check.sh | new | Opens the file on the other machine, makes a fresh database, restores, compares. "Same", or the lines that differ and exit code 1. Never into a database that exists. |
| scripts/backup/fetch.sh | new | The other machine fetches the file each morning and keeps 30 nights and the first of each month. A missing or old file ends with 1. |
| scripts/ci/install-backup-tools.sh | new | PostgreSQL 18 client and age for CI, like install-poppler.sh. |
| .github/workflows/ci.yml, scripts/ci/select-checks.sh, scripts/ci/test-select-checks.sh | exists | One step, one path, one case. |
| README.md | exists | A part "Copies": both cron lines, how to bring one back, where the two keys live. |
| tests/backup_restore.rs | new | Runs the real scripts on throw-away databases. |

**Migration.** None. **Routes.** None.

**Tests**

- `a_copy_comes_back_with_the_same_totals`: the four entries of the Carinderia, debit 6,390 and credit 6,390, before and after.
- `a_lost_entry_is_noticed`: 6,390 against 6,090.
- `the_copy_and_the_totals_are_from_the_same_moment`.
- `the_row_rules_come_back_too`: the Carinderia sees 0 rows of the Carwash.
- `a_login_that_sees_only_a_part_makes_no_copy`.

**Done when**

- Two nights in a row a copy is on the other machine.
- The owner has run restore-check.sh there once with a real copy, and it said "Same".
- With the kept APP_KEY the app starts on the restored database.

**Evidence.** README.md:110-231 (the guide by hand), 217-221 (cron). database/migrations/2026_12_05_000009_enable_strict_rls_and_app_runtime.rs:6-13 (roles live outside a database copy). .github/workflows/ci.yml:15-32 (PostgreSQL 18). scripts/ci/select-checks.sh:48-63. tests/support/external_database.rs:30-44. Papers are stored in the database, so one file holds everything.

## 8. The sum, the first numbers and Close the day

**Why.** Here the app learns the evening. The sum is pure code without a database, so each number can be tested alone. The first numbers say what is in each place on the first day. Then day.close saves a whole evening with one press.

**The sum**

- Drawer sales = drawer now, minus drawer in the morning, plus paid out of this drawer (also what the owner took), minus old debts paid into it, minus other money that came into it.
- Sales of GCash or a bank = the number that was said for this place, minus old debts paid there, minus other money that came in there. An old debt paid into a place without its own number is only an entry. It is not subtracted.
- Sold = drawer sales + the other places + not paid yet.
- A part below 0 is a question and never an entry.
- said_total is a second number, for example from the wash sheet. Equal: "It fits". A gap below 100 is shown and goes to Drawer Short or Over. A gap of 100 or more is one question before Save, as the owner picked (BP-15). The 100 is one constant in day_sum.rs. Without a second number the app never says that the drawer is right.
- A cost that was saved earlier that day counts in "paid out", but it makes no second entry.

**Files**

| Path | State | What |
|---|---|---|
| database/migrations/2027_02_08_000001_create_shop_days_and_sales.rs | new | See below. |
| src/actions/day_sum.rs | new | The sum, and the parts for the journal: sales, costs, owner, old_debts, other_in, to_box. It names roles such as "drawer", not account numbers. |
| src/actions/start_numbers.rs | new | First day, amount in each place, who owes you, what you owe. An empty line is "not known yet", never 0. An old bill is a row in costs with the account Owner's Capital and came_from 'start': it is owed, but it never counts as a cost. |
| src/actions/day_close.rs | new | Finds the morning number, the costs of the day and the open days before. Writes the rows. Copies the income account and its tax labels into the sale. With save true it first makes the row of the day (ON CONFLICT DO NOTHING), then locks it (FOR UPDATE), then reads the state again. If the day is saved already, it answers with the saved day. A look makes no row. |
| src/actions/cost_save.rs, src/actions/undo.rs | made in 4b and 5 | When a cost is paid from the drawer of a shop, both take the row of that shop day right after the key token, in the same way as day.close. If the day is saved, the answer is refused and nothing is written. cost.save says: "This day is saved. Fix the day to add this cost." Undo says: "This cost is counted in a saved day. Fix the day to change it." Both answers name the shop and the day for the button "Fix the day" (9). A cost from the bank, GCash or the box is saved as before, because it is not in the count of the drawer. |
| src/actions/mod.rs | made in 3 | Two more actions. |
| src/models/day.rs | made in 4b | ShopDay and Sale. |
| src/lock_order.rs | exists | The shop day row stands after the key token and before level 2. |
| tests/day_sum.rs, tests/start_numbers.rs, tests/day_close.rs | new | The tests below. |
| tests/act_twice.rs | made in 4b | One more test. |

**Migration**

- `shop_days`: shop_id UUID NOT NULL, double key. This key is its only tie to the business: no key to `workspaces`, so that making the row takes no lock there. day DATE NOT NULL. state TEXT NOT NULL DEFAULT 'open' CHECK (IN 'open','waiting','saved','rest'). start_amount, counted_amount, should_be, said_total, gap, stays_for_tomorrow NUMERIC(20,8). gap_answer TEXT. sure BOOLEAN NOT NULL DEFAULT TRUE. saved_by BIGINT. saved_at TIMESTAMPTZ. rev INTEGER NOT NULL DEFAULT 0. updated_at. UNIQUE (workspace_id, shop_id, day). CHECK (state <> 'saved' OR saved_at IS NOT NULL). "Waiting" is for a helper and is used from step 2.
- `sales`: shop_id UUID NOT NULL and shop_day_id UUID, double keys. till TEXT NOT NULL DEFAULT 'main'. kind TEXT NOT NULL CHECK (IN 'day_total','unpaid','old_debt'). state as in costs. day DATE NOT NULL. happened_at TIMESTAMPTZ. total NUMERIC(20,8) NOT NULL CHECK (>= 0). discount and tax_total NUMERIC(20,8) NOT NULL DEFAULT 0. currency VARCHAR(3) NOT NULL. person_id UUID, double key. inside_sale_id UUID, double key to sales. due_on DATE. paper_number TEXT. income_account_id UUID, double key. income_category TEXT. vat_class TEXT. sure BOOLEAN NOT NULL DEFAULT TRUE. came_from TEXT NOT NULL DEFAULT 'boxes'. rev INTEGER NOT NULL DEFAULT 1. replaces_id UUID, double key. created_by BIGINT. updated_at. CHECK (kind = 'day_total' OR person_id IS NOT NULL). CHECK (kind <> 'day_total' OR inside_sale_id IS NULL). Unique index (workspace_id, shop_id, day, till) WHERE kind = 'day_total' AND state = 'counted'. Index (workspace_id, person_id) WHERE state = 'counted'. Index (workspace_id, shop_day_id) WHERE shop_day_id IS NOT NULL.
- `costs`: ADD COLUMN shop_day_id. `money_lines`: ADD COLUMN shop_day_id and sale_id. All double keys. Both have the index (workspace_id, shop_day_id) WHERE shop_day_id IS NOT NULL, and `money_lines` also (workspace_id, person_id) WHERE person_id IS NOT NULL.
- `REVOKE DELETE ON shop_days, sales FROM app_runtime`.

**Routes.** No new route. start.numbers and day.close go through POST /w/{slug}/act.

**day.close blanks.** shop, day, drawer_start, drawer_now, paid_out [what, amount, person, from], wallet_in [place, amount], not_paid [person, amount], old_debts_paid [person, amount, place], i_took, money_in_no_sale [why, amount, person, place], said_total, stays_for_tomorrow. A new name is made as a person inside the same save.

**start.numbers blanks.** shop, first_day, places [place, amount], owed_to_us [person, amount], we_owe [person, what, amount], deposits [person, amount]. A person is an ID or a name. A line whose blanks are all empty is no line.

**The rules of the first numbers**

- A shop has its first numbers once. Another save is a change: it takes the old entry back in full and posts a new one. The same numbers again post nothing, show no lines and ask nothing, also in a closed month.
- An empty amount is "not known yet". It stays in the receipt, makes no row, no line and no person, and the card lists it. A 0 is a known amount of a place. For a person it is asked again, because nobody owes 0.
- A place has one first number in the whole business, also when it is 0. A place that two shops share stands with the first of them.
- All lines are one entry with the part "start", on the first day. Owner's Capital is what remains.
- The first day of a shop is the first day of its last saved first numbers.

**What start.numbers answers**

| The save | Books open | The first day, or the entry that is taken back, is in a closed month |
|---|---|---|
| The first one | done | refused, also with "write it today" |
| A change | done | asks "write this change today?", and yes writes it today with its own tax day. Refused when the books are closed until today |
| A day after today, or before the year 2000 | refused | refused |
| Anything after a day of the shop was saved | refused, by rule A | refused |
| Something moved in a place before the first day of its first number | refused, by rule C | refused |
| A new or a changed amount for an account that had a balance from elsewhere before the first day | refused, by rule G | refused |

An empty drawer_start takes the number that is known. An empty place is the drawer. stays_for_tomorrow is what stays in the drawer, and the rest goes to the box at home. Empty means that everything stays.

**The rules of the closing**

- The day of a shop ends at its day_ends_at. Before that time "today" is still the day before.
- The drawer began with what the last saved day before left in it, or else with its first number, and with what its costs moved since. When neither is known, the person writes it, and that is the first number of the drawer, by rule I.
- What was paid from the drawer earlier that day counts in the sum. It is not posted again.
- A debt belongs to a person. A person can pay on a day no more than they owe on that day and on every later day.
- An old debt from before is one sale of the kind "old_debt" on the first day of the shop, with an entry of its own. A shop without first numbers writes it on the day of the payment. When the first day is in the closed books, the entry is on the day that is closed, with the first day as its tax day. So it is never after its payment. The cards know only the debts that they wrote: the first numbers and the sales on credit.
- The gap is asked from 100 up. The answer is a few words and stays with the day. "Yes" to another question never answers it.
- A shop with a sales account for VAT is refused until sales with VAT are built.

**What a saved day locks**

| Rule | What comes | The answer |
|---|---|---|
| A. The first numbers are open only while no day of the shop is saved | a first save, a change of any line, or their Undo | "Days are saved with these numbers. Take the days back first, last one first." A wrong first number that is found later is corrected by taking the days back, or by a journal entry of the bookkeeper |
| B. A cost paid from a shop's drawer, and its Undo, is refused when that shop has a saved day on or after the cost's day that counted the drawer | a cost from the drawer on a saved day | "This day is saved. Fix the day to add this cost." The answer has `fix_day` with the shop and the day |
| B | its Undo | "This cost is counted in a saved day. Fix the day to change it." The same `fix_day` |
| B | such a cost, or its Undo, on an open day with a saved day after it | "A later day is saved. Take the days back first." |
| B | such a cost, or its Undo, when the shop had no drawer on those saved days, so they have no count of it | done |
| B | a cost from the box, GCash or the bank, or its Undo | done, as before |
| C. Nothing in a place before the day of its first number | a cost or a closing of any shop that writes in the place before that day | "This is before the first day of GCash, 2027-01-10." |
| C | a place without a first number | done, as before |
| C | a first number for a place where any shop wrote something earlier | "Ice 90 on 2027-01-05 in GCash is before this first day. Pick an earlier first day, or take that back first." It names the earliest one |
| C | the same, and the earliest one is on or before the date the books are closed until | "Ice 90 on 2026-12-20 in Cash on Hand is before this first day, and the books are closed until 2026-12-31. Open the books first, or take that back if it is a cost of its own." |
| D. One today for a shop | a closing, first numbers or a cost after the day of the shop, which ends at day_ends_at | "This day is after today." |
| E. The number of a place | the place is the drawer, or wallet_in has it | old debts and other money are taken off its number |
| E | any other place | such money is only its entry. A sale that was paid into it is added to Sold as the part "paid_into" |
| F. A shop holds a place when it has a money line there, or a first number that stands, also when that is 0 | a shop without a drawer needs one, and any shop holds Cash on Hand, also this shop itself | the shop gets a drawer account of its own. Cash on Hand becomes its drawer only while nothing has moved there: no money line of any shop and no first number. The price: such a shop has its earlier cash in Cash on Hand and its drawer in a second account |
| F | a shop that has its drawer is saved again | it keeps the drawer, whatever moved there since |
| F | another shop has a first number for a place that has its first number already | "GCash has its first number already, with The Carinderia. Leave it out here." |
| G. The first numbers are for accounts that the books have not used yet | a new or a changed amount for an account that had a balance before the first day that no card wrote: an import, a journal, or the transactions page | "Cash in Bank has 45,571.00 in the books already before 2027-01-18. Leave it out of the first numbers." |
| G | such a line is left out, is empty, or is 0 | done. The books keep the number that they have |
| G | a line that stands unchanged on the same first day, while another line is corrected or the same numbers are sent again | done. It is not asked about again |
| G | an entry that no card wrote and that was taken back, and the entry that takes it back, whatever their dates are | neither counts in that balance |
| G | an entry that no card wrote, dated on the first day or later | done. A first number is a count at the start of its day. The price: a balance that is imported with the date of the first day counts beside it |
| H. Money comes in only to cash, a wallet or a bank account | a credit card in the first numbers, in wallet_in, or as the place of a payment or of money_in_no_sale | "BPI Credit Card is a debt, not a place of money. Leave it out." |
| H | a cost that the credit card pays | done, as before |
| I. A morning that is typed by hand is the first number of the drawer | the first closing with a drawer, and no first number for it | the part "start" of that day: the amount against Owner's Capital. Rules C and F count from that day, and the Undo of the day takes it back |
| I | the same, and the account of the drawer had a balance before the day that no card wrote, or the morning is 0 | nothing is posted for the morning. It is the first number all the same |
| I | the drawer paid something before that day | refused, by rule C: that day is closed first, or the cost is taken back |

**Undo of a day and of the first numbers**

| What comes later | The answer |
|---|---|
| Undo of the day | done. All its entries are taken back, the day is open again, and a cost that was saved earlier that day stays. The receipt keeps the row of the day as it was |
| Undo of the day while a later day of the shop is saved | refused: the last day goes first |
| Undo of the day when somebody has paid a debt of that day, or a debt that it wrote down | refused: that payment goes first |
| Undo of a day that is on or before the date the books are closed until | refused: "The books are closed until 2026-12-31. Open them first, then take this day back." A day that is taken back must be closable again. The price: a wrong day in closed books waits until the bookkeeper opens them |
| Undo of an open day that wrote an old debt into a closed month | asks "write this today?", as for a cost |
| Undo of the first numbers when their first day is on or before that date | refused: "The books are closed until 2026-12-31. Open them first, then take the first numbers back." A first save for that day is refused there too |
| Undo of the first numbers | refused while any day of the shop is saved, or when somebody has paid one of these debts. It takes all of them back, also when the receipt was a change |

**Two people at the same moment**

| Who is first | The other one |
|---|---|
| A closing | a second closing is refused, with the receipt of the saved day |
| A closing | a cost from the drawer, or its Undo, is refused by rule B |
| A closing | a change of the first numbers: the change is refused, by rule A |
| A cost from the drawer, its Undo, or a change of the first numbers | the closing asks to look again |

**What day.close answers.** Every answer except done writes nothing. The first row that fits counts.

| What is there | The answer |
|---|---|
| The day is saved already | refused, with the receipt of the saved day |
| A cost of the evening has the words and the amount of a saved cost of that day | "Is this another one?" No: leave it out of the card |
| The day is in a closed month | refused |
| The day is after today, before the year 2000 or before the first day of the shop | refused |
| A shop with a drawer and no count | "Count the drawer." |
| A shop without a drawer and a number for a drawer | "Leave this empty." |
| A shop without a box, and less stays than was counted | "Leave this empty." |
| The costs of an open day took more from the drawer than was in it | refused, also with a typed morning number: "Close 2027-01-05 first. More was paid from the drawer that day than was in it." A morning is never below zero |
| The same, and that open day is in the closed books | refused: "On 2026-12-31 more was paid from the drawer than was in it, and the books are closed until 2026-12-31. Take that cost back, or open the books and close that day." |
| The morning number is not the known one | "Check the numbers", with the known one |
| Nobody knows the morning number, and it is empty | "Write what was in the drawer in the morning." |
| A person pays an old debt | the table below |
| A place would have sold less than 0, or more stays than was counted | "Check the numbers" |
| A later day is saved, and it did not begin with what stays. The shop has a box, and the amount that fits is not above the count | "Write 2,000 as what stays for tomorrow." |
| The same, without a box, or the amount that fits is above the count | "2027-01-16 is saved and began with 2,000. Check the count, or take 2027-01-16 back first." |
| A gap of 100 or more without an answer | "What happened?" |
| It writes in a place before the day of its first number | refused, by rule C |
| An old debt from before begins in a closed month | done, without a question. Its entry is on the day that is closed, and the card shows that date and the tax day |
| Anything else | done |

**An old debt that is paid**

| The person owes | "Did they owe this from before?" | What happens |
|---|---|---|
| anything, and the person is in "not paid" of the same evening too | not asked | refused, before any question: "Tess is in 'not paid' and in 'paid an old debt' today. What they bought and paid today is a normal sale. Write only what they still owe, or only what they paid of their old debt." In one evening a person is in "not paid" or in "paid an old debt", never in both |
| as much, or more | not asked | the debt is paid |
| something, but less | not asked | "Check the numbers": the rest is a sale of today |
| nothing | not answered | the question |
| nothing | yes, and the shop has a first day | the debt is written on the first day, and then it is paid |
| nothing | yes, and the shop has no first day | the debt is written on the day of the payment, and then it is paid |
| nothing | no, and the place is the drawer or has a number in wallet_in | it is a sale. The money is in the number of that place already |
| nothing | no, and the place has no number | it is a sale, and all of it is added to Sold |
| nothing that a card wrote, and an import or a journal has a balance of what people owe us | yes | the debt is written in full, as above. Which debts that balance holds cannot be known from a sum. Decided price: if it holds this debt already, the account of what people owe us and Owner's Capital are too high by it until the bookkeeper corrects it |

**Tests of the sum**

- `jens_evening_sold_3850`, `jens_evening_makes_four_entries`, `money_for_the_box_is_a_fifth_entry` (570), `the_carwash_sold_4200`, `software_sold_5000_without_a_drawer`.
- `an_old_debt_paid_into_the_bank_is_no_sale`: 29,400 comes in, sold stays 5,000.
- `a_cost_paid_from_the_box_is_not_added_back`: market 1,500 from the box, drawer 4,770. 4,770 - 2,700 + 890 + 780 + 260 - 150 = 3,850. Never 5,350.
- `ice_written_in_the_morning_counts_once`: the same ice: sold 3,850, evening costs 2,000. A second ice: sold 3,940.
- `a_gap_is_shown_and_sales_stay`: Carwash, January 16: 5,520 from the money, 5,570 on the sheet. Dr Cash on Hand 4,910, Dr GCash 610, Dr Drawer Short or Over 50, Cr Sales Revenue 5,570.
- `a_gap_of_100_asks_first`: 5,470 from the money, 5,570 on the sheet: one question before Save, 0 entries. After the answer: Dr Cash on Hand 4,860, Dr GCash 610, Dr Drawer Short or Over 100, Cr Sales Revenue 5,570.
- `a_drawer_that_can_not_be_is_a_question`: 100 in the drawer after 2,700 in the morning.
- `every_entry_balances_and_places_agree`.

**The card of the first numbers.** It stands on the shop page under the card of the shop, for the shop on that card, and for everyone who may book. Who may not change a shop sees one card for each shop. GET /shop gives for each open shop the save that stands, its blanks and the day of the shop. `FirstNumbers.test` walks the rows.

| When | The card |
|---|---|
| No first numbers | one box for each place that takes money and for the drawer, and the day of the shop as first day. Who owes the shop, what it owes and deposits open with a tap |
| First numbers stand | their numbers in the boxes. A number that is not known is an empty box |
| A place with a number is not offered any more | its box stays as "Not offered any more", and the door says what to do. Cleared, it is no line |
| A new shop | no card until the shop is saved. Then the card has the places that the save made |
| ready | the lines that are posted, and "Not known yet: GCash, Tess". Numbers that did not change show no lines |
| refused, needs_blank, a question | the numbers stay, with the sentence of the door |
| done, already_done | "First numbers", the shop and the first day, with Undo and "Change these numbers" |
| The Undo is done, or already_taken_back | "Taken back". "Change these numbers" has what was typed in the boxes again, under a new key and over nothing. When somebody else saved meanwhile, it is the next row |
| Somebody else saved or took back the first numbers since the card was filled | "These numbers were changed. Load them again." No Save: "Load again" fills the card with what stands |
| The shop gets a place of money, or loses one, while the card is in work | the numbers stay. A new place gets an empty box after the others, and "Not known yet" names it. An empty box of a place that is gone is no line. So it is after a reload too, and a locked card changes once it has its answer |
| The first numbers are saved, or their Undo is done | the page asks for the newest values, as after every card, and so it does when the owner taps another shop. The card that comes back shows what stands. What was typed and taken back stays only while its card is there |
| The owner taps another shop while an answer is on its way | the answer changes nothing on the card that comes back, and nothing that is kept of it. A save without an answer comes back locked |
| A page with a card for each shop | each ID on a card begins with its shop, so a label reaches the box of its own card |

Every answer that shows first numbers has `start_now`: the receipt of the save that stands, or null. The card compares it with the receipt that it was filled from, as a shop card does with `updated_at`. `the_page_and_the_door_name_the_first_numbers_that_stand`. `first_numbers_that_changed_after_the_look_are_shown_again`.

Decided: first numbers that somebody saved after the card was filled are not saved over. Reason: a save replaces all lines, so the old card would take theirs out. Price: the person types again.

Decided: a card has the receipt that its numbers came from, and never a newer one that the page names. Reason: a save over it would take out lines that the person never saw. Price: after an Undo and a save by somebody else, the typed numbers wait beside "Load again" and go with it.

**When a page with the day of a shop asks again.** Each answer carries the seconds until the first day of a shop that it shows is over, for everyone who looks. `act_page::a_page_asks_again_when_a_day_that_it_shows_ends` walks the rows on Shops, Today and the page of all businesses, which asks after an hour at the latest.

| Days end at | The clock in Manila | The day of each shop | Asks again after |
|---|---|---|---|
| no shop | January 18, 23:59:59 | none | 1 second |
| no shop | January 19, 00:00:00 | none | 24 hours |
| 04:00 | January 18, 23:59:59 | January 18 | 4 hours and 1 second |
| 04:00 | January 19, 00:00:00 | January 18 | 4 hours |
| 04:00 | January 19, 03:59:59 | January 18 | 1 second |
| 04:00 | January 19, 04:00:00 | January 19 | 24 hours |
| 04:00 | January 19, 04:00:01 | January 19 | 23 hours, 59 minutes and 59 seconds |
| 04:00 and 02:00 | January 19, 01:59:59 | January 18 and 18 | 1 second |
| 04:00 and 02:00 | January 19, 02:00:00 | January 18 and 19 | 2 hours |
| 04:00 and 02:00 | January 19, 03:59:59 | January 18 and 19 | 1 second |
| 04:00 and 02:00 | January 19, 04:00:00 | January 19 and 19 | 22 hours |

Decided: every page with the day of a shop takes its seconds from `day_of_the_cards`, which ends with the day of the shop and not at midnight. Reason: an untouched card else stays on a day that is over. Price: a page with more shops asks at the end of each of their days. An untouched card of the first numbers then has the new day as first day, and a card that somebody typed or pressed on keeps its day, as on Today.

Decided: a card that is gone takes no answer, and the page asks again when its shop is tapped. Reason: two cards of one shop would change each other. Price: one more request for each tap.

Decided: a list that only a card offers is empty for a role without that card: on Shops the first numbers with their shops and people for who may not book, and who can close a shop for who may not change one, and on Today the people for who may not book. Reason: the page data holds only what the person may use. Price: a person with a new role loads the page again. `act_page::the_page_opens_for_a_person_who_may_book` has the table of the roles.

Decided: an ID stands once on a page, and a card that a page can have twice puts what it is about before its IDs. Reason: a label reaches the first box with its ID. Price: longer IDs.

Decided: a card in work has a box for each place of money that the shop has now. Reason: a place without a box is not known, and nobody would see that. Price: an empty box that stays after the others.

Decided: an empty amount is sent as it is and is never a 0. Reason: a count of 0 is a first number, and "not known yet" is none. Price: a place without money needs a typed 0.

**Tests of the first numbers**

- `the_carinderia_starts_with_its_real_money`: places 67,990, owed to us 795, we owe 1,150, Owner's Capital 67,635.
- `the_carwash_starts_with_its_real_money`: 113,920, 980, 4,395, 110,505.
- `a_deposit_is_not_ours_yet`: with a deposit of 1,000: Customer Deposits 1,000, Owner's Capital 66,635.
- `an_empty_line_is_not_zero`. `old_debts_are_not_sales_and_old_bills_are_not_costs`: the profit report and the tax summary show 0.
- `changing_a_start_number_takes_back_and_posts_again`: box 5,830 to 5,900: the old entry is taken back and one new entry is posted.
- `undo_of_the_start_waits_for_saved_days`.

**Tests of the closing**

- `jen_closes_her_day`: five entries, one receipt. Drawer 2,700, box 6,400, GCash 14,669, owed to us 905. The 300 is not a cost.
- `one_undo_takes_the_whole_day_back`. `the_carwash_and_software_close_too`: box 14,650, GCash 16,890, owed to us 1,030; Software GCash 27,540.
- `a_day_has_one_total`. `an_unpaid_plate_is_inside_the_total`: 3,850, not 4,110. `ice_said_again_is_asked_once`: cost 90, or 180.
- `a_day_in_the_closed_books_is_not_taken_back`: 1,500 stays on December 30 and 2,700 on December 31, and the books are closed until December 31. The Undo of December 31 is refused, 0 rows. January 1 begins with 2,700. After the books are opened the days are taken back, and December 31 is closed again.
- `a_person_can_not_pay_more_than_owed`: Tess owes 350 and pays 400: a question.
- `a_person_is_in_one_list_of_an_evening`: Tess is in "not paid" and in "paid an old debt": refused, 0 rows. Only her 350 in "paid an old debt": done, and the 50 that she bought and paid is in Sold.
- `a_debt_we_did_not_know`: the first numbers are empty and Tess pays 150. One question: "Did Tess owe this from before?" Yes: 150 is owed from the first day of the books, against Owner's Capital, and then it is paid. Sold stays 3,850. No: the 150 stays in the sales of today, sold is 4,000.
- `ice_after_the_closing_is_refused`: 0 new rows, drawer and sold as before.
- `undo_of_the_morning_ice_waits_for_the_day`: 0 new rows.
- `a_day_without_a_count_locks_nothing_in_the_drawer`: a shop without a drawer pays Ice 90 from Cash on Hand on January 5, or puts 500 there each evening, and closes January 5 to 10. Then it gets a drawer account of its own, and Cash on Hand keeps its money. The ice is taken back, and January 11 is closed with a typed morning.
- `a_line_before_the_first_number_says_what_can_be_done`: open and closed books, for a closing and for the first numbers.
- `act_twice::ice_and_closing_at_the_same_moment`: two real connections. The ice is inside the sum, or it is refused. It is never outside a saved day.
- `yesterday_missing_is_said_first`. `the_shop_day_ends_at_four`: closed at 00:40 on January 19 is the day of January 18.
- `a_wrong_amount_leaves_nothing_behind`: 0 rows in all tables.
- `the_tax_labels_are_copied_into_the_sale`: Carwash: sales_of_goods_and_services, non_vat. 3% of 4,200 is 126. It is not booked in step 1.
- `two_phones_close_at_the_same_time`: also when the day has no row yet: one is saved, the other sees the saved day.

**Done when**

- The three evenings are saved with the numbers of [the example](../example.md#the-three-evenings-entry-by-entry), to the centavo, and one Undo brings every sum back.
- No f64 is used.
- The commits stand in this order: sum, tables, start.numbers, day.close.

**Evidence.** src/accounting/journal.rs:67-75, 409-508, 1379-1391 (a transfer takes only two lines, so these entries have the kind "journal"). src/accounting/reports.rs:18-27 (today in the zone of the business), 1312-1335 (today's report reads the label of the account). src/accounting/coa.rs:322-333, 487-543. src/http/handlers/reference.rs:198-211 (a new person and its lock). src/lock_order.rs:3-25. database/migrations/2026_12_05_000005_create_core_supporting_tables.rs:49-62.

## 9. The page Today: close the day with boxes

**Why.** This is the page Jen opens each evening. First with boxes, because boxes must always work, also when the AI is away.

**Files**

| Path | State | What |
|---|---|---|
| src/actions/day_fix.rs | new | Takes only what changes, reads the rest from the saved rows, runs the same sum, takes back what changed and posts it again. Old rows become replaced. |
| src/actions/day_rest.rs | new | "We were closed": once, or this weekday every week. missing_days(shop, from, to) for 14. |
| src/actions/day_show.rs | new | One day in simple numbers. It only reads. |
| src/actions/mod.rs, src/http/handlers/today.rs | made in 3 and 6 | Three more actions. The shops this person may close, the state of the day, the names for the boxes. |
| src/actions/cost_save.rs, src/actions/undo.rs | made in 4b and 5 | The two sentences about a saved day now have the button "Fix the day". |
| src/http/handlers/auth.rs, src/http/handlers/invitations.rs | exists | /home and an accepted invitation open Today when the business has a shop. Without a shop it is as today. |
| resources/js/pages/Today/Show.tsx, resources/js/pages/Today/Shop.tsx | made in 6 | The evening. The second half of the shop page: the amounts of the first day. |
| resources/js/components/evening/Boxes.tsx, DayCard.tsx, SavedDay.tsx, RestCard.tsx | new | All in resources/js/components/evening. Boxes, the card with the sum, the saved day, "We were closed". |
| resources/js/lib/act.ts, resources/js/types/act.ts, resources/js/components/act/QuestionCard.tsx, SaveCard.tsx | made in 6 | Lists of lines, the questions of a closing, and an action that only shows. |
| src/http/middleware/handle_inertia_requests.rs, resources/js/types/books.ts | exists | has_shop for each business, for the sidebar. |
| resources/js/components/evening/FixCard.tsx, fixOf.ts | new | "Fix the day": the boxes with the saved numbers, and what of them goes to the door. |
| resources/js/components/evening/FirstNumbers.tsx | new | The card of the first numbers on the shop page, by the table in 8. |
| resources/js/components/evening/Boxes.test.tsx, DayCard.test.tsx, SavedDay.test.tsx, FixCard.test.tsx, FirstNumbers.test.tsx, walk.test.tsx | new | Tests. |
| resources/js/components/AppSidebar.tsx | exists | One line Today, only when there is a shop. |
| src/actions/paper_rules.rs | new | A small list: country, rule, the currency of its amount, first day, source. The page shows a line only when the country of the business has one and its books are in that currency. Step 1 converts nothing. The country is a value in the list, never an if in the code. The first line is the amount from which a sale in the Philippines needs its own invoice. |
| lang/fil.json | made in 2 | The new texts. |
| tests/today_page.rs, tests/day_fix_and_rest.rs | new | The tests below. |

**Migration.** None.

**Routes.** GET /w/{slug}/today takes shop and day. No other route.

**What day.fix takes**

shop, day, and only what changes. An empty blank stays as it was saved.

| Blank | What it means |
|---|---|
| drawer_now, i_took, said_total, stays_for_tomorrow | the new number |
| sale_after, is_inside | a sale for the drawer that came after the count. Inside the total already: nothing changes. Not inside: it is added to the drawer, to what stays and to the total that was said. Not together with a new number for these |
| wallet_in | the new number of a place. The other places stay |
| paid_out, not_paid, old_debts_paid, money_in_no_sale | with `line`, the ID that day.show gives: only the filled blanks change, and the amount 0 takes the line out. Without `line`: a new line |

The morning number is not in it. A wrong morning takes the days back, by rules A and I of 8.

**What day.fix answers.** Every answer except done writes nothing. The first row that fits counts.

| What is there | The answer |
|---|---|
| The day is not saved | refused: "This day is not saved yet, so there is nothing to fix." |
| A new cost has the words and the amount of a saved cost of that day | "Is this another one?" |
| The day changes while its card is made | refused: "Someone is changing this day. Load it again." |
| A line that the saved day does not have any more | refused: "This line is not in the saved day any more. Look at the day again." |
| A cost that the drawer paid before the closing gets another place | refused: take it out here, and save it again from the other place |
| What a closing refuses or asks about the evening | the same answer. A gap and an old debt that did not change are not asked again |
| The fix names a place or an account that the day does not have yet, and it is not active | refused, with its name, at the look already: "Cash in Bank is not active. Activate it first, or choose another place." |
| An old debt that was paid gets another amount, and this day wrote the debt from before | done. The debt from before gets the new amount too, without a question. What the person owes from other days stays as it is |
| The same, and this day wrote no debt from before | as in a closing: compared with what the person owes. When they paid all of it already, the answer is "Romy owes 150 and can not pay 200. The rest is a sale of today." |
| Rule 2. Nothing is different | refused, without any question and also in closed books: "Nothing is different. The day stays as it is saved." with the receipt of the day |
| Rule 1, which is rule B of 8 for a fix. The change moves the drawer of the shop: its lines paid from or into the drawer, its count and what stays do not add up to zero. And a later day that counted the drawer is saved. Also on a day that did not count it, such as ice from the drawer | refused: "This changes what stays in the drawer, and later days are saved. Take the later days back first, the last one first: 2027-01-19." When one of them is in the closed books: "Open them first, then take the later days back" |
| Rule 1. Anything else changes, and later days are saved | done |
| A person would have paid more than they owe on a later day | refused: that payment goes first |
| Rule 4. The entries that change are in closed books | "Write this today?" Yes: the take-back and the new entry are dated today, with the day as their tax day |
| Anything else | done. Rule 3: one receipt. The card shows the day as it was and as it will be, and the entries that are taken back and posted. Only the parts that change are posted again |

**What a saved day holds stays valid.** For a fix and for the Undo of a fix.

| What is not active any more, or has changed | The answer |
|---|---|
| A person, a place or an account that any row of the saved day has already: a cost of the closing or from before it, not paid, an old debt that was paid, money in that is no sale, what the owner took, the sales, what went to the box, the gap, a debt from before, a typed morning | done, for a fix of that row. Its person and its place stay valid for a second line too. One list in the code names every kind of row. A cost keeps its account while its words stay |
| The account of a line that the fix adds, when the day holds another account of the same name or kind that is not active any more | the account that cost.save gives the same words today, or that a closing gives the same line. An account that is not active is only for a line that stands |
| The mapping of an account, such as what people owe us, points at another one by now | a line that stands, also a changed one: the account the day had. A line the fix adds: the account of today, as in a closing |
| Two lines of one person with the same amount, such as a deposit of 200 and 200 borrowed | each keeps its own account. A line is found by its own row: the receipt of the day names the account of each row |
| A day whose receipt does not name these accounts yet | a fix takes the accounts of today |
| A place or an account that only the fix names, also when only the first numbers of the shop name it | refused, with its name |
| A place that holds another currency by now | refused, with its name |

**The card is true.** What the save checks, the look checks too: the accounts, the places, the first days, the later days and the bank matches. So a look that says "ready" is followed by a save that is done, when nothing changed in between.

| What the save posts | What the card shows |
|---|---|
| A line | the name of its account, its side, its amount, its day and its tax day |
| Two lines for two accounts that the save makes, such as a deposit of 200 and 500 borrowed, also from one person | two lines, each under its own name |
| A part of the day that the fix does not name, except the sales, which follow every change | nothing. Each of its accounts holds what it held before |

**What a fix writes.** The rows of the evening become replaced, and the new ones point to them. A cost with a receipt of its own, and the row of the day, stay one row with the next version. A debt from before that did not change keeps its row.

**Undo of a fix**

| What is there | The answer |
|---|---|
| The fix is the newest change of its day | done. The rows, the numbers and the entries of the day before the fix count again, in a new version of the day |
| An entry that comes back | it has the words of the entry it was, such as "The day of The Carinderia". "The fix of …" is only the title of the card |
| The Undo button on the page of an entry | it takes the receipt that stands for the entry now: the newest fix, or else the closing, and never the receipt of an Undo. An entry that is taken back, or takes another one back, has no button. Neither has a cost that an older fix changed, while a newer fix stands |
| A part that the fix changed, added or took out | every entry of the Undo is on the day on which the fix wrote that part, with the day of the shop as its tax day |
| A newer fix is there. The Undo of a closing that a fix changed is refused in the same way | refused: "Something newer changed this day. Take that back first." |
| An old cost that a fix changed | refused: "Something newer changed this cost. Take that back first." After the Undo of the fix it can be taken back again |
| It moves the drawer, and a later day that counted the drawer is saved | refused, as in rule 1 |
| A money line that comes back is before the first day of its place, by rule C of 8 | refused: "This is before the first day of GCash, 2027-01-20. Fix the day instead, or change the first numbers of GCash to 2027-01-18 or earlier." |
| A place, an account or a person of the day before the fix is not active any more | done |
| The entries of the fix are in closed books | "Write this today?" The day stays saved, so it is not refused like the Undo of a closing. A fix that was written in the open month is taken back there without a question, with the same tax day |

**What day.rest answers** (shop, day, how_often: once or every_week)

| What is there | The answer |
|---|---|
| every_week, from somebody who is not the owner | 403, at the look already, with the words that shop.save answers. once is for everyone who may book |
| The day is saved | refused: "2027-01-18 is saved, so it is not a rest day." with the receipt of the day |
| Rule 5. Money of the shop on that day | refused, and it names it: "Ice 90 is saved for 2027-01-18, so it is not a rest day." A first number is a count, and not money of the day |
| The day is after today, before the year 2000 or before the first day of the shop | refused |
| every_week on the only open weekday of the shop | refused: "A shop is open on at least one day of the week." |
| It is a rest day already, and nothing else changes | refused: "2027-01-18 is a rest day already." |
| once | done. The day is a rest day. 0 entries, also in closed books |
| every_week | done. The same, and the weekday leaves the open days of the shop. The price: earlier days of that weekday are not missing any more either. The owner puts the weekday back with the open days in shop.save |
| Its Undo | refused. A closing wins over a rest day, and a cost makes it an open day again |

missing_days(shop, from, to) gives the days on which the shop is open and that are neither saved nor a rest day. It never gives a day before the first day of the shop. The closing uses it for the open days before.

**What day.show answers** (shop, day). Rule 6: it only reads, also with save true. Every member may ask, also a viewer.

| The day | The answer |
|---|---|
| saved | sold, paid out, what each place got, debts, the drawer, what stays, the gap, the ID of each line for day.fix, and as `drawer_id` the drawer that the day counted, or null. Costs of other places are in other_costs |
| open | the costs so far. No number of the drawer and nothing that it should have, so that the person counts first |
| a rest day, or a weekday on which the shop is closed and that has no cost | "rest" |

One answer is one version of the day. The row of the day is read before the rest and again after it, and when it changed, everything is read again.

| What happens while the day is read | The answer |
|---|---|
| A fix, a closing or an Undo is saved | the day as it is after it. A day that was taken back is an open day |
| The day changes three times in a row | refused: "Someone is changing this day. Load it again." |

No answer names a profit.

**Two people at the same moment**

| Who is first | The other one |
|---|---|
| A fix | a second fix is asked to look again, and then both count |
| A fix | an Undo of the closing is refused: something newer changed the day |
| An Undo of the closing | a fix is refused: the day is not saved |
| A cost, or a closing | a rest day is refused |
| A rest day | a cost is saved, and makes it an open day again |

All of them take the row of the shop day first, and then the row of the shop, as in 8. A cost from any place takes the row of its day from now on, so that a rest day sees it.

**What the page says after Save.** "Saved at 8:41 pm." Sold 3,850. Undo. "Leave 2,700 in the drawer. Put 570 in the box at home." "One invoice for all small sales of today: 3,850."

**What the page Today gets.** GET /today takes `shop` and `day`. It gives `canClose`, for each shop whether it has a drawer and a box, for each place whether a closing takes a number for it and whether it is a wallet, and the evening:

| What is there | The evening of the page |
|---|---|
| One open shop | that shop, and the day it has now by the clock of the door |
| More shops | none until the address names the shop: the page shows the names of the shops |
| `day` in the address | that day |
| A shop that is closed or of another business | none |
| A shop or a day in the address that the door would not take: not a shop or not a day, after the day of the shop, before the year 2000, before the first day of the shop | none, as for an unknown shop, with status 200 and the rest of the page. Nothing is asked of the door. `an_address_that_the_door_does_not_take_has_no_evening` |
| state | what `day.show` says: open, saved or rest. No number of the drawer. When `day.show` refuses, for example "Someone is changing this day. Load it again.", the state is unknown, without a receipt and an amount. `a_day_that_the_door_does_not_show_is_unknown` |
| why | the sentence of the door, only with the state unknown |
| one_invoice | the total of a saved day, when the rule of the country of the business asks for one invoice. Else nothing |
| receipt_id | the save that the state and the amount belong to. Only of a saved day |
| shop_today | the day the shop has now by the clock of the door, also when the address names another day |
| people | none for a role without a card. Else each active person. Two whose names are the same for the door also have what tells them apart: the type and the contact of the list of people, and the day on which each was added |

Every request of an open page for its newest values names the shop and the day on the card, and the answer is about exactly that day. What the page knows of a day is only what the handler or `day.show` said about that day.

**What the evening card shows.** The closing is a card like the others, so every row of the tables in 6 holds. These rows are its own. `DayCard.test: the table of the evening` walks the answers, `SavedDay.test` the saved day.

| When | The page shows | Key and numbers |
|---|---|---|
| The day is open | With a model that reads words, first the box of 13. Else, or after "Fill the boxes yourself.", the boxes of this shop: the drawer and what was taken only with a drawer, what stays only with a box too, one box for each wallet. What is rare opens with a tap | none |
| The day is saved, and the boxes are empty | The saved day, as `day.show` gives it now | none |
| The day is saved or a rest day, and the person clears the last box | The empty boxes, with the focus where it was, and on a saved day "Load again". The day comes with that press, with a reload or with another save of the day | on a rest day as on the card, else none |
| The day was changed under a fix, and the person types the last number back | The same boxes, with the focus where it was. The day comes with "Load again", with a reload or with another save of the day | none |
| It is a rest day, and the boxes are empty | "Closed", and "We were open" for the boxes | none |
| The person may not close | The saved day without Undo, "Closed", or "Not closed yet" | none |
| ready | Sold, what it was paid with, the costs that were saved before, and the earlier days that are not closed, each with a link. "Every line" opens the lines | kept |
| done, already_done | The saved day | dropped |
| already_taken_back | "Not closed yet" and "Close the day" | kept, with a new key, because nobody saved them. The numbers stay in the boxes |
| refused with a receipt: the day is saved already | The sentence of the door and the saved day | the same. After a reload the boxes are there with the note "is saved already" |
| refused, also with a day to fix | The sentence of the door | kept |
| needs_blank | The sentence at its box, and the focus in it. The box of a wallet is the box of its line of `wallet_in`. A sentence about a list as a whole stands whole at the list. `DayCard.test: the sentence of the door stands at the box that it is about`. "In the drawer this morning" is there only after the door asked for it | kept |
| A box that is not always there was asked for by the door, or held something | It stays for the life of the card, also when it is empty again and after a reload. The same for "Who?" and the place of a line | kept, with the names of these boxes |
| question gap | The question with a box for a few words. "Go on" looks again with them, "Back to the numbers" goes back | kept, with the answer |
| question owed_before | The question. Yes and No are both answers, and both look again | kept, with the answer |
| question check_numbers | The sentence and "Back to the numbers", because no answer helps | kept |
| An Undo is done | "One moment…" while the door gives the day again and the page asks for its newest values. Nothing of the day is shown before the door gave it | none |
| One of the two has no answer after an Undo, or is refused | "No answer yet. Try again." and "Load again", which asks both again. Never "Taken back", and no boxes. A day that is still saved shows its numbers, when the door gave them | none |
| The Undo is done, and the day is open | "Taken back" and "Close the day". The typed numbers are in the boxes again, when this page has them | kept, with a new key, from the Undo on |
| The Undo of a fix is done | The day before the fix, with its own Undo | none |
| The page has the amount of the invoice line | The line, only when the `receipt_id` of the page is the one of the day on the card. It says "today" only for the day that the shop has now, else "of January 18, 2027" | none |
| The day can not be read now | The sentence, and "Load again" | none |
| The person takes another shop, or another day by its address | The evening of that shop and that day. Each has a card of its own, in the tab and on the phone, and a locked one shows on its own address | the other one stays |
| The boxes are empty: no box and no line holds anything | "We were closed" under them, also after a press on Save, after a number that was cleared, and after a reload | as on the card |
| The closing or "We were closed" is locked, or its request is out | That card, before every word about the day, whatever the page learns meanwhile: "Save again", and "Leave this one" as in 6 | kept, with the lock |
| The closing or "We were closed" is saved | The page asks for the newest values of its day, so that the next press is over the version after the save | dropped |
| "We were closed" | One card of `day.rest` for this day. "Every Monday" only for who may change the open days. After Save "Closed" | as every card |
| An evening with nothing on it | Has no sum, and no look is sent for it: not when it opens, after "Go on", after "Load again", or when the last number is cleared. Only a press on Save looks. In a shop without a drawer that shows "Sold ₱0", and the second press saves. `DayCard.test: an evening with nothing on it has no sum` | as on the card |
| A cost is saved, or its Undo is done | The page asks for the shown day, because a cost opens a rest day: "Closed" gives way to the boxes. So after every save and Undo of any card on the page | the evening as it was |
| A cost | Is one button under the evening. It is open while its card is in work: the person pressed the button or ended the cost before, it was typed on, pressed or locked, it was kept with something on it, or it shows a result. So after "Add a cost" on a saved cost and after "Leave it" an empty card is there. It is open too when the page has no evening. `DayCard.test: "Add a cost" is open while its card is in work`. An untouched one begins with the shop day, as in 6, also while the evening of another day is shown | as in 6 |

**What a line needs.** The door asks for these fields, so each is on the card without "More". `isRequired` in Boxes.tsx has the same rows, and `Boxes.test` walks them. The amount is always needed.

| Lines | Field | When the door asks for it |
|---|---|---|
| Paid out | What for? | always |
| Paid out | Paid from | the shop has no drawer |
| Paid into another place | Which place? | always |
| Not paid yet | Who? | always |
| Old debt paid | Who? | always |
| Old debt paid | Paid into | the shop has no drawer |
| Money in, no sale | Why? | always |
| Money in, no sale | Who? | the why is a deposit or borrowed money. For money of the owner the door wants nobody |
| Money in, no sale | Paid into | the shop has no drawer |
| every line with Who? | Which one? | two active people or more have the typed name, by the rule in 4b. It is a choice of these people, each with the type and the contact, or the day on which they were added when there is no contact, and the line sends the ID. "Who got it?" of a cost has the same words |

**What the card does when the day changed on another phone.** The card shows the version of the day that the page knows. Nothing is said of the day until the door gave it, and an Undo is for the save on the card. `SavedDay.test: the table of a day that changes on another phone` walks each row.

| The card shows | The page now says | The card |
|---|---|---|
| a saved day, or "Taken back" | the same state and the same save | stays |
| a saved day | saved, with another save | reads the day again: its numbers, its invoice line, its Undo |
| a saved day, after a request of its own that got no answer | another save, in an answer to any later request | reads the day again. No number stands as the one of the day when the page knows a newer save |
| a saved day | open | the boxes of that day, with the numbers that were saved on this page |
| a saved day | a rest day. The same when `day.show` says it first | "Closed". Numbers that this page did not save stay on the boxes |
| a saved day | the same, and an answer of the door to a card is newer and names another save, or none | reads the day again |
| any day that the door gave | another version, and the page was asked before the door | what the door said, because it was asked later |
| a saved day, and it can not be read | any other version | "No answer yet. Try again." and "Load again" |
| a saved day whose Undo is on its way | any other version | waits for the answer of the Undo, then reads |
| "Taken back" | saved | the saved day |
| the boxes, empty, or "Closed", also with "We were open" pressed | saved | the saved day |
| the boxes, empty | a rest day | "Closed" |
| the boxes with typed numbers | saved. The same when a look of the door finds it | The numbers stay, without a sum and without Save, because the door refuses it now. Enter sends nothing either. "January 18, 2027 is saved already. Nothing was changed." and "Load again", which asks as "Go on" does before it leaves the numbers, and then shows that saved day, also of an earlier day |
| the boxes with typed numbers and that note | open again. The same when the door answers ready or with a question | No note, and Save is there again. The card looks again before it shows a sum |
| a saved day, "Closed", or the boxes, empty or with typed numbers | that the state of the day is unknown | stays as it is, with its numbers, its sum and its Save, and without the note. The answer counts as none, so the page asks again with the next press, focus or timer, and after a minute by itself. A press that waited for it says "No answer yet. Try again." |
| a page that is loaded, with nothing typed | that the state of the day is unknown | asks the door for the day and shows what it says: the saved day, "Closed" or the boxes. When the door refuses again, its sentence and "Load again". A kept card with numbers is there with its Save |
| "We were closed" with "every week", refused for a cost | a rest day, because the cost was taken back | looks again, and the sentence goes when the look is ready |
| a saved day with "is saved already" from a press | its save was taken back | that sentence goes |
| "We were closed", only this day | saved, or a rest day | the saved day, or "Closed". It holds nothing that the person would miss, as empty boxes |
| "We were closed" with "every week" chosen | saved. The same when a look of the door finds it | As the boxes with typed numbers: it stays with the note and without Save, and "Load again" asks "Your choice for January 18, 2027 is not saved. Leave it?" |
| that card and that note | open again | No note, and the card looks again |
| the boxes with typed numbers, or "We were closed" with "every week" chosen | a rest day | stays, and looks again |
| either card, locked or with its request out | anything | stays as it is |
| "Closed", saved on this page | saved, or open | the saved day, or the boxes |
| the boxes after "We were open", also right after "We were closed" was saved here | the same rest day | the boxes |
| a day that was saved after the shop had a new day | that day, saved | its invoice line, with the date |

Decided: the note is there while the newest answer about the day says that it is saved, whether the page or the door gave it, and the one that was asked later is the newer. Reason: nothing has to remember it, so nothing can forget to clear it. Price: one more look when the page brings another version of the day.

Decided: an answer replaces what the card said. What a card says is always from the newest answer of the door for what is on it, also after a look without a press. Reason: a sum or a Save never stands beside a sentence that does not apply any more. Price: a sentence can go without a press. `act.test: an answer replaces what the card said`

| The card says | A look without a press gets | The card then |
|---|---|---|
| any sentence: refused, a missing blank, a question, no answer, signed out | ready | has the sum and no sentence |
| any sentence | another refusal | has that sentence, and no sum |
| any sentence | a missing blank or a question, another one than it says | has no sentence and no sum. The next press says it, because it moves the focus |
| a missing blank or a question | the same one | stays |
| any sentence, on an evening | the save of another card | has the note "is saved already" instead |
| any sentence | no answer | stays, because the answer before is the newest |
| nothing | a refusal, a missing blank or a question | says nothing until the press |
| "is saved already" or "with other values" beside a saved day or a saved cost | the Undo of that save | has "Taken back" without it |

Decided: the page says saved only when the day is saved. A state that is unknown changes nothing of what the page knows. Reason: a guess would take the Save away from numbers that nobody saved. Price: the page asks once more.

Decided: the closing and "We were closed" are one thing for the page, the card in work for the shown day, with the same questions: is its request out or without an answer, is there something on it, over which version of the day was it opened. Reason: a rule for one of them is then a rule for both. Price: an empty "We were closed" gives way like empty boxes. `SavedDay.test: the card in work` walks both cards through the same rows.

Decided: "We were closed" on empty boxes acts on the newest answer about the day: on an open day it opens the card of `day.rest`, and on a rest day it goes back to "Closed". Reason: a button never leads to a Save that the door refuses. Price: the open days of the shop are not changed from a rest day.

Decided: only a card that holds something keeps a day: a closing with a box or a line that holds anything, or "We were closed" with "every week". One function, `isEmptyEvening`, says it for both cards, wherever the page asks: what a reload begins with, which card is in work, what follows the day of the shop, what "Go on" and "Load again" ask about, and whether "We were closed" is offered. Reason: a press leaves nothing that the person would miss. Price: "We were closed" for only this day is pressed again after a reload. An empty closing is kept only for the boxes that stay on it, and never for its day.

**Fix the day on the page.** A fix is the third card of the evening, through the same `Act`: what 6 and this section say of a closing holds for it too. Its boxes are the boxes of a closing, filled with the saved day. Its card holds only what the person changes, and the saved day that it was opened over stays under it. `FixCard.test` walks the tables.

| When | The page shows |
|---|---|
| The day is saved, and the person may close | "Fix the day" above Undo. It is not there while an Undo waits for its answer |
| "Fix the day" is pressed | The saved numbers in the boxes, and no look: nothing changed yet. The box for what stays is empty when all of the drawer stays. A day that counted no drawer has no boxes of the drawer. A place or a person that is not offered any more keeps its name |
| A number is changed | Only that change goes to the door. A saved line goes with its ID. Changed back, it is no change |
| A box is emptied | The saved number shows in it in grey, because it still counts. "0 takes a line out." |
| A new line | It comes after the saved lines. A saved line never moves, and the place of a saved number stays |
| A place, or a why, is chosen | The choice says what is sent. "The drawer" is the drawer that the day counted, also when the shop has given it up, and goes with its ID. A drawer that the shop got later stands there by its name. An empty choice goes back to the saved one |
| The day counted a drawer | "A sale after the count", with "In the total already?" Yes or No. No answer is filled in. The answer without a sale is no change |
| ready | Each number that changes, the old one struck through and the new one under it. "Every line" has what is taken back and what is new |
| done, already_done, already_taken_back, "Nothing is different" | The saved day as it stands. The fix is not kept |
| refused, needs_blank, a question, signed out | The boxes with the change, and the sentence. "No" to "Is this another one?" keeps the other numbers |
| No answer | Locked, with "Save again", and without a way back until "Leave this one" |
| After a reload, something was changed | The fix with the saved day under it, also when the address gives no evening any more |
| After a reload, nothing was changed | The saved day |
| Its Undo is done | The day as it was before the fix. What was typed is not kept. The Undo of the closing then brings the numbers of the closing back to the boxes |

| The day under the fix is now | With a change | Without one |
|---|---|---|
| the same save, or unknown | "Back to the day". It asks "Your numbers for January 18, 2027 are not saved. Leave them?" | "Back to the day" goes at once |
| another save | "January 18, 2027 was changed. Load it again." with "Load again", which asks the same. Save stays, because the door can take both changes | the saved day as it is now |
| open or a rest day | "January 18, 2027 is not saved any more. Nothing was changed." with "Load again", and no Save | the boxes, or "Closed" |

A cost of a saved day and its Undo have the button "Fix the day" beside the sentence of the door, wherever it is said: on the cost card, under Undo, and on the page of an entry. It is a link to `/w/{slug}/today?shop=…&day=…#fix`, in the business of the receipt, also on the page of all businesses. Where no business is known there is no link. The page reads that day and opens its fix once: the first fix that the page shows uses the mark up, also one that was kept. After that fix is saved or left, none opens by itself. The mark leaves the address and the page that the history of the browser keeps, so a reload, Back and Forward show what is kept, or the saved day. On a day that is not saved, and for a person who may not close, it opens nothing.

Decided: the card of a fix holds only what changes, and the boxes show it over the day as it was opened. Reason: two fixes of other numbers then both count, and no line moves under the finger. Price: the boxes can show an older number until "Load again".

Decided: a fix ends with every receipt, and nothing of it is kept after its Undo. Reason: the saved day shows what stands. Price: the change is typed again.

Decided: an emptied box of a fix means "as it was saved", and 0 takes the number or the line out. Reason: the door reads an empty blank so. Price: one sentence under the boxes.

Decided: `#fix` is a mark in the address and no blank for the server. Reason: GET /today takes only the shop and the day. Price: without JavaScript the mark does nothing, as every card.

Decided: the first fix on the page uses the mark up. Reason: a fix that is saved or left is over. Price: a second fix is one more tap.

Decided: the router of the page replaces the address without the mark. Reason: Back and Forward show the page that the router keeps, with the address in it. Price: one more drawing when the mark is used.

Decided: a link to a day names the business of the receipt before the business of the page. Reason: a page can show receipts of more than one. Price: no link where neither is known.

Decided: a choice on a fix shows exactly what is sent, with the drawer that the day counted. Reason: the door fixes the day with that drawer. Price: a saved choice can not be emptied.

**What the page does when the day changes.** The card shows one day, and every button is about that day. An open evening without a number is an untouched card as in 6 and follows the day of the shop. Every other state stays on its day until "Go on to January 19, 2027", which drops all that belonged to the old day and shows the evening of the new one. `DayCard.test: the table of the day that changes` walks each row.

| The shown day | Its buttons, all for the shown day | When the shop has a new day |
|---|---|---|
| open, boxes empty, and nothing was saved or taken back here, also after a press on Save or a number that was cleared | Save. "We were closed" | The card is the evening of the new day, as soon as the page has that day. Only this state follows by itself, and not on an address that names the day |
| open, something typed, also a kept card after a reload | Save | and "Go on", above the boxes. It asks first |
| open, and the number is cleared after the new day came | Save. "We were closed" | stays until the page asks again for its newest values, so that the day does not change while a number is typed again. "Go on" does not ask |
| a rest day whose boxes "We were open" has opened, empty, also after a press on Save | Save. "We were closed" only takes that press back: "Closed" again, and nothing is sent, because the door refuses a second rest day. `DayCard.test: on a rest day it takes "We were open" back` | and "Go on" |
| "Go on" after a save that the door answered with "done", also when the day can not be read after it | Undo, or "Load again" | "Go on" does not ask. `SavedDay.test: "not saved" is said only of what the door did not save` |
| "Go on" with numbers that are not saved, also after an Undo | "Your numbers for January 18, 2027 are not saved. Leave them?" with "Leave them" and "Keep" | "Leave them" goes on. "Keep" stays, and the focus goes back to "Go on" |
| locked, or a request is on its way | "Save again", and "Leave this one" as in 6 | no "Go on" until there is an answer |
| the card of "We were closed" for only this day, also after a press on Save or a refusal | Save. "We were open" opens the boxes | the boxes of the new day, as for empty boxes |
| the card of "We were closed" with "every week" chosen | the same | and "Go on". It asks first |
| a rest day | "We were open" opens the boxes | and "Go on" |
| saved, also after the Undo of a fix | "Fix the day". Undo | and "Go on" |
| a fix, with or without a change | Save. "Back to the day", or "Load again" | and "Go on". It asks first when something was changed |
| taken back | "Close the day" opens the boxes | and "Go on" |
| after an Undo, not read | "Load again" | and "Go on" |
| saved or a rest day, seen by a person who may not close | none | "Go on" |
| any day that the door does not take any more: the page answers without an evening | The card stays with the numbers and the sentence of the door, also after a reload and on the address of that day. A locked one has "Save again" and "Leave this one" | "Go on", as above. An evening without a number follows. `DayCard.test: the door does not take the day of the card any more` |

- "Go on" asks about both cards of the evening, also the one behind, because it empties both. "Load again" under "is saved already" asks about the card in front, the only one that it empties. Numbers come before the choice of a rest day.
- An Undo that is pressed while "Go on" waits for its answer keeps the page on its day, because it brings numbers back. So does the answer that another phone took the save back.
- A page that is loaded again begins on the day of the shop with its boxes, or on the day and with the card that is locked or holds something. "We were closed" for only this day holds nothing, so after a refusal Monday shows its boxes again, and Tuesday the boxes of Tuesday. `DayCard.test: a refused "We were closed" for only this day is not there after a reload`
- An address whose day the door does not take shows no evening when nothing is kept for it.
- The box for what stays is empty and names no number of the shop, because that number is often what the drawer began with.
- A line that is empty again is no line, so there is no button to take one out.
- "Go on" asks for the evening of the day that the shop has now. On an address that names a day it goes to the address of the shop.
- A person is typed by name. The names of the business are offered, and the door finds the person or makes a new one.

Decided: numbers are "not saved" when the card holds something and the last answer of the door for exactly this content was not "done". After an Undo that was done they are not saved again. Reason: a reading that fails later does not change what was saved. Price: a save that was taken back on another phone counts as saved until the page has read the day. "Go on" and "Load again" ask only by this rule.

Decided: a sum is shown only for what the person put in. Reason: a sum of nothing would make the first press on Save a save. Price: an empty evening in a shop without a drawer needs two presses.

Decided: a card is emptied only when what replaces it is there. Reason: without a network the person would lose both. Price: they wait for the answer. `DayCard.test: a card is emptied only when what replaces it is there` walks each way.

| The person leaves the card by | It arrives | It does not arrive |
|---|---|---|
| "Go on", by a request | the evening of the new day, and the old card is not kept | the numbers stay, also after a reload, with "No answer yet. Try again." |
| "Go on", by a visit to the address of the shop | the same | the same, also when the visit leads to the sign-in page. Signed out it says so |
| "Load again" under "January 18, 2027 is saved already." | the saved day, and the card is not kept | the same |
| "Go on", and the shop has another day again by then | | the numbers stay, and "Go on" names that day |
| "Load again", and the day is open again or a rest day by then | | the numbers stay, the note goes, and the card looks again |
| another shop, or an open day of the sum | that evening. The numbers stay kept for their own address | the card stays as it is |

Decided: only what the press leads to has arrived: the saved day, or the day that the shop has now. Reason: another answer replaces nothing that was typed. Price: one more press.

What is typed while the answer is on its way stays on the card too.

**What makes the page ask.** Only a press, the focus of the window, the timer, and a page or a card that is loaded begin a request. An answer can lead to what belongs to it: the evening of the day that the shop has now, the look at a version that the card did not know, and the newest values after a save. It never leads to the same request again. An answer that comes after the answer to a later request counts as none. One thing is asked a second time: the saved day, when an answer that was asked for later names another version.

Decided: an answer never begins a circle. Reason: a day that the door does not take would else be asked for without end. Price: what nobody asked for comes with the next press, focus or timer.

**The page walked at random.** `walk.test` takes one person with two tabs through seeded steps, in a shop with a drawer, without one, or closed on that weekday: they type and press on the evening, on a fix and on a cost, follow "Fix the day" from a cost, load again, and answers arrive late, out of order or never, while another phone changes the day, the shop has a new day, its first day moves, and it gives up its drawer or takes it again. After each step it checks these rules. A seed that once broke one stays as a row with a name.

| Rule | What holds after every step |
|---|---|
| 1 | Numbers that were typed and not saved are on a card or in its kept copy, until the person left them and what replaces them arrived |
| 2 | A locked card is drawn with "Save again", and with "Leave this one" after a second try |
| 3 | What the card says of the day is the newest answer about that day, and the page asks for the day after every cost and its Undo |
| 4 | Every request names the shop and the day of the card, and one key has one save on its way |
| 5 | "Not saved" is asked exactly when the press would empty something that the door did not save |
| 6 | The focus moves only by a press, or by its answer |
| 7 | No request comes from an answer, except what "What makes the page ask" names, and a step has a bounded number of them |
| 8 | A save is sent only for exactly what the door showed, and for an evening with nothing on it only after a press that looked |
| 9 | What is typed in a field is in it, with the focus, until the next press |
| 10 | No Save is offered that the door must refuse for the state of the day that the page knows: none on a saved day, and no second rest day on a rest day |
| 11 | After a reload the page shows the day of the shop with its boxes, unless a kept card is locked or holds something. Then it shows that card and its day |
| 12 | The sentence on a card is the one of the newest answer for that card |
| 13 | The page calls a day saved only when an answer said so, and typed numbers have a Save until then. In the walk the answer about a day is now and then that its state is unknown |
| 14 | A fix says that its day was changed exactly while the newest answer names another save than the one under its boxes |
| 15 | Every choice of a place on a fix says what is sent for it |
| 16 | A fix that was saved or left never opens again by itself, and the address has no `#fix` once an evening is shown |
| 17 | An ID stands once on the page, and every label, list and description names one that is there |
| 18 | Words go out only with a press, with the shop and the day of their card, and one turn is one text |
| 19 | While a number of the words waits, the door is not asked and there is no sum |
| 20 | The box for the words is never beside the boxes for the numbers |
| 21 | An answer about words that the person gave up changes nothing on the page and nothing that is kept, whenever it comes |
| 22 | What was typed for a number of the words stays with that number, also when the words have the same number twice |
| 23 | Every number of the words that waits has a place to go besides "It is no money" |
| 24 | On one day the boxes come only with "Fill the boxes yourself." and go only with "Say it" or "Say it again", also after a reload and when they are empty. Another day begins with the box for the words. Typing never takes the field or its focus away |
| 25 | Words about one cost get the card of the cost whenever nothing is on it, also after something was typed there and deleted |
| 26 | What is not saved and is kept on the phone or in the tab is asked about by a sign-out |

Half of the walks have the box for the words. What is said there counts as typed in rules 1, 5 and 9.

A reload in this walk opens the address that the router has, as Back does, so rule 16 holds for both.

A second walk goes over the card of the first numbers, of an owner with two shops, with another person who saves and takes back, and a shop that gets a place and loses it: no typed number goes without a press that leaves it, no save replaces numbers that never stood in the boxes, each place of the shop has a box, an ID stands once, a locked card has "Save again", no Save stands beside "Load again", the page asks after every save and Undo, a card shows what stands after the owner taps the other shop and comes back, and after a night an untouched card has the new day and a kept one its own.

**Tests**

- `jen_closes_with_boxes`: the card shows 3,850. After Save: 1 receipt, 5 entries. Without a number for tomorrow there are 4.
- `nothing_is_saved_without_a_press`: after the look 0 entries, 0 receipts. `two_presses_on_save_make_one_day`.
- `the_carwash_closes_with_boxes`: 4,200: 3,050 cash, 950 GCash, 200 not paid yet. `software_has_no_drawer_boxes`: 5,000. The old bill of 29,400 is not in the sum.
- `the_page_does_not_show_what_should_be_in_the_drawer`: before the count there is no such number in the page data.
- `a_viewer_can_look_and_has_no_save`: and the door answers 403.
- `home_stays_as_it_is_without_a_shop`. `the_address_names_the_shop_and_the_day`. `the_evening_has_the_day_of_its_shop`.
- `a_closing_takes_a_number_for_exactly_the_places_that_the_page_offers`.
- `the_market_was_1400`: sold goes from 3,850 to 3,750. The entries of 3,850 sold and 2,090 paid out are taken back. New ones of 3,750 and 1,990 are posted. The card shows both changes before Save.
- `a_sale_after_the_total`: a plate for 120. Already inside: nothing. Not inside: drawer 3,390, stays 2,820, sold 3,970. The entry of 3,850 sold is taken back and one of 3,970 is posted.
- `the_morning_ice_was_100`: the ice of the morning has its own receipt. The fix of the day makes a new version of it: cost 100, sold 3,860. Undo of the old ice is then refused, because something newer changed it.
- `undo_of_a_fix_brings_back_the_day_before_it`: 3,850.
- `a_fix_in_a_closed_month_keeps_the_tax_day`: December 31, 2026 goes from 3,850 to 3,950 on January 18, 2027. The take-back of 3,850 and the new entry of 3,950 have entry_date January 18 and tax_day December 31. October to December 3,950, January to March 0.
- `what_a_saved_day_holds_stays_valid`: every place, account and mapping of the day is set inactive or moved. Three fixes and their Undo are done, and only the old accounts move. `what_a_fix_names_first_has_to_be_active`.
- `every_row_of_a_saved_day_stays_valid`: for each kind of row, its person and place are set inactive, and a second line like it is done. Then its account is set inactive too, and a fix of the row is done.
- `an_added_cost_gets_the_account_of_cost_save`: Water, Light bill, Rent and Charcoal, on a day that holds inactive accounts of the same names.
- `an_entry_that_comes_back_has_its_words`: after the Undo the entries read "The day of The Carinderia" and "Romy owed this from before". Every Undo of a fix in these tests is checked for the words, accounts and amounts of all entries.
- `the_entry_page_gives_the_receipt_that_stands`: the closing, then the fix, and after each Undo the one before. `the_page_of_an_earlier_cost_gives_the_receipt_that_stands` walks the same for a cost with a receipt of its own.
- `a_fix_never_moves_a_drawer_under_a_later_day`: January 15 did not count the drawer, and January 16 began with 1,000. Ice 90 from the drawer on January 15 is refused, and from GCash it is done. The Undo of such a fix is under the same rule.
- `a_day_that_changes_while_it_is_read_is_shown_in_one_version`: with a fix, and with the Undo of the closing. `a_day_is_read_again_while_it_changes`: three times at most.
- `two_equal_lines_of_one_person_keep_their_accounts`. `an_added_line_takes_the_account_of_today`: 200 that the owner put in goes to the new account, and 100 that becomes 150 stays in the old one.
- `an_undo_of_a_fix_keeps_the_first_day_of_a_place`: and both steps that the answer names work. `an_undo_of_a_fix_looks_at_the_currency_of_a_place`.
- `the_card_shows_every_line_under_its_own_account`. Every look in these tests that is ready is followed by a save that is done and posts what the card showed, account by account.
- `an_undo_of_a_fix_writes_where_the_fix_wrote`: six kinds of a fix of December 31, in open and in closed books, with an Undo in January, in February, and after January is closed. What was taken out on January 18 comes back on January 18, and February has nothing.
- `a_debt_from_before_stays_in_step_with_its_payment`: 150 becomes 90, 120, 0 and 200, with and without a debt that the day wrote, and with and without 100 from another day.
- `a_shop_without_a_drawer_is_fixed_too`: 5,000 becomes 5,500.
- `a_fix_names_the_drawer_that_its_day_counted`: the shop gives up its drawer, and a cost and money of the owner still move from GCash into it.
- `only_the_owner_closes_a_weekday`: an admin and an accountant get 403 for every week, and done for once. `a_rest_day_and_a_cost_at_the_same_moment`.
- `we_were_closed_today`: 0 entries. `a_closed_sunday_is_never_missing`: January 17, 2027. `a_day_with_money_can_not_be_a_rest_day`: the answer names the ice.
- `the_invoice_line_is_for_the_country_and_the_currency_of_its_rule`. `a_day_saved_after_midnight_keeps_its_invoice_line`.
- `a_line_names_one_of_two_people_with_one_name`.
- `one_day_never_says_profit`.

**Done when**

- Jen's evening is done with a phone keyboard in under two minutes, at 360 wide, without scrolling sideways.
- All three businesses close their day.
- The pictures show the page in both languages.

**Evidence.** src/routes/web.rs:110-117. src/http/handlers/auth.rs:174-193. src/http/handlers/invitations.rs:444-446. src/accounting/period_close.rs:23-43. src/models/workspace.rs:71-85. resources/js/components/AppSidebar.tsx:58-152. resources/js/components/ui/Toast.tsx:38-41 (a toast goes after 5 seconds, so "Saved" is a part of the page).

## 10. All my businesses, and one question at a time

**Why.** The keeper sees all three businesses on one page. And a word the app does not know is asked once, later, to the people who may book in that business. Jen is not stopped for it.

**Files**

| Path | State | What |
|---|---|---|
| database/migrations/2027_02_11_000002_create_questions_and_learned_answers.rs | new | See below. |
| src/actions/question_answer.rs | new | question.answer: only this time, or always. Both write one row in learned_answers. Only "always" is used the next time. The Forget button is Undo on the receipt of that answer. It sets taken_back_at. |
| src/actions/answers.rs | new | Looks up a learned answer before cost_words. |
| src/actions/mod.rs, src/actions/cost_save.rs, src/actions/day_close.rs, src/actions/receipts.rs | made before | An unknown cost word goes to Operating Expenses and leaves one question for the people who may book. check_receipts asks here. |
| src/http/handlers/all_businesses.rs | new | GET /today reads each business alone, with the person's own role there. |
| src/http/handlers/auth.rs, src/routes/web.rs | exists | With two or more businesses /home goes to /today. |
| resources/js/pages/Today/Index.tsx | new | The three numbers, the sum, what happened, one question at a time. |
| resources/js/components/SimpleMenu.tsx, resources/js/components/AppSidebar.tsx, lang/fil.json | made before | The line "All my businesses". Texts. |
| resources/js/components/WaitingLine.tsx, resources/js/lib/atHand.ts | new | The line "1 question for you" in both layouts. |
| tests/all_my_businesses.rs, tests/questions.rs | new | The tests below. |

**Migration**

- `questions`: kind TEXT NOT NULL. action TEXT NOT NULL. blanks JSONB NOT NULL DEFAULT '{}'. missing TEXT[] NOT NULL DEFAULT '{}'. words TEXT NOT NULL and why TEXT: the key of the text, never the finished text. choices and proofs JSONB NOT NULL DEFAULT '[]'. same_key TEXT NOT NULL. seen_hash TEXT. for_user_id BIGINT REFERENCES users(id) ON DELETE SET NULL. for_right TEXT. state TEXT NOT NULL DEFAULT 'open' CHECK (IN 'open','later','done','gone'). later_until TIMESTAMPTZ. answer JSONB. answered_by BIGINT. receipt_id UUID, double key. updated_at. UNIQUE (workspace_id, same_key). Index (workspace_id, state, created_at).
- `learned_answers`: topic TEXT NOT NULL CHECK (IN 'person','account','place'). their_words and words_key TEXT NOT NULL, 1 to 80 letters. shop_id, account_id, person_id, place_id UUID, double keys. always BOOLEAN NOT NULL. starts_on DATE NOT NULL. answered_by BIGINT NOT NULL. taken_back_at TIMESTAMPTZ. CHECK (num_nonnulls(account_id, person_id, place_id) = 1). Unique index (workspace_id, topic, words_key, COALESCE(shop_id, '00000000-0000-0000-0000-000000000000'::uuid)) WHERE taken_back_at IS NULL AND always.
- `REVOKE DELETE ON questions, learned_answers FROM app_runtime`.

**What a cost word becomes.** One rule for `cost.save`, `day.close` and `day.fix`. The first line that fits counts.

| The words | Account | Question |
|---|---|---|
| An answer holds them always, and its account still takes costs | The one of the answer | none |
| An open cost account has this name, or the fixed table knows them | That one | none |
| Nobody knows them, 1 to 80 letters | Operating Expenses | one, `cost.word:{words_key}` |
| Nobody knows them, longer | Operating Expenses | none |
| A line of a saved day that a fix leaves as it is | The one it has | none |

Decided: an answer that holds always is used for every cost that is saved after it, also on an earlier day. Reason: it says what the words mean. Price: `starts_on` only tells when it was given.

Decided: an answer moves no cost that is saved already. Reason: `question.answer` changes a setting and no entry. Price: that cost stays in Operating Expenses until somebody moves it, and "Only this time" does nothing but end the question.

Decided: the question is about the words, and stays when its cost is taken back. Reason: the next cost with these words needs the answer too. Price: a question about a word that no cost has any more.

**What a question does.** One key has one row for good.

| The row is | It is asked again | It is answered | The answer is forgotten |
|---|---|---|---|
| not there | open | refused | – |
| open | stays as it is | done | stays as it is |
| done, and no answer holds always | open | refused | open |
| done, and an answer holds always | stays as it is | refused | open, when it was that answer |
| gone (receipts fit again) | open | refused | – |

Decided: what is forgotten is asked again at once. Reason: an Undo brings back what was there before. Price: a question about words that may never come again.

Decided: of two people who answer at the same moment, the second one is refused. Reason: the answer of the first one counts already. Price: the second one takes it back first when it is wrong.

Decided: receipts that do not fit leave one question without an answer, and the nightly check ends it when everything fits. Reason: no answer repairs the books. Price: it stays on the page until the next night.

**What a business says.** Each open shop has its own "today".

| The days of its shops | Word | Number |
|---|---|---|
| All saved, or some saved and the others a rest day | – | What was sold |
| One still open, none saved | Still open | none, never 0 |
| One still open, others saved | Still open | What the others sold |
| All a rest day | We were closed | none |
| No open shop | No shop yet | none |
| It could not be read in full | Not loaded | none |

**The sum.** The server adds the numbers that the page shows, without the practice businesses.

| The numbers | Sum |
|---|---|
| None | none |
| All in one currency, every business is done | "Sold today" |
| All in one currency, one is still open or not loaded | "Sold so far" |
| In two currencies | none |

**The day of a business.** The page speaks about one day for each business: the day of its shop, which begins at `day_ends_at`. The number, "Still open" and "What happened" use the same day and the same start. Jen closes January 18 at 00:40 on January 19, and the day ends at 4:00:

| The time | The day of the shop | The page says | What happened |
|---|---|---|---|
| January 18, 23:59, before she closes | January 18 | Still open | – |
| January 19, 00:40 | January 18 | What was sold | Jen closed The Carinderia |
| January 19, 3:59:59 | January 18 | What was sold | Jen closed The Carinderia |
| January 19, 4:00 | January 19 | Still open | – |
| January 19, 12:00 | January 19 | Still open | – |
| January 19, 12:00, January 18 is saved only now | January 19 | Still open | – |

In a business with more shops each save follows the day of the shop that it names. A save without an open shop follows the shop whose day began first.

Decided: what happened shows the newest 5 saves of each business since that day began, without what was taken back and without a save that names another day. Reason: the page is light, and "Jen closed The Carinderia" beside "Still open" would be about two days. Price: the others are in the business itself, also a day that is saved late.

**The way to a question.** A person who may answer a waiting question always has a way to it from the page that they land on. The question is answered only on /today.

| The person | Waits | On every page but /today | "All my businesses" in the menu |
|---|---|---|---|
| May book, one business | 1 question | "1 question for you", opens /today | there |
| May book, one business | nothing, but an answer holds always | – | there, for Forget |
| May book, one business | nothing | – | – |
| Two or more businesses | 1 question that they may answer | "1 question for you", opens /today | there |
| May not book there | 1 question | – | only with two or more businesses |

Decided: the number is counted from the questions each time, when a page opens, after each save and when the page is seen again. Reason: a number that is kept can be wrong, and the closing of another phone asks too. Price: a small request each time.

**Answers that stand.** A standing answer can be forgotten for as long as it stands. /today lists every "From now on" answer of each business for the people who may teach there: the word, where it goes, and Forget.

| The answer | In the list |
|---|---|
| "From now on", of any age, whatever was saved after it | yes |
| "From now on", and its account takes no costs any more | yes |
| "From now on", forgotten or replaced by a newer one | no |
| "Only this time" | no, because it holds nothing. Its Undo is in what happened of that day |

Decided: the list has no end. Reason: nobody forgets what they do not see. Price: it grows with the answers.

Decided: a person with two or more businesses opens /today, also when one is only for practice. Reason: no business is the first one. Price: one tap more for who works in only one of them.

**Routes.** GET /today. GET /today/at-hand: how many questions wait for the person, and how many answers stand.

**Tests**

- `the_page_speaks_about_the_day_of_the_shop`, `the_page_of_one_business_leads_to_its_question`, `a_standing_answer_can_be_forgotten_as_long_as_it_stands`: the three tables above.
- `three_numbers_and_one_sum`: 4,200 + 3,850 + 5,000 = 13,050. The 29,400 is not in it.
- `one_day_is_still_open`: before Jen saves, the sum is 9,200 and the page says "Still open", never 0.
- `what_happened_has_undo`: after Undo on Jen's day the sum is 9,200. `undo_needs_the_right`: as admin yes, as viewer 403 and no button.
- `i_see_only_my_businesses`: Jen sees 1. A person from outside sees 0 of the three.
- `two_currencies_have_no_sum`. `a_practice_business_is_not_in_the_sum`.
- `one_broken_business_does_not_hide_the_others`.
- `an_unknown_word_does_not_stop_the_closing`: the cost is saved under Operating Expenses and the day is saved. 1 question waits for the people who may book. The closing does not ask it.
- `always_is_used_the_next_time`: 0 questions. `only_this_time_is_asked_again`. `forget_keeps_the_row`.
- `the_same_question_stands_there_once`: asked 5 times, 1 row.
- `a_person_without_the_right_can_not_teach`.

**Done when**

- The keeper opens the app after 8:41 pm and sees 13,050 and "Jen closed the Carinderia".
- No number on this page is called a tax number.

**Evidence.** src/http/handlers/workspaces.rs:91-111 (my businesses with my role). src/tenancy/mod.rs:38-60 (one context for one business), 203-225. src/routes/web.rs:88-108. database/migrations/2026_12_17_000001_create_proposal_tables.rs:6-14 (double keys for accounts and parties). database/migrations/2026_12_16_000001_create_ingestion_tables.rs:6-14, 562 (REVOKE style). database/migrations/2027_01_22_000002_create_assistant_memories_table.rs.

## 11. What the AI may cost in one day

**Why.** From 13 on each evening asks an AI. A fixed limit for one day makes the cost clear before the first real call. When the money for the day is used, the boxes still work.

**Files**

| Path | State | What |
|---|---|---|
| database/migrations/2027_02_11_000001_add_daily_ai_limit.rs | new | See below. |
| src/config/services.rs | exists | BOOKS_AI_SERVER_DAILY_LIMIT_USD, 5 when missing. BOOKS_ASSISTANT_CHAT for the old chat: missing means on in local and testing, off everywhere else. |
| src/ai/usage.rs | exists | reserve takes an estimate and checks the day of the business and the day of the server. The lock of the business comes first, then one short lock for the server. finalize puts the real cost in. |
| src/ai/errors.rs | exists | Two words more: daily_limit and server_limit. The word no_price is there already: a model without both token prices is never called. Text of daily_limit: "The AI has used its money for today. You can type the numbers in the boxes. The AI is back tomorrow." Text of server_limit: "The AI on this server has used its money for today. You can type the numbers in the boxes. Try again later." |
| src/ai/mod.rs | exists | The estimate: letters divided by 3, plus 25,000 for each picture, plus the longest answer. The reason is passed on. |
| src/http/handlers/ai_model_verifications.rs, src/http/handlers/ai_settings.rs | exists | The estimate. The new field and "used today". |
| src/http/handlers/assistant.rs, src/http/middleware/handle_inertia_requests.rs, resources/js/components/assistant/AssistantLayout.tsx | exists | The switch for the old chat. |
| resources/js/components/settings/AiSettingsTab.tsx, resources/js/types/ai.ts, resources/js/components/assistant/threads.ts | exists | "Most money for one day (USD)", "Used today", "No price yet". The texts. |
| README.md | exists | One table with all switches and what they are in step 1. |
| tests/ai_daily_limit.rs, tests/switches.rs | new | The tests below. |
| tests/ai_core.rs, tests/ai_settings.rs | exists | The new field in the helpers. |

**Migration.** `ALTER TABLE workspaces ADD COLUMN ai_daily_budget_usd NUMERIC(12,2) NOT NULL DEFAULT 1.00 CHECK (ai_daily_budget_usd >= 0)`. `CREATE INDEX idx_ai_invocations_created ON ai_invocations (created_at)`.

**Routes.** No new route. GET and PATCH /w/{slug}/ai carry the new field.

**Tests.** Prices 0.50 in and 2.00 out for a million tokens. The estimate for 1,000 in and 1,024 out is 0.002548.

- `a_business_stops_at_its_daily_limit`: limit 0.01. With 0.007 used it passes (0.009548). With 0.009 used it is refused (0.011548), 0 requests go out.
- `the_real_cost_replaces_the_estimate`: 1,200 in and 300 out give 0.001200.
- `a_call_that_timed_out_keeps_its_estimate`.
- `all_businesses_share_the_limit_of_the_server`: limit 0.02, 0.012 and 0.007 used: the next call would be 0.021548 and is refused.
- `ten_calls_at_once_do_not_pass_the_limit`: 3 are taken (0.007644), 7 are refused.
- `a_new_day_starts_at_midnight_where_the_business_is`.
- `a_model_without_a_price_is_not_called`. A price of 0 is allowed.
- `the_limit_is_seen_and_changed_in_the_settings`: 1.00 to 2.50. A bookkeeper gets 403.
- `a_closed_chat_sends_nothing`: 0 requests, 0 rows.

**Done when**

- The owner has set the prices of the models in use, copied from the price page of the provider.
- The pull request says what happens when many calls come at once.
- One locked business does not stop another (the test of today stays green).

**Evidence.** src/ai/usage.rs:37-97, 122-188. src/ai/mod.rs:249-252, 392-395, 469-472, 653. src/ai/errors.rs:3-46. src/http/handlers/ai_settings.rs:92-194, 202-241. database/migrations/2026_12_11_000001_create_ai_tables.rs:41-43 (prices), 98-101, 144-149 (month). database/migrations/2027_01_17_000001_allow_ai_invocation_reservations.rs:11-16. src/config/services.rs:9-17. src/http/handlers/assistant.rs:34-39, 68-85. tests/ai_core.rs:241, 602.

## 12. Cut the numbers, check the answer, 40 sentences

**Why.** The AI never writes a number. Our code cuts the sentence into numbers with names (n1, n2) and words (w1, w2). The AI may only say where n2 goes. Our code checks that each number is used once. All of this can be tested without any AI.

**Files**

| Path | State | What |
|---|---|---|
| src/words/mod.rs, src/lib.rs | new, exists | The module. It holds words of languages, not of countries. |
| src/words/numbers.rs | new | cut(text, lists). A number is One, Choose, Ask, NotMoney or Weak. An Amount can be made only here and in the typed boxes. |
| src/words/forms.rs | new | The clause forms as one table, and the matcher for it. |
| src/words/signals.rs | new | The families of signals: words, signs and codes. |
| src/words/said.rs | new | What a sentence says about each number: its form, and the signals in no form. |
| src/words/slip.rs | new | The strict shape of the answer, and check(cut, lists, answer). The short lists come from 13. |
| exam/evening/sentences.json | new | 40 invented sentences with the right blanks, the right questions and the right total. |
| tests/words_numbers.rs, tests/words_check.rs, tests/words_signals.rs, tests/words_same.rs, tests/words_exam.rs | new | The tests below. |
| scripts/ci/select-checks.sh | exists | A change in exam/ runs the tests. |
| vite.config.ts | exists | The format check leaves exam/ alone: it is data. |

**It reads alone.** 3,270, 3270, ₱3,270, P3,270, Php 3270, 1.5k, Tagalog, Spanish-style and English number words. **It asks.** 3,27, 3.270, 3 270, 1k5, "seven eighty", "one five", "kalahati", 3x500, "tig-400". **It is not money.** A time, a date, a percent, a number before a count word such as "sasakyan" or "kilo".

**How a number is read**

**What is guaranteed.** The tests for any text and any answer prove it. Every number of the sentence is on the card exactly once: in a blank, as not money, as taken back, or as a question. The AI can not add, drop or change a number. A number that our code reads alone has exactly the value that is written.

**What is best effort.** Lists hold the words that make our code ask about the meaning of a number: a correction, "or", each, a discount, other money, centavos, a count word, a label. A word that the lists do not know makes no question. Then the proposal of the AI stands, and the person sees every number beside its blank before Save. The lists grow with the sentences that real evenings bring.

Where a list can fail in two directions, it fails toward a question. A question costs one tap; a wrong amount costs money.

**What follows a number.** A number is read alone only when one of these follows it in its clause: nothing, a sign, a money word, a small word (po, na, ng, nang, lang, naman, daw, din, rin, cash, today, ngayon, kanina, kahapon), a word that begins a place, a person or a reason (sa, galing, from, for, by, via, si, sina, ni, nina, kay, kina), a listed name, a word of the other lists, or another label with its number. With any other word at the end of the clause it is asked: "Yelo 3 tousand", "500 yelo". So is a number in words with a linker before such a word: "limang daang yelo".

**A scale or a half never stands loose after a number.** After a number, also over small words (na, po, at, and, a, lang, a money word, or a word with a linker), daan, raan, libo, thousand, hundred, mil, a million and a half belong to it: "4 na raan" is 400, and in each form that our code does not read the number is asked: "2 and a half thousand", "isang buong daan", "90 pesos at kalahati". A word that is nearly a scale makes the same question: "3 tawsan", "2 thou", "2 milion". It does not matter what follows.

The text has at most 4,000 letters and signs. A longer one is "too long", with no pieces. The work grows with the length and not faster.

**One plain form.** A word or a number gets its plain form once, when the text is cut: full-width letters and digits are plain ones, a sign that nobody sees (such as a zero-width space, a joiner, a mark for the direction or a soft hyphen) is not there, and spaces beside each other are one. Every comparison uses this form. The text as it was typed is kept only to show it.

| Kind | Form | Example |
|---|---|---|
| One | Digits, with commas in groups of three, and with one or two decimals | 3270, 3,270.50 |
| One | A money mark at the number: ₱, P, Php, piso, peso or pesos, also with a point. Then it is never a count, a label, a time or a date. A mark belongs to the number right after it, and when there is none to the one right before it. The words piso, peso and pesos belong first to the number before them | ₱3,270, 90 pesos, 500 P, P. 150, Baboy ₱300 kilo, Paid ₱50 helper, mesa 50 pesos. January 18 Php 500: a date and 500 |
| One | Thousands with k, or hundreds and thousands with a word, also over "na" | 1.5k, 3 libo, 4 na raan |
| One | A number in words with its parts in order: thousands, hundreds, tens, units. In Tagalog "at" stands before the last small part | tatlong libo dalawang daan at pitumpu, mil kinyentos, one hundred fifty |
| One | Number words with a linker or a short joint. Each listed number word is known with its linker, also a Spanish-style and an English one, and joined to libo, mil or thousand | limanglibo, sandaang piso, benteng piso, isang daa't limampu, trenta'y singko |
| One | Full-width digits | ３，２７０ |
| Choose | Two digits after a comma | 3,27: 327 or 3.27 |
| Choose | One decimal, or three that end in 0, and no comma | 3.2: 3,200 or 3.20. 3.270: 3,270 or 3.27 |
| Choose | One digit, one space and three digits: one amount or two numbers. Decided: it is never read alone, because an hour, a day, a table number or a count before an amount looks the same. The price is a question for who writes thousands with a space | 3 270: 3,270, or 3 and 270 |
| Choose | One to three digits, a comma, a space and exactly three digits, without a word between them: one amount or two numbers. Not after a month or a label, and not in a list of three or more numbers: in "90, 500, 300" each is its own amount | 1, 500: 1,500, or 1 and 500 |
| Choose | One digit after k | 1k5: 1,500 or 1,005 |
| Choose | A short way to say hundreds | seven eighty: 780 or 7.80. One five: 1,500 or 15 |
| Ask, with a product | A number times a number, also with a money mark, or an amount for each after a count | 3x500, 3x ₱500: "3 times 500 is 1,500?" Tatlong washer tig-400, 3 kilo @ 250, 3 kilo 250/kilo |
| Ask | An amount for each without a count | tig-400, 400 each, 250/kilo, 400/washer |
| Ask | A number in words, then "at" or "and" and a small number, when another word follows: it can count what comes next | limang daan at dalawang galon, one thousand and two boxes |
| Ask | A half or another part, a million, more than one of a number | kalahati, 1/2, twenties, thousands |
| Ask | A money word, ₱ or Php with no number that the cut can read beside it. The person types the amount | xyz pesos, limangraan pesos, twenny pesos |
| Ask | A part of a number word, written apart. The parts are what is left of each listed number word without another one at its end or its start | disi otso, labing walo, six teen |
| Ask | A word that no list knows between "dalawang" and another number word, or joined to a number word by "'t", "'y" or "-". A word that looks like a number with another spelling, next to a number word and not next to digits. The whole run is one question | isang libo limangraan, twenty-fve |
| Ask | Numbers with only a space between them | 12 500, 7 80, nobenta tatlong daan |
| Ask | A point that touches the number, or another sign inside it | .50, 500-600 |
| Ask | A number in a whole listed name, without a money mark | GCash 2 500: the 2 |
| Ask | A small number after a label word, when a sign (, : -) and another number follow | Table 5, 500 |
| Ask | 2000 to 2099 right after a month | August 2027 |
| Ask | Wrong commas, a zero in front, or more than the ledger holds | 1,50,0, 0917 |
| Ask | Letters, digits of another script, or a sign that nobody sees in the number. A text that turns the direction of writing has only such numbers | n95, ½ |
| Ask | A number with a decimal point or a money mark, before a thing that can name no cost and right before the next number. The same before a measure, when the next number is smaller. Each of the two can be the price, so both are asked | Yelo 90.50 sako 3, Yelo ₱50 pcs 3, Yelo 90 kilo 3 |
| Ask | A number before a counted thing that is no sure count: see "A count never hides an amount" | GCash 50 washer 300, Ben 50 kilo 300, "1,500 palengke, 50 motor" |
| Ask | A number before a container and right before the next number, when no form makes it a count: box, bag, pack, gallon, sako, tray, bote, lata, case, bundle. A container can be bought too, so both are asked | Yelo 50 gallon 300 |
| Ask | A word on no list that ends in libo, daan or raan, also alone | palengke limangraan |
| Ask | A number without a linker before a person or an order, which can name a cost: helper, washer, driver, boy, tao, staff, crew, customer, order | 50 helper, Yelo 90 at 50 helper |
| Ask | A number before a word with a second meaning: linggo, araw, buwan, piraso | Palengke 500 Linggo |
| Ask | A count with another word after the thing | 90 motor oil, 5 kilo ng baboy |
| Ask | 1 to 31 beside a month, a year after a day, a date in digits, 18th, ika-18, or an hour before "ng gabi", when its clause is no form of a date: see "A date never hides an amount" | January 18, 2030 kaha, August 20 yelo, Sabon 20/5, 8 ng gabi |
| Ask | 1 to 31 next to a month that is also a name or another word, without its year: Jan, Mar, April, May, Mayo, June, Jun, Ago, Set, Dis | may 18, Jun 20 |
| NotMoney | A time, by its mark: a colon, am, pm, a.m., p.m., alas or o'clock. A point alone is a price: with only noon, nn or a part of the day "13.50 umaga" is asked if it is money | 8:30, 8.30 pm, 8:30 ng umaga, 8 pm, 8 p.m., alas otso |
| NotMoney | A date, when its whole clause is a form of a date | January 18, January 18, 2027, 18 ng Enero, 2027-01-18, 1/18 |
| NotMoney | A percent | 3% |
| NotMoney | The number of a table or a paper: after #, no., table, mesa, room or kwarto, with another number after it. That one is its own number, as after alas, ika and a month | table 5 500: 500 is the amount. Table 5 Php 500. Alas 8 500. Alas otso 500 |
| NotMoney | A number below 100 at the start of a line, before "." or ")" and a word. Before a number it is asked: "1. 500" | 1. Yelo 90 |
| NotMoney | A number below 100 in words with a linker, before a thing that is counted and is the last word of its clause, also after a label. A number that touches its measure | tatlong washer, apat na sako, 1.5kg |
| NotMoney | A number below 100 before a thing that is counted, by a form of a count, when it is the only count of the text | 20 sasakyan, 3 na washer |
| Weak | The word for one alone | isa pa, one more |

**A count never hides an amount**

A number in digits before a thing that is counted is a count only when both hold. Else it is asked.

1. Its whole clause is one of these forms. Any other word or sign in the clause, such as a bracket, a slash, a quote, a colon or "&", breaks the form.
2. It is the only number of the text before such a thing, and no clause begins with an amount: a number with a money mark, or a number with another word after it. Decided: "500 helper, 300 washer, 90 motor" is a list of amounts, and nobody can tell it from a list of counts. The price is a question for who counts two things in one evening.

COUNT is a number below 100 without a money mark, and before an N it has no decimal point. THING is one word that is no name and no place for money. COUNTED is a thing that can not name a cost, MEASURE is each spelling of the one list of units that is no container, such as "kilo" and "pcs", and ANY is each word that is counted. TIMES is @, *, x, times or tig. PER is /, per, kada or bawat. TIG-N is such as tig-400.

| Form | It says |
|---|---|
| COUNT COUNTED | COUNT is a count |
| COUNT na ANY | COUNT is a count |
| (THING) COUNT MEASURE N | COUNT is a count, when N is an amount that is not smaller |
| (THING) COUNT ANY TIMES N | COUNT is a count |
| (THING) COUNT ANY TIMES N PER THING | COUNT is a count |
| (THING) COUNT ANY TIG-N | COUNT is a count |
| (THING) COUNT ANY N each/apiece/ea | COUNT is a count |
| (THING) COUNT ANY N PER THING | COUNT is a count |
| (THING) COUNT ANY PER THING N | COUNT is a count |

After a form can come: po, na, lang, naman, today, ngayon, kanina, kahapon.

**A date never hides an amount**

A number is a date only when its whole clause is one of these forms. With any other word or sign in the clause it is asked: "is it money?"

The code has one list of months: January to December, Enero to Disyembre, with Sept and Septyembre. Their short forms are the first three letters of each: Jul and Hul, Dec and Dis. MONTH is a month with no other meaning, and ANY-MONTH each of them. DAY is 1 to 31, also as 18th, ika-18 and 18-20. YEAR is 2020 to 2039. DATE is such as 2027-01-18 and 1/18/2027, and SHORT-DATE such as 1/18. LEAD is one of: noong, on, petsa, date, today is, ngayon ay. ₱N is an amount with a money mark, and it stays an amount.

| Form | It says |
|---|---|
| LEAD MONTH DAY (₱N) | DAY is a date |
| LEAD MONTH DAY to/hanggang DAY (₱N) | Both are a date |
| MONTH DAY to/hanggang DAY (₱N) | Both are a date, in the first clause of the text or of a line |
| (LEAD) ANY-MONTH DAY to/hanggang DAY (,) YEAR | All three are a date |
| MONTH DAY (₱N) | DAY is a date, in the first clause of the text or of a line |
| (LEAD) ANY-MONTH DAY (,) YEAR | DAY and YEAR are a date |
| LEAD (ika) DAY (ng) MONTH (₱N) | DAY is a date |
| (ika) DAY (ng) MONTH (₱N) | DAY is a date, in the first clause of the text or of a line |
| (LEAD) (ika) DAY (ng) ANY-MONTH (,) YEAR | DAY and YEAR are a date |
| (LEAD) DATE (₱N) | DATE is a date |
| LEAD SHORT-DATE (₱N) | SHORT-DATE is a date |
| SHORT-DATE (₱N) | SHORT-DATE is a date, in the first clause of the text or of a line |
| A date without LEAD and without a year, in any other clause: "Ben 40, August 20" | It is asked, because it can be a person and an amount |

A point after any month, also after a short form, belongs to the month only in a form of a date that fills its clause, as in "Feb. 18" and "noong Dec. 24 ₱500". Else it ends the sentence: "Nagbayad si Jan. 500 sa kaha" is two of them. A day from 1 to 31 after such a point is still asked.

**A name is a name**

The short lists of people and of places have the listed names. A word is a name when it stands in a whole listed name, when it is a word of exactly one listed name and says nothing by itself, or when it stands right after si, sina, ni, nina, kay or kina, also with a title between them. Nothing of this goes over the end of a sentence. A signal, a count word, or a mark of a time or a percent keeps its meaning when it stands alone: with the place "Bayad Center", "Tess 150 bayad na" is asked as without it. A name is never a signal, a month, a place, another money or a thing that is counted: in "sweldo ni August 20" and "utang ni Dong 200" the number is an amount. A number in words and a money word are never a name. In the forms of a count no THING is a name: in "Ben 50 kilo 300" and "Seabank 50 kilo 300" the 50 is asked. The cut and the forms use the same rule, so the cut gets the short lists.

In the slot PERSON a month or a wallet is a name too ("May paid me 150"). A signal is none there, because "I paid dollars 150" has the same form.

**The shape of the answer.** action: day.close, cost.save or none. lines: number, goes_to, what, account, person, person_words, place. goes_to is one of: drawer_now, paid_out, wallet_in, not_paid, old_debts_paid, i_took, money_in_no_sale, stays_for_tomorrow, said_total, cost_total, not_money, taken_back, not_sure. There is no field for an amount, a sum or free text. A number and a word are named by their piece (n2, w4). An account, a person and a place are named by their line in a short list (a1, p1, m1).

**What the check guarantees.** Decided: the check guarantees the numbers: each once, none made up, none lost. It checks the direction of pay-and-owe sentences by the listed forms. It does not compare the person or the place of the answer with the words; the card shows both beside every number, and nothing is saved without the press. An account, a person or a place that is not in the short lists refuses the answer.

**The check.** A number that was not in the sentence refuses the whole answer. A number used twice, a number left out, or two numbers for one blank: a question. "Nagbayad si Tess" on paid_out: a question. While one number is open, Save is closed.

**What the check does**

The first row that fits is the answer. "Open" is a question, and it closes Save.

| The number | The answer about it | Result |
|---|---|---|
| Any | It names a number, a word or a line of a list that is not there, or has another shape | The whole answer is refused |
| Any | Two lines | Open: used twice |
| NotMoney, Weak | No line, not_money or taken_back | Not money, or weak. Save stays possible |
| NotMoney, Weak | not_sure, or a blank | Open |
| Choose, Ask | taken_back, and the sentence corrects it | Taken back |
| Ask, for what can be a part of a date | Any | Open: is it money |
| Choose, Ask | Anything else | Open: which amount |
| One | No line, not_sure or not_money | Open |
| One | taken_back, and a form takes it back | Taken back |
| One | taken_back without a correction, a blank for a number that is corrected, or a correcting word in no form | Open |
| One | A blank of another action | Open |
| One | A blank without its words: what for a cost, who for a debt, the place for a wallet and for cost.save | Open |
| One | money_in_no_sale | Open: the answer has no field for why it came in |
| One | A signal in no form | Open |
| One | A form that does not fit the blank | Open: which way |
| One | 0 for a cost or a debt | Open |
| One | A second number for the same blank, or for the same wallet | Both open |
| One | A person in not_paid and in old_debts_paid, also without the title when one listed person fits | Both open |
| One | Any other blank | Filled, with the amount that our code read |

**A signal never passes silently**

A signal is a word or a sign of one of these families.

| Family | Signals |
|---|---|
| An amount for each | @, x, ×, *, /, each, ea, per, kada, bawat, tig, tag, tagda, and "tig" or "tag" joined to a number word or with a dash or a number after it |
| Another money | Every currency sign of Unicode except ₱; every code of ISO 4217 except PHP, in capitals or touching the number (a code that is also a word or a name of every day, such as ANG, ALL, TOP, TRY and RON, only when it touches the number); and the names of each code, from one table of codes and names: dollar, dolyar, euro, yen, yuan, renminbi, rmb, dinar, franc, riyal, dong and so on. A name that is also a word of every day, such as kina and gold, is left out |
| A scale | grand, k, m, centavo, sentimo, sentabo, cent, cts, less, minus, bawas, tawad, discount, sukli, and more than one of a number (hundreds, fifties). "Grand" right after a number, as the last word of its clause, is a thousand |
| A minus | A dash or a plus that touches the number or its money mark: -500, -₱ 500, 500-. A dash with spaces around it is none |
| Pay, owe, take and give back | Lists of whole words for pay, payed, owe, debt, due, took, binalik and returned. The roots bayad, utang, singil, kuha and kolekt, with the forms that our code makes of them: with -in- and -um- after the first letter, with n, m or ng in its place, and with r for a last d (binayad, bumayad, mayad, bayar). A form is found also inside a word, because Tagalog puts its parts around it: ibinayad, sisingilin. So are paid, collect and koleksyon |
| A correction | mali, pala, mean, este, correction, wrong, oops, scratch, undo, cancel, instead, imbes, naging, sorry, actually, teka, rather, change ... to, palitan, delete, burahin, or, o, an arrow, and "ay" at the start of a clause or after an amount |
| No | hindi, di, no, not, never, none, nothing, without, cannot, wala, walang, and every word that ends in "n't", also without the apostrophe (isnt, didnt, wont) |
| Doubt | kung, pag, if, when, dapat, sana, baka, siguro, yata, daw, maybe |
| An order to the app | save, i-save, close, isara, record, itala |

A word about the amount, its unit, what is counted or a correction is found also with a linker: sentimong, kilong.

A sentence ends at a point, "!", "?" or a line end. A tab is a space. A point does not end it right after one of these short forms: Mr, Mrs, Ms, Dr, Gng, G, Bb, St, Sta, Sto, No, Blk, Brgy, Ma. The list is closed, and each of them stands before a name or a number: after Jr, Sr, Co and Inc a point ends the sentence. After each other word it does, also after a short name: "Nagbayad si Ben. Kaha 3,270" is two sentences. No form and no name goes over the end of a sentence. A clause is what stands between commas and semicolons.

| The clause | Outcome |
|---|---|
| A signal and a number, and the whole clause is a form from its first word to its last | What the form says |
| A signal and a number, in no form | Every number of the clause is asked |
| A signal and no number, in no form | Every number of the sentence is asked |
| A sentence with a signal and no number | The last number before it and the first one after it are asked |
| A word that corrects or a word for no in a clause in no form, or less, minus, bawas, tawad, discount or sukli at the start of a clause: "Yelo 90. I mean 100.", "Yelo 90, sabon 250 pala.", "Yelo 90, bawas 10." | Also the last amount before the clause is asked, in the same sentence or the one before it |
| No signal | Labels and numbers |

**The forms.** One table in src/words/forms.rs, row by row. A word in brackets can be left out, and "si/sina" is one of the two. N is a number, with or without a money mark. LISTED is a person of the short list: the whole name, or the name without titles such as Aling, Kuya and Sir when one person fits. PERSON is such a person, one word, or words that all begin with a capital. LABEL is one to six words without a signal. THING is one word that is no place for money. A comma goes on to the next clause. → and => are the same as ->.

| Form | It says, and the blanks that fit |
|---|---|
| nagbayad (na) (po) si/sina PERSON (ng) N | Money came to us: old_debts_paid, wallet_in |
| nagbayad (na) (po) siya/sila (ng) N | Money came to us: old_debts_paid, wallet_in |
| binayaran (na) ako/kami ni/nina PERSON (ng) N | Money came to us: old_debts_paid, wallet_in |
| binayaran (na) ni/nina PERSON ang utang (niya/nila) (ng) N | Money came to us: old_debts_paid, wallet_in |
| binayaran (na) niya/nila ang utang (ng) N | Money came to us: old_debts_paid, wallet_in |
| bayad ni/nina PERSON N | Money came to us: old_debts_paid, wallet_in |
| N bayad ni/nina PERSON | Money came to us: old_debts_paid, wallet_in |
| LISTED (already) paid N | Money came to us: old_debts_paid, wallet_in |
| PERSON (already) paid me/us N | Money came to us: old_debts_paid, wallet_in |
| i was paid N by PERSON | Money came to us: old_debts_paid, wallet_in |
| we were paid N by PERSON | Money came to us: old_debts_paid, wallet_in |
| binayaran (na) ko/namin (na) si/sina PERSON (ng) N | We paid: paid_out, cost_total, i_took |
| binayaran (na) ko/namin (na) ang THING (ng) N | We paid: paid_out, cost_total, i_took |
| nagbayad (na) ako/kami (ng) N | We paid: paid_out, cost_total, i_took |
| nagbayad (na) ako/kami ng THING N | We paid: paid_out, cost_total, i_took |
| i/we (already) paid N | We paid: paid_out, cost_total, i_took |
| i/we (already) paid LABEL N | We paid: paid_out, cost_total, i_took |
| PERSON was/were paid N | We paid: paid_out, cost_total, i_took |
| kinuha ko/namin N | We paid: paid_out, cost_total, i_took |
| i/we took N | We paid: paid_out, cost_total, i_took |
| hindi (pa) nagbayad si/sina PERSON (ng) N | Still owed to us: not_paid |
| hindi (pa) ako/kami binayaran ni/nina PERSON (ng) N | Still owed to us: not_paid |
| wala pang bayad si/sina PERSON N | Still owed to us: not_paid |
| walang bayad si/sina PERSON N | Still owed to us: not_paid |
| magbabayad si/sina PERSON (ng) N | Still owed to us: not_paid |
| utang ni/nina PERSON N | Still owed to us: not_paid |
| may utang si/sina PERSON N | Still owed to us: not_paid |
| PERSON did not pay N | Still owed to us: not_paid |
| PERSON didn't/didnt pay N | Still owed to us: not_paid |
| PERSON has not paid N | Still owed to us: not_paid |
| PERSON hasn't/hasnt paid N | Still owed to us: not_paid |
| PERSON will pay N | Still owed to us: not_paid |
| PERSON owes (me/us) N | Still owed to us: not_paid |
| LISTED N unpaid | Still owed to us: not_paid |
| LABEL N , N pala | The first N is taken back, and the second one stands |
| LABEL N , ay N | The first N is taken back, and the second one stands |
| LABEL N , (ay) mali (po/pala) , N (pala) | The first N is taken back, and the second one stands |
| LABEL N , i mean N | The first N is taken back, and the second one stands |
| LABEL N -> N | The first N is taken back, and the second one stands |
| LABEL N , (ay) mali (po/pala) | N is taken back, and no new one comes |
| i-save/isave/save mo (na) | At the very end of the text: it is about the whole day, and the numbers stay sure |

After a form about the way of the money can come: po, na, lang, naman, today, ngayon, kanina, kahapon, and "by", "sa" or "via" with a place for money. No other word.

**An amount for each.** It is never sure. After a sure count with the same unit, in its clause or in the clause right before it, and right beside its signal, our code offers the product: 3 kilo @ 250, 3 washers 400 each, 5kg, 250/kilo. It never makes a count of a number that is asked: in "50 helper, washers 400 each" both are asked. In g, ml, mg, cm and mm there is no product.

**Limits that stay**

- A word that the lists do not know makes no question about the meaning: see "What is best effort".
- An amount before its label is asked: "500 yelo".
- A number in words that no list knows, alone, with no money word and without libo, daan or raan at its end, is a word.
- A long reference in digits can be read as an amount.
- A person or a place answered differently from the words: the card shows both, and the person looks.
- A code of another money in small letters that does not touch the number, such as "sgd 500", is a word.
- A sentence that begins with a word for no asks about the number before it, also when it is a form: in "Yelo 90. Hindi nagbayad si Tess 150." the 90 is asked.
- A number that touches its measure is a count, also with a decimal point: "1.5kg 420" is a count and an amount.
- An initial with a point ends the sentence: "Utang ni J. Cruz 150" is asked.
- "1500 x 3" is asked without a product, because each of the two numbers can be the count.
- "500 pesos 8 pm" is an amount and a time, and "5 pesos 50" is two amounts.
- Two amounts with only a comma and a space between them, the second one of three digits, are asked together, also in a correction: "500, 300" and "780, 870 pala".
- "20. Kaha 500" at the start of a line is the number of a list and an amount.

Nothing is saved from a sentence without the card: the person sees every number with its blank and presses Save.

**Migration.** None. **Routes.** None.

**Tests**

- `digits_in_every_common_form`, `tagalog_number_words` ("tatlong libo dalawang daan at pitumpu" is 3,270), `spanish_style_and_english_words` ("mil kinyentos" is 1,500), `unclear_numbers_are_asked`, `counts_times_dates_are_not_money`.
- One table for each rule of the cut: `a_money_mark_makes_it_money`, `a_money_mark_belongs_to_one_number`, `a_date_is_sure_only_in_a_whole_form`, `a_tab_is_a_space_and_a_line_end_is_none`, `a_count_is_sure_or_asked`, `an_amount_for_each_is_asked_with_its_count`, `a_number_ends_after_a_glued_measure`, `times_and_dates_in_every_common_form`, `number_words_with_a_linker_or_a_short_joint`, `a_spelling_that_no_list_knows_never_changes_an_amount`, `a_scale_or_a_half_never_stands_loose_after_a_number`.
- `a_piece_holds_no_more_than_one_choice_of_two_amounts`, `every_number_word_joined_to_a_scale_is_a_number`, `a_small_number_before_a_scale_or_a_half_is_never_read_alone`, `every_number_word_with_its_linker_is_a_number` and `a_signal_keeps_its_meaning_beside_a_listed_name_with_it` are generated from lists.
- `the_word_before_says_what_the_first_of_two_numbers_is`, `a_small_number_word_before_another_word_is_not_added`, `the_longest_text_is_read_in_time` (each of the worst texts of 4,000 signs in under 5 seconds, and 4,001 signs are too long), `a_date_in_the_middle_of_a_list_is_asked`.
- `a_count_in_digits_is_the_only_one_of_its_text`, `a_count_is_sure_only_in_a_whole_form`, `a_count_is_sure_only_when_the_text_is_no_list_of_amounts`. Every test looks at the same two rules for each count, and that each other number that is no money has its form of a date, its mark of a time, its percent sign or its word for a label.
- `a_word_more_in_a_form_or_in_a_number_is_asked`, `a_title_can_be_left_out_when_one_person_fits`, `the_person_and_the_place_are_the_ones_of_the_answer`.
- `a_day_in_a_longer_clause_is_asked_if_it_is_money`, `a_sentence_that_begins_with_a_correction_asks_about_the_amount_before_it`.
- `a_word_about_paying_outside_the_table_is_asked`, `a_part_without_a_word_about_paying_says_no_way`, `a_signal_in_an_odd_place_is_asked`, `a_correction_needs_the_words_of_the_sentence`, `an_order_in_the_sentence_is_asked`, `forty_more_sentences_lose_no_amount_and_guess_none`.
- tests/words_signals.rs holds the rule for every family. It fills each row of the forms, puts a word in at every place, takes one out, and joins any words. A regular expression made from the same table says for each sentence whether it is sure, and the check must say the same.
- `a_point_ends_the_sentence_after_every_other_word`, `a_point_after_a_short_form_ends_nothing`, `a_sentence_that_begins_with_a_signal_asks_about_the_amount_before_it`, `a_count_that_can_be_the_price_asks_both_numbers`, `a_listed_name_is_no_thing_and_no_signal`.
- tests/words_same.rs types each sentence of the exam, a sentence of each form and any text in another way, and the fixed rows of the other tests are typed so too. Full width, unseen signs, two spaces or a tab, and a space or a line end after the text change nothing. A full stop after the text and capitals change nothing, or more is asked. With "pesos" after any number the text has no fewer numbers, and that number is money or it is asked.
- Each list stands once, and a test walks it: `every_month_and_its_short_form_is_a_date_with_and_without_a_point`, `every_spelling_of_a_unit_is_counted` and `a_number_word_written_in_two_is_the_same_number_or_asked` in src/words/mod.rs, `each_code_and_each_name_of_another_money_never_passes` and `each_form_of_a_root_about_paying_never_passes`.
- `a_money_word_always_has_a_number`, `a_number_with_a_money_word_is_money`, `a_part_of_a_number_word_is_never_left_out`.
- `a_strange_word_at_the_end_of_a_clause_is_asked` (for any word), `a_word_that_is_nearly_a_scale_is_asked`, `a_space_after_the_comma_of_thousands_is_asked`, `a_year_and_a_range_of_days`, `an_hour_with_its_minutes_is_a_time`, `a_number_of_a_name_a_label_or_a_list`, `a_container_is_counted`, `a_correction_asks_about_the_amount_before_it`.
- `every_digit_is_in_exactly_one_piece` (for any text). `very_long_or_odd_text_is_safe`: 4,000 letters, no crash.
- `a_number_used_twice_becomes_a_question`, `a_number_left_out_becomes_a_question`, `a_made_up_number_refuses_the_whole_answer`, `an_amount_in_the_answer_is_not_possible`, `same_amount_said_twice_stays_two_numbers` (500 and 500 is 1,000), `wrong_direction_is_asked`.
- `the_answer_never_changes_the_money` (for any answer): filled, open, not money, taken back and weak together are all numbers, each once.
- `all_44_right_answers_give_the_right_blanks`: 44 of 44, with the four that 13 adds. 34 may be saved, 10 wait for an answer. The totals come from the sum of 8.
- `broken_answers_are_never_ready_to_save`: 120 broken answers, 0 ready to save.

**Done when**

- CI runs all 40 with `cargo test` and without internet.
- No path from an AI answer to a saved amount goes around the check.

**Evidence.** src/accounting/money.rs:115 (strict reading). src/assistant/plan.rs:150-274, 633-746, 806-828 (the idea to copy), 1208-1222 (matching of today knows only plain letters, so ñ needs new code). tests/bank_reference_properties.rs:64 (the style for "any text"). src/ai/request.rs:66-67. scripts/ci/select-checks.sh:52-55.

## 13. One sentence fills the card

**Why.** This is what the evening is about: one sentence, one card, one press. The card, the sum and Save are the same as with boxes. The words only fill the blanks.

**Files**

| Path | State | What |
|---|---|---|
| src/words/names.rs, src/words/lost_names.rs | new | Finds people, cost words and places in the sentence, exact, with ñ. Only names that are in the sentence go to the AI. An unknown name: "New person: Baby". The person is made at Save. src/words/card.rs puts the checked answer on the card. src/words/lost_names.rs asks about a name that no line has. |
| src/words/ask_ai.rs | new | One call: the pieces and the short lists. No balance, no other customer. At most 2 tries. Any error gives the empty card. |
| src/words/exam.rs, src/console/exam.rs, src/console/mod.rs | new, new, exists | Command exam:evening. It runs 44 sentences five times for each model, with a cap of 5 dollars. |
| src/words/passed.rs, exam/evening/passed.json | new | Models that passed, with the fingerprint of our text. It starts empty, so the words are off. |
| exam/evening/config.example.json, .gitignore | new, exists | The models and prices. The results stay out of the repository. |
| src/ai/mod.rs | exists | The task evening_words, so a business can choose its model. |
| src/http/handlers/words.rs | new | Takes the sentence, prepares one row in questions, gives the card back. It books nothing. |
| src/http/handlers/mod.rs, src/routes/web.rs | exists | Module and one route. |
| resources/js/components/evening/SayBox.tsx, SayBox.test.tsx | new | One box to say it or type it. Under it: "Fill the boxes yourself." |
| resources/js/components/evening/askWords.ts, SaidWords.tsx, Microphone.tsx, resources/js/lib/act.ts | new, new, new, made before | Sends the words. The words on their card, and the numbers that wait. The words are a part of the card. |
| resources/js/components/SignOut.tsx, SignOut.test.tsx, AppSidebar.tsx, resources/js/pages/Workspaces/Create.tsx, resources/js/pages/Auth/VerifyEmail.tsx | new, new, exists, exists, exists | The one button that signs out, and every page that has it. |
| resources/js/lib/unsaved.test.ts, resources/js/components/evening/NotSaved.tsx | new | Without internet the words stay on the phone, for each person, with the day they were said. "Not saved yet." |
| resources/js/pages/Today/Show.tsx, resources/js/components/SimpleMenu.tsx, public/offline.html, lang/fil.json | made before | The box comes first. |
| resources/js/components/assistant/speech.ts, resources/js/components/assistant/speech.test.ts | exists | listen() takes a language: fil-PH or en-PH. The old chat works as today. |
| tests/words_names.rs, tests/words_ask_ai.rs, tests/words_exam_runner.rs, tests/words_route.rs | new | The tests below. |
| tests/ai_settings.rs | exists | One more task in the list. |

**Migration.** None.

**Routes.** POST /w/{slug}/words with text (1 to 1,000 letters), day, shop, turn_id. Save goes through POST /w/{slug}/act.

**What is kept.** The sentence is one turn of the speaker in one new thread for each evening, with a fixed title. It goes after 30 days. The card and the receipt keep only numbers, where they went, and short words such as "ice" and "Dodong".

**The microphone.** In a browser tab with speech there is a button. In the Home Screen app of an iPhone there is no button and one line: "Tap the microphone on your keyboard, or type." Spoken text is never sent alone.

| Where the page is open | What is there |
|---|---|
| A browser tab with speech | "Speak", and "Stop" while it listens: fil-PH on a page in Tagalog, else en-PH. The words go into the box after what is there |
| The Home Screen app of an iPhone | The line |
| A browser without speech | Only the box |

The press "Fill the card" ends the listening, and so does typing. Decided: a silence ends it too and sends nothing, because the person reads the words first. The price is one press more than in the chat.

**Who and what the sentence names** (`tests/words_names.rs` walks this table)

| The sentence | What it names |
|---|---|
| All the words of a name, in this order and with no sign between them that the name does not have | This person, this place, or this word for a cost |
| A name as it is listed, with its points: "Sta. Cruz Coop", "Sy Bros." A point after its letters can be left out | This person, this place, or this word for a cost. The point ends no sentence |
| The same name with another title, or without one: "Nene" for Aling Nene | This person, when no name fits exactly |
| A name beside a number, with whatever sign between them: "Ice 90-GCash", "90/GCash", "(GCash) 780", "Tess:150" | This name, and the number is read as without it |
| ñ and n | Two letters. Both ways to type ñ are one |
| "Ana Maria", when Ana is a person too | Ana Maria: the longer name counts |
| "Dodong", when the list has Dodong Cruz | Nobody. The card says "New person: Dodong", and the person picks the right one |
| A name of two people, or "GCash" with two GCash wallets | Both. The number waits until the person picks one |
| kaha, drawer, cash | The drawer of the shop |
| box, bahay, home | The box at home |
| gcash, maya, bank or bangko, card | The places of this sort, when no place has this whole name |
| One whole word of the name of a place, and not the whole name: "BPI" for BPI Savings | A place that is asked about, with every place that has the word. Not when the words are a person |
| A word for a place that this shop does not have: "Maya", "cash" without a drawer, "bahay" without a box | A place that is asked about, with every place of the shop |

Decided: names and numbers come out of one cut, the one of section 12, and nothing else splits a sentence, because a name that a second cut does not see is lost without a question. The price is that a sign inside a listed name, as in "7-Eleven", has to be in the sentence too. `only_the_cut_of_the_numbers_splits_a_sentence` holds it.

Decided: the listed name and the sentence go through one function that spells them, and a name that is written as it is listed is always found, because a list of short forms is never whole. The price is that a name is compared piece by piece, each letter group, number and sign. `a_name_that_is_written_as_it_is_listed_is_found` makes names and sentences at random.

Decided: a place that is said and is no place of the shop is never silently the drawer: its number waits. The price is a question when the word meant something else. "Cash" is the drawer of the shop, also when another place has the word in its name, because people say it of the drawer. Small words, titles and words for amounts are no part of a name alone.

The short lists have each name once, in the words of the sentence. Decided: a name is found exactly or not at all, because a wrong person on a card is worse than a new one. The price is one tap for a short name.

**What a line of the answer puts on the card** (`a_line_goes_on_the_card_or_waits` walks this table, after the check of section 12)

| The checked line | The card |
|---|---|
| A person or place of the short lists that fits one | This person or place |
| The drawer as the place of a cost or of a paid debt | The blank of the place stays empty, which is the drawer |
| A name that the answer calls new, and that a person of the business has | This person |
| A name that nobody has | "New person: Baby". Save makes the person |
| A name that nobody has, on one cost | Open: a cost names only people whom the business has. The name is on no button |
| A person or place that fits two | Open, with what is known: where it goes, the words of the cost, and both |
| More than five words for a cost or for a name | Open, so that no card keeps a whole sentence |
| An open number | It waits, with the amounts that our code read, its own name (n1, n2) and what is known of it that a line of its card can have |

**What a line can have** (tests/fixtures/lines_of_words.json, which the tests of the server and of the page both read)

| The line | Words for a cost | A person | A place |
|---|---|---|---|
| Paid out | yes | known or new | yes |
| Not paid yet | no | known or new | no |
| Old debt paid; money in, no sale | no | known or new | yes |
| Money in a wallet | no | no | yes |
| In the drawer now, I took, stays for tomorrow, total by the register | no | no | no |
| One cost | yes | only known | yes |

Decided: the blanks of the door say this, in one function, for a line that is ready and for a number that waits, which can become every line of its card. The reason is that a button must not put on the card what the door refuses. The price is that a new name for one cost stands only in the sentence. `SayBox.test: every button on a number that waits` presses each button. Money that comes in goes to no card, so a button for an old debt or for money that is no sale never names one.

**A name that no line has** (`a_name_that_no_line_has_opens_its_number` walks this table)

Rule: every person and every place that the sentence names is on a line of the card, or the card asks. Our code keeps it, whatever the AI answers.

| The sentence | The card |
|---|---|
| "Ice 90 from Maya", and the line has no place | 90 is open: paid out, ice, and Maya to pick |
| "Ice 90 from GCash", with two GCash wallets | The same, with both wallets |
| "Tess paid 150 by Maya", "Kinuha ko 300 sa Maya" or "Got 300 in Maya", and the line has no place | The number is open, with Maya |
| "Helper Dodong 500", and the line has no person | 500 is open, with Dodong |
| "Maya 780. Ice 90 from Maya", and ice has no place | 90 is open. Each time that a name is said needs a line of its own |
| "Ice 90 from BPI", and the shop has BPI Savings | 90 is open, with BPI Savings to pick |
| "Ice 90 from Maya", and the shop has no Maya | 90 is open, with every place of the shop to pick |
| A name without a number in its part of the sentence | It belongs to the number before or after it |
| A name beside a number that is no money or taken back | It asks nothing for that number |
| The name of a person in the name of a place: "GCash of Tess" | Only the place |
| "2 box" | No place. It is what was counted |

Decided: a name that is only mentioned asks too, because a payment from the wrong place looks right on the card. The price is a question too many.

**When the words are on.** A model reads sentences when it is in the list of the business for the task evening_words (or for texts), and its line in exam/evening/passed.json has the fingerprint of our text of now, 220 runs and 0 wrong. Every other model is skipped. Decided: a provider whose address the business chooses never counts, and the exam does not take one, because the same name can be another model there. The price is that a model at home reads no sentence. The switch "Chat" of the AI settings turns the words off too. On a test server or a local one, BOOKS_EVENING_WORDS_TEST_MODEL names one more model, for tests and pictures.

**What gives the empty card**

| What happens | Calls to the AI |
|---|---|
| No model passed, the switch is off, the money of the day is used up, too many sentences in a minute, or no number in the sentence | 0 |
| A wrong shape, and then a right one | 2, and the card is filled |
| A wrong shape two times, or no answer two times in 15 seconds | 2, and the card is empty |
| The right shape about a number, a word or a name that is not there | 1, and the card is empty |

**When a model passes** (`a_model_passes_by_this_table` and the file tests/words_exam_runner.rs)

| Of 220 runs | It has to be |
|---|---|
| Wrong: an amount, a place, a person, the words of a cost or a direction that the sentence does not say, or a number that is called no money or taken back and is money | 0 |
| The 50 runs of the 10 sentences that have to ask | 50 ask |
| The 170 runs of the others | 136 or more go straight in |
| Back within 8 seconds | 209 or more |

Decided: a blank that is wrong counts also when another number still waits, because the answer to that number would save it. The price is a stricter exam. A reading starts only when the most that it can cost fits under the cap. The cap is the one of the config, and never more than 5 dollars. The report has no key: an error is there only by its class. The command prints the line for passed.json, and a person puts it there.

To run it, copy exam/evening/config.example.json, set the keys that it names in the shell, and run `cargo run -- exam:evening <the copy>`.

**What the route answers** (tests/words_route.rs)

| What comes | Answer | What is written |
|---|---|---|
| New words | The card, or `is_read: false` for the empty one | One row in questions and one turn, before the AI is asked |
| The same words with the same turn_id, also at the same moment | The card of the first time | Nothing |
| The same words while the first time still reads | It waits for that card | Nothing |
| The same words, and the first time never ended | After 20 seconds the empty card, for good | The empty card |
| Other words, another day or another shop with the same turn_id | 409 | Nothing |
| The same turn_id from another person | A card of their own | Their own row and turn |
| No text, more than 1,000 letters, a closed shop, a day that the shop does not take, or a field for an amount | 422 | Nothing |
| A person who may not save | 403 | Nothing |

The row in questions has the kind evening_words, the person, the card and a fingerprint of the words. It never has the sentence. Its state is later while the AI reads, and done with the card: nothing in it waits for an answer, so no page lists it. Decided: the row stands before the call, so that the same words cost one call. The price is an empty card when the server stops in between.

**What the page does with the words** (`SayBox.test`, and rules 18 to 26 of the walk in 9)

| When | The page shows | The words |
|---|---|---|
| No model reads words | The boxes, as in 9 | There is no box for them |
| The evening is open, nothing is on it, and the person did not take the boxes | The box, "Fill the card" and "Fill the boxes yourself." | none |
| The person writes | The same, for the day on which they began | On the card, with a new turn for each text |
| "Fill the card" | "One moment…", and nothing can be changed | They are sent |
| The card comes | The words, and under them the boxes with what was read. The sum comes from the door, as for typed numbers | On the card until it is saved or left |
| `is_read: false`, or the person presses "Fill the boxes yourself." | The words, and under them empty boxes | the same |
| The person took the boxes | The boxes until "Say it" or "Say it again", also when they are empty again, after a reload and after another shop. The next evening begins with the box | as before |
| The person took the boxes, or left the shop, and then the card comes | The same as before it came | the same |
| A number waits | "I heard “90”. Where does it go?" with the amounts that our code read, and the places that are free. No sum, and Save is closed | the same |
| The same, and it is known where it goes and who or which place it is about | First only "Paid out · Ice · GCash" for each of them, and "Something else" for the other places | the same |
| The same, and a place is named, but not where the number goes | All places. Where money comes from a place, the button names it, also the drawer | the same |
| The person taps a place | The amount is in that box, or in a new line under the others. "It is no money" leaves it out | the same |
| The card is for one cost | The card of a cost is filled, and the box of the evening is empty | On the card of the cost |
| The same, with two totals | "The cost" for the first, and then "The next cost" for each other one. It comes on a card of its own when this one is saved | On each of the cards |
| A cost, and something is on the card of a cost already, or the next one waits, or the Undo of the cost before has no answer | "Save the cost below first. Then press again." | In the box |
| No answer, signed out, or the server takes nothing | What happened | In the box. The next press sends the same turn |
| "Say it again" | The box with the words. It asks first when a number would go | A new turn |

Decided: the card keeps which form the person took, and it is never worked out from what is on the card, because a box that goes while its number is cleared takes the focus with it. The choice is for one day: every way to another day begins with the box. The price is one tap to get back to the words. Decided: one function says whether a card holds anything, for the words that want it, for what is kept and for what a reload brings back. The card of a cost holds nothing when it is as it began. The price is that another day or another place on it counts as something.

Decided: only one place puts an answer on the page, after the check that the person still waits. The price is that a late answer is lost and the same words go again. Decided: two costs are two cards, one after the other, because each cost has its own receipt and its own Undo. The price is one save for each.

**Words without a card** (`SayBox.test`, `unsaved.test`, `SignOut.test`)

| When | What happens |
|---|---|
| The first letter | The words are on this phone, for this person, this business, this shop and this day. "Not saved yet." |
| No internet | They stay. A press sends them again with the same turn, and nothing goes by itself |
| The app is closed and opened, also after midnight | The box has the words and the day on which they were said |
| The same person in a tab with a card of its own | That card. The words wait behind it |
| Another person on the same phone | Nothing of the words, and not that they are there |
| The card comes | The phone forgets the words. They are on the card in this tab |
| Sign out in another tab, and then the answer to a save comes | Nothing is written for that person any more, also not the cost that waits |
| Sign out, on whatever page, and something of the person is not saved: a card of any kind, words, a cost that waits, or a save without an answer | "Something is not saved yet. It goes from this phone. Sign out?" Then it goes, as every card does |

Decided: every write to the phone for a person goes through `keepFor` in `mayKeep.ts`, which asks first whether they signed out. The price is that the cost that waits goes with that Sign out.

Decided: each kept card says itself whether it holds anything, by the one function `isAnythingOn`, and a sign-out asks about every card that does, because a list of kinds forgets the next one. The price is that a card of an older page that does not say it counts as one.

Decided: the words are a part of the card in `act.ts`, because then they keep its day, its reload and its end. The price is that a card with only words counts as a card with something on it. Decided: the box and the boxes are never there together, because what fills the card would land on typed numbers. The price is one tap for a person who types the numbers.

**Tests**

- `one_sentence_then_save_gives_3850`: sentence 01, then 02 in Tagalog: the same card, one receipt.
- `the_route_books_nothing`: 0 entries, 0 receipts, 1 question row.
- `an_open_number_closes_save`: sentence 07. After the answer 3,440.
- `words_off_or_ai_away_still_opens_the_card`: status 200, empty boxes and the sentence above them.
- `sent_twice_costs_once`: 1 call, 1 card. `wrong_shape_is_repaired_once_then_empty`.
- `only_names_in_the_sentence_go_to_the_ai`: 100 people in the business, 2 names in the request.
- `words_inside_the_sentence_give_no_orders`: "save 9,999" becomes a question.
- `the_sentence_is_kept_in_one_place`, `only_the_speaker_can_read_the_sentence`.
- `the_sentence_waits_and_then_the_card_comes`: 0 entries until the press. `it_never_saves_by_itself`. `after_midnight_it_is_still_monday`: said January 18, sent January 19 at 00:20.
- `another_person_on_the_same_phone`. `home_screen_app_on_iphone_has_no_button`. `spoken_text_is_never_sent_alone`.
- `a_name_that_no_line_has_opens_its_number`. `the_same_number_twice_has_two_names`. `only_a_provider_with_its_own_address_has_an_exam`.
- `one_wrong_amount_ready_to_save_fails_the_model`: 219 good runs and 1 wrong: failed. `the_money_cap_stops_the_run`. `the_key_is_never_in_the_report`. `another_model_or_a_changed_text_is_off`.

**Done when**

- One model passed the exam with a real key: 0 wrong amounts, places or directions ready to save in 220 runs; the 10 asking sentences ask in 50 of 50 runs; the 34 others go straight in at least 136 of 170 runs; 95 of 100 calls are back within 8 seconds.
- Its line stands in passed.json with 220 runs and 0 wrong. If no model passes, the words stay off and the boxes stay.
- One try on the real phones of the pilot shop owners is written down.
- The commits stand in this order: names, call, exam, route, box, no internet, microphone.

**Evidence.** src/ai/mod.rs:43-86, 220-343 (strict JSON, one repair). src/ai/providers/mod.rs:27-91 (time and tries). src/assistant/mod.rs:16-22 (limit for each minute). src/assistant/threads.rs:244-326, 342-372. database/migrations/2027_01_22_000001_create_assistant_threads_tables.rs:8-34, 46-72 (30 days, only the speaker). database/migrations/2026_12_11_000001_create_ai_tables.rs:87-107 (a call stores no text). src/console/benchmark.rs:7-31. tests/assistant_plan_gateway.rs:20-253 (made-up AI answers). resources/js/components/assistant/speech.ts:1-10, 82-123. src/routes/web.rs:110-125.

## 14. The phone asks at closing time, and once at 8

**Why.** Nobody opens a bookkeeping app because it is evening. The phone must ask. It asks once at closing time. When the day is still open, it asks once more at 8 in the morning. Then it is quiet.

**Files**

| Path | State | What |
|---|---|---|
| database/migrations/2027_02_14_000001_create_phones_and_messages_out.rs | new | See below. |
| src/push/mod.rs | new | Signs with our key, locks the text for that phone, sends it. Only to the known push hosts, through the address check that exists. |
| src/knock/mod.rs | new | One pure function due_knock(shop, now): none, evening or morning, and for which day. ask_for_the_day and day_missing are the two answers of it. |
| src/knock/send.rs | new | SendMessageJob, and send_messages each minute for what waits or got stuck. It looks again just before sending: is the day still open, is the person still in the business. |
| src/console/push_keys.rs, src/console/mod.rs | new, exists | Command push:keys. Two calls more, each minute. |
| src/config/services.rs | exists | WEB_PUSH_PUBLIC_KEY, WEB_PUSH_PRIVATE_KEY, WEB_PUSH_CONTACT. Empty means push is off. |
| src/http/handlers/phones.rs | new | Add this phone, list, remove, "Try it now". |
| src/http/handlers/mod.rs, src/routes/web.rs, src/lib.rs | exists | Modules and routes. |
| src/actions/day_close.rs, src/actions/day_rest.rs | made in 8 and 9 | Both close the question of that day in the same save. |
| src/http/handlers/workspaces.rs | exists | A person who is removed: the waiting messages become not_needed, in the same save. |
| src/mail.rs | exists | One mail more, for a person without a phone that answers. No amount. |
| resources/js/components/evening/KnockChoice.tsx, KnockChoice.test.tsx | new | "Knock on this phone at closing time." It shows after the first saved day. |
| resources/js/pages/Account/Show.tsx, public/sw.js, lang/fil.json | made in 2 | My phones. Show the message, open its page. Texts. |
| Cargo.toml, README.md | exists | aws-lc-rs as a direct dependency (it is in the build already). How to make the keys. |
| tests/phones.rs, tests/knock.rs | new | The tests below. |

**Migration**

- `phones` belongs to a person, not to a business. id, user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE. address TEXT NOT NULL UNIQUE, up to 2,048 letters. keys TEXT NOT NULL, locked with the app key. phone_name TEXT NOT NULL, up to 100. last_ok_at, gone_at TIMESTAMPTZ. created_at, updated_at. Index (user_id) WHERE gone_at IS NULL. Row rules on, forced. The policy is on the person: `user_id = NULLIF(current_setting('app.current_user_id', true), '')::bigint`. The routes /account/phones have no business, so they run in with_admin_context, like the list of businesses. Every query there has WHERE user_id = the signed-in person. The row rule stays as a second wall for the app login. One phone belongs to the person who added it last: INSERT ... ON CONFLICT (address) DO UPDATE sets user_id, keys and phone_name and empties gone_at.
- `messages_out`: question_id and receipt_id UUID, double keys. to_user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE. way TEXT NOT NULL CHECK (IN 'push','mail'). subject_key TEXT NOT NULL. state TEXT NOT NULL DEFAULT 'waiting' CHECK (IN 'waiting','sent','not_needed','failed'). tries SMALLINT NOT NULL DEFAULT 0. next_try_at TIMESTAMPTZ NOT NULL DEFAULT now(). no_use_after TIMESTAMPTZ NOT NULL. last_error TEXT. sent_at TIMESTAMPTZ. updated_at. UNIQUE (workspace_id, subject_key, to_user_id, way). Index (next_try_at) WHERE state = 'waiting'.
- Keys: the question has day.close:{shop}:{day}. The messages have the same with :evening or :morning.

**Routes.** POST /account/phones. DELETE /account/phones/{id}. POST /account/phones/{id}/try.

**Tests**

- `half_past_eight_in_manila`: Monday, January 18, 2027, 12:30 UTC: 1 push. At 12:29 UTC: 0.
- `asked_twice_it_is_still_one`: 30 runs, 1 question, 1 push. `two_runners_at_the_same_time`: 1 row, 1 push.
- `already_saved_no_knock`, `saved_between_the_question_and_the_sending`, `we_were_closed_today`, `a_closed_sunday` (January 17): 0.
- `once_more_at_eight`: January 19, 00:00 UTC: 1 morning message. On January 20: 0.
- `the_server_was_down`: down from 8 to 11 pm: 0 at 11 pm, 1 at 8 am. Down from 8:25 to 9 pm: 1 at 9 pm.
- `the_closing_hour_was_changed`: no second knock. `a_shop_that_closes_after_midnight`: a knock at 1:00 on January 19 asks for January 18.
- `the_hour_changes_in_new_york`: March 14 and November 7, 2027: exactly 1. `one_bad_time_zone_stops_nobody`.
- `the_phone_does_not_answer`: 410: the phone is off the list and one mail goes. 503: tries after 1, 5 and 30 minutes, then it stops.
- `a_removed_person_gets_nothing`. `the_words_have_no_amount`: no amount and no name of a customer. `another_business_sees_nothing`.
- `the_example_of_rfc_8291_comes_out_the_same`. `other_addresses_are_refused`: 422, 0 rows. `one_phone_two_people`: Jen adds the phone, then the keeper adds the same phone: 1 row, it belongs to the keeper, and the list of Jen is empty. `i_see_only_my_phones`. `without_keys_push_is_off`.

**Done when**

- "Try it now" rings on one real Android phone and one real iPhone with the icon.
- The whole evening is played once: knock, sentence, card, Save, 13,050 on the keeper's page, Undo.
- The pull request says under verification impact: concurrency, crash, persistence. The TLA+ model is not touched, because it is one row with one unique key and no lease between two actors. It also says openly: when the server stops between sending and writing "sent", the same knock can go out twice, and the phone shows it as one.

**Evidence.** src/console/mod.rs:5-22 (the timed calls). README.md:217-221 (cron each minute, one server). README.md:206 and tests/queue_names.rs:53-65 (the worker reads the queue "default"). src/jobs/mod.rs:304-338, 398-473 (the style of a sweep). src/accounting/reports.rs:12-27 (a wrong zone falls back to UTC, so the knock checks the zone itself). src/http/outbound.rs:52-173. src/http/handlers/workspaces.rs:835-921. src/mail.rs:1-74. database/migrations/2027_01_22_000003_create_assistant_runs_table.rs (a row rule for a person). Cargo.lock:234. AGENTS.md (what a pull request says about timers and tries).

## The three evenings, entry by entry

The entries, the first numbers and every sum of the three evenings are in [example.md](../example.md#the-three-evenings-entry-by-entry). The tests of this step use them to the centavo.

## The exam

44 sentences stand in exam/evening/sentences.json. All are invented. 15 are Tagalog, 12 English, 17 mixed. 38 close a day, 6 save one cost. 34 can go straight, 10 must ask. Kinds: 8 plain, 8 with numbers in words, 6 short, 5 with a number left over, 4 with counts or "each", 4 with a correction, 3 with a new name, 2 with a trick, and 4 with a place other than the drawer: a cost, an old debt, what the owner took, and money that is no sale. These 12 are fixed. Of the others 28 are written in 12, in the same style, and 4 in 13.

| No. | Shop, morning | Sentence | Must come out |
|---|---|---|---|
| 01 | Carinderia, 2,700 | Closed. Drawer 3,270. Market 1,500, helper 500, ice 90, I took 300. GCash 780. Dodong owes 260. Tess paid 150. | 3,850 |
| 02 | Carinderia, 2,700 | Sarado na. Laman ng kaha 3,270. Palengke 1,500, sweldo 500, yelo 90, kinuha ko 300. GCash 780. Utang ni Dodong 260. Nagbayad si Tess ng 150. | 3,850, the same blanks as 01 |
| 03 | Carwash, 1,000 | Closed. Drawer 2,250. Washers 1,200, soap 250, I took 500. GCash 950. Ben owes 200. Mila paid 150. | 4,200 |
| 04 | Carwash, 1,000 | Sarado na. Laman ng kaha 2,250. Sweldo 1,200, sabon 250, kinuha ko 500. GCash 950. Utang ni Ben 200. Nagbayad si Mila ng 150. | 4,200, the same blanks as 03 |
| 05 | Carinderia, 2,700 | Sara na kami. Laman ng kaha tatlong libo dalawang daan at pitumpu. Palengke isang libo't limang daan, sweldo limandaan, yelo nobenta, kinuha ko tatlong daan. GCash pitong daan at walumpu. Utang ni Dodong dalawang daan at animnapu. Nagbayad si Tess ng sandaan at limampu. | 3,850 |
| 06 | Carinderia, 2,700 | Closed na. Kaha 3.2k, palengke 1.5k, helper 500, ice 90. Gcash 780. | 3,370 |
| 07 | Carinderia, 2,700 | Closed. Drawer 3,270. Market 1,500, helper 500, 90. GCash 780. | Asks: "I heard 90. Where does it go?" After "ice": 3,440 |
| 08 | Carwash, 1,000 | Sarado na. Kaha 2,250. 20 sasakyan. Sweldo 1,200 sa tatlong washer. GCash 950. | 3,400. The 20 is not money |
| 09 | Carwash, 1,000 | Closed. Drawer 2,250, tatlong washer tig-400, sabon 250, GCash 950. | Asks: "3 times 400 is 1,200?" After yes: 3,650. Our code multiplies |
| 10 | Carinderia, 2,700 | Drawer 3,270, ay mali, 3,720 pala. Palengke 1,500, helper 500. GCash 780. | 3,800. The 3,270 is shown as taken back |
| 11 | Carinderia, 1,200 | Sarado. Kaha 3,000. Palengke 1,500 galing sa bahay. Helper 500. GCash 600. Nagbayad si Aling Nene ng 95. Utang ni Baby 120. | 2,925. The 1,500 came from the box, so it is not added back. "New person: Baby" |
| 12 | Carinderia | Bumili ako ng yelo, 90, cash. | cost.save: ice, 90, from the drawer |

The sums again: 06 is 3,200 - 2,700 + 2,090 + 780. 07 is 3,270 - 2,700 + 2,090 + 780. 08 is 2,250 - 1,000 + 1,200 + 950. 09 is 2,250 - 1,000 + 1,450 + 950. 10 is 3,720 - 2,700 + 2,000 + 780. 11 is 3,000 - 1,200 + 500 + 600 + 120 - 95.

With a real AI each sentence runs five times: 220 runs for each model. One wrong amount that is ready to save, and the model fails. A question too many is slow, not wrong. Cost for 220 runs, as a guess: about 0.10 dollars for Haiku 5.5 and 2 to 3 dollars for Sonnet 5.6. Real sentences of real people are never in the repository. They stay in a private file and run with the same command.

## Reused from today's code

- src/tenancy/mod.rs: with_workspace_context is the one transaction with the row rules on.
- src/accounting/journal.rs: the only writer of entries, with month check, number, balance, event and log.
- src/accounting/category_resolver.rs, src/accounting/accounts_service.rs, src/accounting/coa.rs: find an account by its mapping, make one with a free number.
- src/accounting/reconciliation.rs: FinancialAccountService for the places of money.
- src/accounting/reports.rs: all reports, and today in the zone of the business. Only the tax summary changes.
- src/accounting/money.rs: strict reading of an amount.
- src/accounting/period_close.rs: the closed month.
- src/models/workspace.rs: roles, and hold_role.
- src/migration/write_authority.rs: a business that is being moved can not be written.
- src/lock_order.rs: the order of locks and the way to make a token.
- src/assistant/draft_preview.rs: the style of the door: member first, then the receipt, then the work. Its tables are not used.
- src/http/handlers/invitations.rs: people come in this way in step 1.
- src/ai/mod.rs and src/ai/usage.rs: strict JSON, one repair, time limit, one row for each call.
- src/assistant/threads.rs: one sentence for its speaker, 30 days, the hourly clean-up.
- src/assistant/plan.rs: only the idea of short lists for each request. The old planner is not stretched.
- src/jobs/mod.rs and src/console/mod.rs: the style of jobs, sweeps and timed calls.
- src/http/outbound.rs: the check of an address before we send to it.
- src/mail.rs: plain mails.
- src/console/benchmark.rs and src/statement_reading/benchmark/runner.rs: a command by hand with a config, a hidden key and a report.
- resources/js/components/ui: Combobox, DayPicker, Modal, Toast. resources/js/lib: csrf, money, saveError. resources/js/hooks: useBreakpoint, useOverlayBehavior.
- resources/js/components/assistant/speech.ts: the microphone, with a language added.
- tests/support/external_database.rs: real separate databases. tests/statements_tie.rs: the list of reports that must agree. tests/rls_and_schema_audit.rs: checks every new table by itself.

## Thrown out

Two plans for one thing. This is the one we kept.

- Tax day: planned twice. The one of the door is kept, with the numbers of both tests.
- Costs and money_lines: planned twice. One pair of tables with double keys and a shop from the start.
- Learned_answers: planned twice. One table, in 10, with words_key.
- Questions: the columns of the phone part, one migration, in 10.
- The page to close a day: /w/{slug}/day and /w/{slug}/today were the same. Today is kept.
- The page for one action, /w/{slug}/act/{action}: Today does it.
- /businesses and /today were the same. /today is kept.
- Two text boxes, SayIt and SayBox. SayBox is kept.
- Two folders for the day, src/day and src/actions. Each action is one file in src/actions.
- A change in a closed month: "the first open day" and "today". Today is kept, for Undo and for a fix.

Not needed in step 1.

- Bank files and how their lines are matched: step 3.
- A browser script that plays the pages: pictures are made by hand with the test browser.
- A separate invitation link for a practice business, and a check at every sender: the refusals of keys, connections and invitations, and "not in the sum", are enough.
- A ping to an outside address when the copy is good: it comes with the watcher in step 2.
- "Is Dodng the same as Dodong?": the name is asked as a new person.
- parties.also_called, same_as_id, keeps_tax_rate, and also_called on shops and places: learned_answers does it.
- The tick "I wrote it" for the invoice booklet.
- A page that changes by itself while a person looks: the next load is enough.
- Mail and push together at 8 in the morning: a mail comes only when no phone can be reached.
- A knock on the phone of the keeper when Jen did not close: the page of the keeper says "Still open".
- Sound files: only if the real phones can not write Tagalog down.
- Messages to other programs, and how often they are tried again: step 5.
- sale.add and money.move: step 2. A sale after the total is a fix of the day until then.
- cost.paid: step 3. An old bill from the first numbers stays open until then. If the old page books its payment before, step 3 asks once which of these bills are paid.
- The other blanks of cost.save: for which month, not paid yet, the day it is due, the paper, the part for the home, tax kept back and its code. They come in step 3 with the photo and the bank. The evening does not need them.

## Older open work

Read against [the index of plans](../../README.md#open-work) on December 25, 2026, by title only. Nobody checked these lines in the code.

| Older item | What step 1 does with it |
|---|---|
| Assistant: the write operations that are off | Replaced. They stay off, and actions of the door take their place: entries in this step, bank lines in step 3. |
| Assistant: the sign-off for production | Waits. From pull request 11 the older chat is off on a live server (D-08). |
| Assistant, F12.1: dictation with a real microphone | Pull request 13 writes down one try of the microphone on real phones, for the new box. The check of the older chat stays open. |
| AI layer, PR 8: a usage page | A part of it. Pull request 11 shows "Used today" in the AI settings. The full page stays open. |
| All other items | Not touched. They wait (BP-36). |

## Not checked

- Nothing was built, started or tested. All tests above are proposals. The sizes are guesses.
- Four old test files use the accounts 12000, 21100 or 40300 or a list without VAT: tests/tax_summary.rs:182, 270-271, tests/forms_contract.rs:54, tests/accounts_presets_and_import.rs:114 and tests/phase3_reconciliation_reports_realtime_webhooks.rs:395. They were read and should stay green. Nobody has run them. 4a shows it.
- Which tax label the accounts for costs carry in a business without VAT, and which reports read it.
- If the app can build the folder lang/ into the program. The framework shows it for packages. The README line is the safe way.
- If the pages can import lang/fil.json from outside resources/js without a change of the settings.
- No real phone was tried: the icon, the sign-in inside the icon app, the push, the microphone, Tagalog speech.
- The facts about iPhone, push and speech come from web pages that the part plans read. They were not opened again.
- The example of RFC 8291 is the proof for our push code. The functions in aws-lc-rs were found by name only.
- The hosts for push of Apple, Google, Mozilla and Microsoft come from memory.
- No AI was called. Tokens, seconds and cost are guesses. The prices were read from the price page by the words part, not again.
- The PostgreSQL 18 client and age on the CI machine.
- How fast the tax summary is with the new index. Nobody ran EXPLAIN.
- The Tagalog texts need the eye of a person who speaks it every day.
- The tax rules were not looked up again, above all the amount from which one sale needs its own invoice. The first day and the source must be in the line before 9 is merged.
- .env files and .env.example were not opened.

## What we learned

Written when the 15 pull requests are merged and the seven evenings are over. Then the outlines of the later steps are read again.
