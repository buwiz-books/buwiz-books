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
| src/http/handlers/today.rs | new | The two pages with their lists. |
| src/http/handlers/mod.rs, src/routes/web.rs | exists | Module and two routes. |
| src/models/workspace.rs, src/http/middleware/workspace.rs, src/http/middleware/handle_inertia_requests.rs, src/http/handlers/workspaces.rs | exists | is_practice, also in the three column lists that build a Workspace (src/http/middleware/workspace.rs:30, src/http/handlers/workspaces.rs:187, 710). It is written only when the business is made. |
| tests/rbac_and_last_owner.rs | exists | is_practice in the column list that builds a Workspace (lines 27-28). |
| src/webhooks/mod.rs | exists | A practice business can not make a key or an address for another program. |
| resources/js/pages/Workspaces/Create.tsx | exists | One tick: "Only for practice. Nothing goes out." |
| resources/js/layouts/AppLayout.tsx, resources/js/layouts/SimpleLayout.tsx | exists, made in 2 | One line: "Practice. Nothing goes out." |
| resources/js/pages/Transactions/Show.tsx | exists | The line from 3 gets the button Undo. |
| resources/js/lib/money.ts, resources/js/types/books.ts | exists | An option for no centavos. Types. |
| lang/fil.json | made in 2 | The new texts. |
| tests/act_page.rs, tests/practice_business.rs | new | The tests below. |

**Migration.** `ALTER TABLE workspaces ADD COLUMN is_practice BOOLEAN NOT NULL DEFAULT FALSE`. Every business of today stays a real one.

**Routes.** GET /w/{slug}/today. GET /w/{slug}/shop.

**Tests**

- `act.test: no answer keeps the key and the numbers`: three requests, one key.
- `act.test: a reload before the answer sends the same key`. `act.test: a new key comes only after done`. `act.test: a double tap sends one request`.
- `cards.test: the server's amount is shown`: 90.00 from the receipt, also when the box says 95.
- `cards.test: a refused save keeps what was typed`.
- `act_page::the_page_opens_for_a_person_who_may_book`: a bookkeeper and a viewer see no Save.
- `act_page::only_open_places_of_this_business_are_offered`.
- `practice_business::no_key_and_no_address_for_other_programs`: 422 and 0 rows. `practice_stays_practice`: the settings can not change it.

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
| src/actions/cost_save.rs, src/actions/undo.rs | made in 4b and 5 | When a cost is paid from the drawer of a shop, both take the row of that shop day right after the key token, in the same way as day.close. If the day is saved, the answer is refused and nothing is written. cost.save says: "This day is saved. Take the day back, add the cost, and close it again." Undo says: "This cost is counted in a saved day. Take the day back first." From 9 on, both point to "Fix the day". A cost from the bank, GCash or the box is saved as before, because it is not in the count of the drawer. |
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
| B. A cost paid from a shop's drawer, and its Undo, is refused when that shop has a saved day on or after the cost's day that counted the drawer | a cost from the drawer on a saved day | "This day is saved. Take the day back, add the cost, and close it again." |
| B | its Undo | "This cost is counted in a saved day. Take the day back first." |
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
| resources/js/components/evening/Boxes.tsx, DayCard.tsx, SavedDay.tsx | new | All in resources/js/components/evening. Boxes, the card with the sum, the saved day. |
| resources/js/components/evening/Boxes.test.tsx, DayCard.test.tsx, SavedDay.test.tsx | new | Tests. |
| resources/js/components/AppSidebar.tsx | exists | One line Today, only when there is a shop. |
| src/actions/paper_rules.rs | new | A small list: country, rule, first day, source. The page shows a line only when the country of the business has one. The country is a value in the list, never an if in the code. The first line is the amount from which a sale in the Philippines needs its own invoice. |
| lang/fil.json | made in 2 | The new texts. |
| tests/today_page.rs, tests/day_fix_and_rest.rs | new | The tests below. |

**Migration.** None.

**Routes.** GET /w/{slug}/today takes shop and day. No other route.

**What the page says after Save.** "Saved at 8:41 pm." Sold 3,850. Undo. "Leave 2,700 in the drawer. Put 570 in the box at home." "One invoice for all small sales of today: 3,850."

**Tests**

- `jen_closes_with_boxes`: the card shows 3,850. After Save: 1 receipt, 5 entries. Without a number for tomorrow there are 4.
- `nothing_is_saved_without_a_press`: after the look 0 entries, 0 receipts. `two_presses_on_save_make_one_day`.
- `the_carwash_closes_with_boxes`: 4,200: 3,050 cash, 950 GCash, 200 not paid yet. `software_has_no_drawer_boxes`: 5,000. The old bill of 29,400 is not in the sum.
- `the_page_does_not_show_what_should_be_in_the_drawer`: before the count there is no such number in the page data.
- `a_viewer_can_look_and_has_no_save`: and the door answers 403.
- `home_stays_as_it_is_without_a_shop`.
- `the_market_was_1400`: sold goes from 3,850 to 3,750. The entries of 3,850 sold and 2,090 paid out are taken back. New ones of 3,750 and 1,990 are posted. The card shows both changes before Save.
- `a_sale_after_the_total`: a plate for 120. Already inside: nothing. Not inside: drawer 3,390, stays 2,820, sold 3,970. The entry of 3,850 sold is taken back and one of 3,970 is posted.
- `the_morning_ice_was_100`: the ice of the morning has its own receipt. The fix of the day makes a new version of it: cost 100, sold 3,860. Undo of the old ice is then refused, because something newer changed it.
- `undo_of_a_fix_brings_back_the_day_before_it`: 3,850.
- `a_fix_in_a_closed_month_keeps_the_tax_day`: December 31, 2026 goes from 3,850 to 3,950 on January 18, 2027. The take-back of 3,850 and the new entry of 3,950 have entry_date January 18 and tax_day December 31. October to December 3,950, January to March 0.
- `we_were_closed_today`: 0 entries. `a_closed_sunday_is_never_missing`: January 17, 2027. `a_day_with_money_can_not_be_a_rest_day`: the answer names the ice.
- `a_business_in_another_country_has_no_invoice_line`.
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
| database/migrations/2027_02_10_000001_create_questions_and_learned_answers.rs | new | See below. |
| src/actions/question_answer.rs | new | question.answer: only this time, or always. Both write one row in learned_answers. Only "always" is used the next time. The Forget button is Undo on the receipt of that answer. It sets taken_back_at. |
| src/actions/answers.rs | new | Looks up a learned answer before cost_words. |
| src/actions/mod.rs, src/actions/cost_save.rs, src/actions/day_close.rs, src/actions/receipts.rs | made before | An unknown cost word goes to Operating Expenses and leaves one question for the people who may book. check_receipts asks here. |
| src/http/handlers/today.rs | made in 6 | GET /today reads each business alone, with the person's own role there. |
| src/http/handlers/auth.rs, src/routes/web.rs | exists | With two or more businesses /home goes to /today. |
| resources/js/pages/Today/Index.tsx | new | The three numbers, the sum, what happened, one question at a time. |
| resources/js/components/SimpleMenu.tsx, lang/fil.json | made in 2 | The line "All my businesses". Texts. |
| tests/all_my_businesses.rs, tests/questions.rs | new | The tests below. |

**Migration**

- `questions`: kind TEXT NOT NULL. action TEXT NOT NULL. blanks JSONB NOT NULL DEFAULT '{}'. missing TEXT[] NOT NULL DEFAULT '{}'. words TEXT NOT NULL and why TEXT: the key of the text, never the finished text. choices and proofs JSONB NOT NULL DEFAULT '[]'. same_key TEXT NOT NULL. seen_hash TEXT. for_user_id BIGINT REFERENCES users(id) ON DELETE SET NULL. for_right TEXT. state TEXT NOT NULL DEFAULT 'open' CHECK (IN 'open','later','done','gone'). later_until TIMESTAMPTZ. answer JSONB. answered_by BIGINT. receipt_id UUID, double key. updated_at. UNIQUE (workspace_id, same_key). Index (workspace_id, state, created_at).
- `learned_answers`: topic TEXT NOT NULL CHECK (IN 'person','account','place'). their_words and words_key TEXT NOT NULL, 1 to 80 letters. shop_id, account_id, person_id, place_id UUID, double keys. always BOOLEAN NOT NULL. starts_on DATE NOT NULL. answered_by BIGINT NOT NULL. taken_back_at TIMESTAMPTZ. CHECK (num_nonnulls(account_id, person_id, place_id) = 1). Unique index (workspace_id, topic, words_key, COALESCE(shop_id, '00000000-0000-0000-0000-000000000000'::uuid)) WHERE taken_back_at IS NULL AND always.
- `REVOKE DELETE ON questions, learned_answers FROM app_runtime`.

**Routes.** GET /today.

**Tests**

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
- `all_40_right_answers_give_the_right_blanks`: 40 of 40. 32 may be saved, 8 wait for an answer. The totals come from the sum of 8.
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
| src/words/names.rs | new | Finds people, cost words and places in the sentence, exact, with ñ. Only names that are in the sentence go to the AI. An unknown name: "New person: Baby". The person is made at Save. |
| src/words/ask_ai.rs | new | One call: the pieces and the short lists. No balance, no other customer. At most 2 tries. Any error gives the empty card. |
| src/words/exam.rs, src/console/exam.rs, src/console/mod.rs | new, new, exists | Command exam:evening. It runs 40 sentences five times for each model, with a cap of 5 dollars. |
| src/words/passed.rs, exam/evening/passed.json | new | Models that passed, with the fingerprint of our text. It starts empty, so the words are off. |
| exam/evening/config.example.json, .gitignore | new, exists | The models and prices. The results stay out of the repository. |
| src/ai/mod.rs | exists | The task evening_words, so a business can choose its model. |
| src/http/handlers/words.rs | new | Takes the sentence, prepares one row in questions, gives the card back. It books nothing. |
| src/http/handlers/mod.rs, src/routes/web.rs | exists | Module and one route. |
| resources/js/components/evening/SayBox.tsx, SayBox.test.tsx | new | One box to say it or type it. Under it: "Fill the boxes yourself." |
| resources/js/components/evening/unsent.ts, unsent.test.ts, NotSaved.tsx | new | Without internet the words stay on the phone, for each person, with the day they were said. "Not saved yet." |
| resources/js/pages/Today/Show.tsx, resources/js/components/SimpleMenu.tsx, public/offline.html, lang/fil.json | made before | The box comes first. Sign out says that a day is not saved yet. |
| resources/js/components/assistant/speech.ts, resources/js/components/assistant/speech.test.ts | exists | listen() takes a language: fil-PH or en-PH. The old chat works as today. |
| tests/words_names.rs, tests/words_ask_ai.rs, tests/words_exam_runner.rs, tests/words_route.rs | new | The tests below. |
| tests/ai_settings.rs | exists | One more task in the list. |

**Migration.** None.

**Routes.** POST /w/{slug}/words with text (1 to 1,000 letters), day, shop, turn_id. Save goes through POST /w/{slug}/act.

**What is kept.** The sentence is one turn of the speaker in one new thread for each evening, with a fixed title. It goes after 30 days. The card and the receipt keep only numbers, where they went, and short words such as "ice" and "Dodong".

**The microphone.** In a browser tab with speech there is a button. In the Home Screen app of an iPhone there is no button and one line: "Tap the microphone on your keyboard, or type." Spoken text is never sent alone.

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
- `one_wrong_amount_ready_to_save_fails_the_model`: 199 good runs and 1 wrong: failed. `the_money_cap_stops_the_run`. `the_key_is_never_in_the_report`. `another_model_or_a_changed_text_is_off`.

**Done when**

- One model passed the exam with a real key: 0 wrong amounts, places or directions ready to save in 200 runs; the 8 asking sentences ask in 40 of 40 runs; the 32 others go straight in at least 128 of 160 runs; 95 of 100 calls are back within 8 seconds.
- Its line stands in passed.json with 200 runs and 0 wrong. If no model passes, the words stay off and the boxes stay.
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

40 sentences stand in exam/evening/sentences.json. All are invented. 14 are Tagalog, 10 English, 16 mixed. 34 close a day, 6 save one cost. 32 can go straight, 8 must ask. Kinds: 8 plain, 8 with numbers in words, 6 short, 5 with a number left over, 4 with counts or "each", 4 with a correction, 3 with a new name, 2 with a trick. These 12 are fixed. The other 28 are written in 12, in the same style.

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

With a real AI each sentence runs five times: 200 runs for each model. One wrong amount that is ready to save, and the model fails. A question too many is slow, not wrong. Cost for 200 runs, as a guess: about 0.10 dollars for Haiku 5.5 and 2 to 3 dollars for Sonnet 5.6. Real sentences of real people are never in the repository. They stay in a private file and run with the same command.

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
- A separate invitation link for a practice business, and a check at every sender: two refusals and "not in the sum" are enough.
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
