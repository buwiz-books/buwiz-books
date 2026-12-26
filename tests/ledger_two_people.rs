use app::models::User;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::queue;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use serde_json::{Value, json};

#[path = "support/external_database.rs"]
mod external_database;
use external_database::finish_once_waited_for;
use external_database::raw_postgres::PgConnection;

const BATCH: &str = "/w/two-people-co/transactions/batch";

struct Books {
    app: Application,
    owner: User,
    ws_id: Uuid,
    /// A colleague's open transaction.
    colleague: PgConnection,
}

impl Books {
    async fn open(app: Application, url: &str) -> laravel::Result<Self> {
        let password = Password::from("TwoPeople!2026");
        let owner = create!(User {
            name: "Ana Reyes",
            email: "two-people@example.com",
            email_verified_at: laravel::now(),
            password: &password,
        })
        .await?;
        let created = app
            .post("/workspaces")
            .acting_as(&owner)
            .json(json!({
                "name": "Two People Co",
                "slug": "two-people-co",
                "functional_currency": "PHP",
                "coa_preset": "philippines_smb",
            }))
            .await;
        created.assert_status(201);
        Ok(Self {
            ws_id: id_of(&created.json()["workspace"]),
            colleague: PgConnection::connect(url).await?,
            app,
            owner,
        })
    }

    async fn account(&self, number: &str) -> laravel::Result<Uuid> {
        let ws_id = self.ws_id;
        let id = db::query!("SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_number = {number}")
            .scalar()
            .await?;
        Ok(id.expect("an account of the preset"))
    }

    async fn expense_mapping(&self) -> laravel::Result<Uuid> {
        let ws_id = self.ws_id;
        let id = db::query!(
            "SELECT id FROM category_mappings
             WHERE workspace_id = {ws_id} AND mapping_type = 'core' AND source_key = 'default_expense'"
        )
        .scalar()
        .await?;
        Ok(id.expect("a mapping of the preset"))
    }

    /// The electric bill, paid from the bank.
    async fn bill(&self, post: bool) -> laravel::Result<Value> {
        Ok(json!({
            "entry_date": "2026-11-10",
            "transaction_type": "pay_out",
            "description": "Electric bill",
            "post": post,
            "lines": [
                { "account_id": self.account("60400").await?, "debit": "2500", "credit": "0" },
                { "account_id": self.account("10200").await?, "debit": "0", "credit": "2500" },
            ],
        }))
    }

    async fn save_bill(&self, post: bool) -> laravel::Result<Uuid> {
        let created = self
            .app
            .post("/w/two-people-co/transactions")
            .acting_as(&self.owner)
            .json(self.bill(post).await?)
            .await;
        created.assert_status(201);
        Ok(id_of(&created.json()["transaction"]["header"]))
    }
}

/// The SQL that takes the next number of a kind of entry.
fn take_number(ws_id: Uuid, sequence_key: &str) -> String {
    format!(
        "INSERT INTO number_sequences (id, workspace_id, sequence_key, prefix, next_number, padding)
         VALUES (gen_random_uuid(), '{ws_id}', '{sequence_key}', '{sequence_key}-', 2, 6)
         ON CONFLICT (workspace_id, sequence_key)
         DO UPDATE SET next_number = number_sequences.next_number + 1"
    )
}

fn id_of(value: &Value) -> Uuid {
    value["id"].as_str().expect("an ID").parse().expect("a UUID")
}

/// Runs `scenario` with books in a database of its own, where every request has its own connection.
async fn in_own_database(scenario: impl AsyncFnOnce(Books) -> laravel::Result<()>) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app("ledger_two_people").await?;
    let url = external_database::database_url(&database)?;
    let app = external_app.clone();
    let outcome = external_app
        .scope(async move || scenario(Books::open(app, &url).await?).await)
        .await;
    external_database::drop_database(database).await?;
    outcome
}

#[laravel::test]
async fn a_bulk_change_waits_for_a_colleague_who_is_reversing_one_of_its_entries(
    _app: Application,
) -> laravel::Result<()> {
    in_own_database(async |mut books| {
        let (first, second) = (books.save_bill(true).await?, books.save_bill(true).await?);
        let rent = books.account("60200").await?;

        // As when an entry is reversed on its page: the entry is locked, and then a number is taken.
        let lock_entry = format!("BEGIN; SELECT id FROM journal_headers WHERE id = '{second}' FOR UPDATE");
        books.colleague.batch(&lock_entry).await?;
        let take_number = take_number(books.ws_id, "reversal");
        let (changed, reversed) = tokio::join!(
            books
                .app
                .patch(BATCH)
                .acting_as(&books.owner)
                .json(json!({ "ids": [first, second], "updates": { "account_id": rent } })),
            finish_once_waited_for(&mut books.colleague, 1, &take_number),
        );
        reversed?;
        changed.assert_status(200);
        assert_eq!(changed.json()["updated_count"], 2, "{}", changed.json());
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_bulk_change_keeps_what_a_colleague_saved_while_it_waited(_app: Application) -> laravel::Result<()> {
    in_own_database(async |mut books| {
        let (draft, posted) = (books.save_bill(false).await?, books.save_bill(true).await?);
        let rent = books.account("60200").await?;
        let (ws_id, party, department) = (books.ws_id, str::uuid(), str::uuid());
        let saved_by_the_colleague = format!(
            "INSERT INTO parties (id, workspace_id, name, party_type) VALUES ('{party}', '{ws_id}', 'Meralco', 'vendor');
             INSERT INTO dimensions (id, workspace_id, dimension_type, code, name)
             VALUES ('{department}', '{ws_id}', 'department', 'OPS', 'Operations');
             BEGIN;
             SELECT id FROM journal_headers WHERE id IN ('{draft}', '{posted}') ORDER BY id FOR UPDATE;
             UPDATE journal_headers SET party_id = '{party}' WHERE id = '{draft}';
             UPDATE journal_lines SET party_id = '{party}' WHERE journal_header_id = '{draft}';
             UPDATE journal_lines SET dimension_id = '{department}' WHERE journal_header_id = '{posted}'"
        );
        books.colleague.batch(&saved_by_the_colleague).await?;
        let (changed, saved) = tokio::join!(
            books
                .app
                .patch(BATCH)
                .acting_as(&books.owner)
                .json(json!({ "ids": [draft, posted], "updates": { "account_id": rent } })),
            finish_once_waited_for(&mut books.colleague, 1, ""),
        );
        saved?;
        changed.assert_status(200);
        assert_eq!(changed.json()["updated_count"], 2, "{}", changed.json());

        let of_the_draft: Option<i64> = db::query!(
            "SELECT COUNT(*) FROM journal_headers h JOIN journal_lines l ON l.journal_header_id = h.id
             WHERE h.id = {draft} AND h.party_id = {party} AND l.party_id = {party} AND l.account_id = {rent}"
        )
        .scalar()
        .await?;
        assert_eq!(of_the_draft, Some(1), "the draft has the new party and the new category");
        let of_the_replacement: Option<i64> = db::query!(
            "SELECT COUNT(*) FROM journal_headers h JOIN journal_lines l ON l.journal_header_id = h.id
             WHERE h.replaces_journal_id = {posted} AND l.dimension_id = {department} AND l.account_id = {rent}"
        )
        .scalar()
        .await?;
        assert_eq!(of_the_replacement, Some(1), "the replacement has the new department and the new category");
        Ok(())
    })
    .await
}

#[laravel::test]
async fn two_opposite_confirmations_of_a_duplicate_keep_one_entry(_app: Application) -> laravel::Result<()> {
    in_own_database(async |mut books| {
        let (first, second) = (books.save_bill(true).await?, books.save_bill(true).await?);
        let lock_both =
            format!("BEGIN; SELECT id FROM journal_headers WHERE id IN ('{first}', '{second}') ORDER BY id FOR UPDATE");
        books.colleague.batch(&lock_both).await?;
        let confirm = |keep: Uuid, void: Uuid| {
            books
                .app
                .post("/w/two-people-co/transactions/match")
                .acting_as(&books.owner)
                .json(json!({
                    "canonical_transaction_id": keep,
                    "duplicate_transaction_id": void,
                    "reason": "Same bill",
                    "idempotency_key": format!("keep-{keep}"),
                }))
        };
        let (one, other, released) = tokio::join!(
            confirm(first, second),
            confirm(second, first),
            finish_once_waited_for(&mut books.colleague, 2, ""),
        );
        released?;
        let mut statuses = [one.status(), other.status()];
        statuses.sort();
        assert_eq!(statuses, [200, 422], "{} {}", one.json(), other.json());
        let posted: Option<i64> = db::query!("SELECT COUNT(*) FROM journal_headers WHERE status = 'posted'")
            .scalar()
            .await?;
        assert_eq!(posted, Some(1));
        Ok(())
    })
    .await
}

#[laravel::test]
async fn two_people_who_post_at_the_same_time_get_two_following_numbers(_app: Application) -> laravel::Result<()> {
    in_own_database(async |mut books| {
        books.save_bill(true).await?;
        let (one, other) = (books.save_bill(false).await?, books.save_bill(false).await?);
        // Holds up whoever is about to number an entry.
        books
            .colleague
            .batch("BEGIN; SELECT id FROM number_sequences FOR UPDATE")
            .await?;
        let post = |id: Uuid| {
            books
                .app
                .post(format!("/w/two-people-co/transactions/{id}/post"))
                .acting_as(&books.owner)
                .json(json!({}))
        };
        let (one, other, released) = tokio::join!(
            post(one),
            post(other),
            finish_once_waited_for(&mut books.colleague, 2, "")
        );
        released?;
        let mut numbers = [one, other].map(|answer| {
            answer.assert_status(200);
            answer.json()["transaction"]["header"]["entry_number"].clone()
        });
        numbers.sort_by_key(Value::to_string);
        assert_eq!(numbers, ["PO-000002", "PO-000003"]);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn two_creates_with_one_key_save_one_entry(_app: Application) -> laravel::Result<()> {
    in_own_database(async |mut books| {
        books.save_bill(true).await?;
        // Holds up whoever is about to number an entry.
        books
            .colleague
            .batch("BEGIN; SELECT id FROM number_sequences FOR UPDATE")
            .await?;
        let mut bill = books.bill(true).await?;
        bill["idempotency_key"] = json!("sent-twice");
        let send = || {
            books
                .app
                .post("/w/two-people-co/transactions")
                .acting_as(&books.owner)
                .json(bill.clone())
        };
        let (one, other, released) = tokio::join!(send(), send(), finish_once_waited_for(&mut books.colleague, 2, ""));
        released?;
        one.assert_status(201);
        other.assert_status(201);
        assert_eq!(one.json(), other.json());
        let saved: Option<i64> =
            db::query!("SELECT COUNT(*) FROM journal_headers WHERE idempotency_key = 'sent-twice'")
                .scalar()
                .await?;
        assert_eq!(saved, Some(1));
        Ok(())
    })
    .await
}

#[laravel::test]
async fn two_batches_with_the_same_keys_in_another_order_save_each_entry_once(
    _app: Application,
) -> laravel::Result<()> {
    in_own_database(async |mut books| {
        books.save_bill(true).await?;
        // Holds up whoever is about to number an entry.
        books
            .colleague
            .batch("BEGIN; SELECT id FROM number_sequences FOR UPDATE")
            .await?;
        let mut entries = [books.bill(true).await?, books.bill(true).await?];
        for (entry, key) in entries.iter_mut().zip(["one", "two"]) {
            entry["idempotency_key"] = json!(key);
        }
        let [first, second] = entries;
        let send = |entries: [&Value; 2]| {
            books
                .app
                .post(BATCH)
                .acting_as(&books.owner)
                .json(json!({ "entries": entries }))
        };
        let (one, other, released) = tokio::join!(
            send([&first, &second]),
            send([&second, &first]),
            finish_once_waited_for(&mut books.colleague, 2, ""),
        );
        released?;
        for (answer, keys) in [(one, ["one", "two"]), (other, ["two", "one"])] {
            assert_eq!(answer.status(), 201, "{}", answer.json());
            for (position, key) in keys.into_iter().enumerate() {
                assert_eq!(
                    answer.json()["transactions"][position]["header"]["idempotency_key"],
                    key
                );
            }
        }
        let saved: Option<i64> = db::query!("SELECT COUNT(*) FROM journal_headers WHERE idempotency_key IS NOT NULL")
            .scalar()
            .await?;
        assert_eq!(saved, Some(2));
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_batch_takes_its_numbers_in_the_order_of_their_kinds(_app: Application) -> laravel::Result<()> {
    in_own_database(async |mut books| {
        // The colleague numbers a journal and then a payment.
        books
            .colleague
            .batch(&format!("BEGIN; {}", take_number(books.ws_id, "journal")))
            .await?;
        let payment = books.bill(true).await?;
        let mut journal = payment.clone();
        journal["transaction_type"] = json!("journal");
        let then_a_payment = take_number(books.ws_id, "pay_out");
        let (created, numbered) = tokio::join!(
            books
                .app
                .post(BATCH)
                .acting_as(&books.owner)
                .json(json!({ "entries": [payment, journal] })),
            finish_once_waited_for(&mut books.colleague, 1, &then_a_payment),
        );
        numbered?;
        assert_eq!(created.status(), 201, "{}", created.json());
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_confirmation_that_meets_another_change_asks_to_try_again(_app: Application) -> laravel::Result<()> {
    in_own_database(async |mut books| {
        let (one, other) = (books.save_bill(true).await?, books.save_bill(true).await?);
        let (first, last) = (one.min(other), one.max(other));
        let lock = |id: Uuid| format!("SELECT id FROM journal_headers WHERE id = '{id}' FOR UPDATE");
        books.colleague.batch(&format!("BEGIN; {}", lock(last))).await?;
        let then_the_other = lock(first);
        let (confirmed, changed) = tokio::join!(
            books
                .app
                .post("/w/two-people-co/transactions/match")
                .acting_as(&books.owner)
                .json(json!({
                    "canonical_transaction_id": first,
                    "duplicate_transaction_id": last,
                    "reason": "Same bill",
                    "idempotency_key": "same-bill",
                })),
            finish_once_waited_for(&mut books.colleague, 1, &then_the_other),
        );
        changed?;
        confirmed.assert_status(409);
        assert_eq!(
            confirmed.json(),
            json!({ "message": "Someone else was saving at the same time. Try again." })
        );
        confirmed.assert_reported::<db::DatabaseError>();
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_bulk_change_takes_its_numbers_in_the_order_of_their_kinds(_app: Application) -> laravel::Result<()> {
    in_own_database(async |mut books| {
        let bill = books.save_bill(true).await?;
        let mut refund = books.bill(true).await?;
        refund["transaction_type"] = json!("pay_in");
        for line in refund["lines"].as_array_mut().expect("lines") {
            let debit = line["debit"].take();
            line["debit"] = line["credit"].take();
            line["credit"] = debit;
        }
        let saved = books
            .app
            .post("/w/two-people-co/transactions")
            .acting_as(&books.owner)
            .json(refund)
            .await;
        saved.assert_status(201);
        let refund = id_of(&saved.json()["transaction"]["header"]);
        let rent = books.account("60200").await?;

        // The colleague numbers a receipt and then a payment.
        books
            .colleague
            .batch(&format!("BEGIN; {}", take_number(books.ws_id, "pay_in")))
            .await?;
        let then_a_payment = take_number(books.ws_id, "pay_out");
        let missing = str::uuid();
        let (changed, numbered) = tokio::join!(
            books
                .app
                .patch(BATCH)
                .acting_as(&books.owner)
                .json(json!({ "ids": [bill, books.ws_id, refund, missing], "updates": { "account_id": rent } })),
            finish_once_waited_for(&mut books.colleague, 1, &then_a_payment),
        );
        numbered?;
        changed.assert_status(200);
        assert_eq!(changed.json()["updated_count"], 2, "{}", changed.json());
        assert_eq!(changed.json()["skipped_ids"], json!([books.ws_id, missing]));
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_category_is_not_mapped_to_an_account_that_a_colleague_deactivates(_app: Application) -> laravel::Result<()> {
    in_own_database(async |mut books| {
        let other_expense = books.account("60200").await?;
        let mapping = books.expense_mapping().await?;
        let deactivate = format!("BEGIN; UPDATE accounts SET is_active = FALSE WHERE id = '{other_expense}'");
        books.colleague.batch(&deactivate).await?;
        let (mapped, deactivated) = tokio::join!(
            books
                .app
                .put(format!("/w/two-people-co/category-mappings/{mapping}"))
                .acting_as(&books.owner)
                .json(json!({ "account_id": other_expense })),
            finish_once_waited_for(&mut books.colleague, 1, ""),
        );
        deactivated?;
        mapped.assert_status(422);
        assert_eq!(mapped.json()["message"], "Cannot map category to an inactive account");
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_category_is_mapped_while_a_colleague_changes_the_accounts_of_the_business(
    _app: Application,
) -> laravel::Result<()> {
    in_own_database(async |mut books| {
        let ws_id = books.ws_id;
        let other_expense = books.account("60200").await?;
        let mapping = books.expense_mapping().await?;
        db::query!(
            "INSERT INTO webhook_endpoints (id, workspace_id, url, secret_hash, signing_secret_encrypted, secret_last4, events)
             VALUES (gen_random_uuid(), {ws_id}, 'https://203.0.113.10/books', 'hash', 'sealed', 'last', ARRAY['*'])"
        )
        .insert()
        .await?;
        let _queue = queue::fake();
        // As when the functional currency changes: the business is locked, and then its accounts.
        let lock_business = format!("BEGIN; SELECT id FROM workspaces WHERE id = '{ws_id}' FOR UPDATE");
        books.colleague.batch(&lock_business).await?;
        let change_accounts = format!("UPDATE accounts SET updated_at = now() WHERE workspace_id = '{ws_id}'");
        let (mapped, changed) = tokio::join!(
            books
                .app
                .put(format!("/w/two-people-co/category-mappings/{mapping}"))
                .acting_as(&books.owner)
                .json(json!({ "account_id": other_expense })),
            finish_once_waited_for(&mut books.colleague, 1, &change_accounts),
        );
        changed?;
        assert_eq!(mapped.status(), 200, "{}", mapped.json());
        Ok(())
    })
    .await
}

#[laravel::test]
async fn journals_are_imported_while_a_colleague_adds_a_party(_app: Application) -> laravel::Result<()> {
    in_own_database(async |mut books| {
        let ws_id = books.ws_id;
        let add_party = format!(
            "BEGIN;
             INSERT INTO parties (id, workspace_id, name, party_type)
             VALUES (gen_random_uuid(), '{ws_id}', 'Meralco', 'vendor')"
        );
        books.colleague.batch(&add_party).await?;
        let row = |number: i32, category: &str, debit: &str, credit: &str| {
            json!({
                "row": number, "reference_number": "J-1", "date": "2026-12-01", "category_number": category,
                "debit": debit, "credit": credit, "memo": "Electric bill",
            })
        };
        let rows = [row(1, "60400", "2500", "0"), row(2, "10200", "0", "2500")];
        let import = books
            .app
            .post("/w/two-people-co/transactions/import/journals/commit")
            .acting_as(&books.owner)
            .json(json!({ "date_format": "YYYY-MM-DD", "post": true, "rows": rows }));
        let imported = tokio::time::timeout(std::time::Duration::from_secs(20), async { import.await }).await;
        books.colleague.batch("COMMIT").await?;
        let imported = imported.expect("the import does not wait for the colleague");
        imported.assert_status(200);
        assert_eq!(imported.json()["imported"], 1, "{}", imported.text());
        Ok(())
    })
    .await
}

#[laravel::test]
async fn accounts_added_during_a_change_of_the_functional_currency_follow_it(_app: Application) -> laravel::Result<()> {
    in_own_database(async |mut books| {
        let ws_id = books.ws_id;
        let soap = json!({ "account_number": "60950", "name": "Soap", "account_type": "expense" });
        let wax = json!({ "rows": [{ "account_number": "60951", "name": "Wax", "account_type": "expense" }] });
        for (path, body, number, currency) in [
            ("accounts", soap, "60950", "USD"),
            ("accounts/import", wax, "60951", "SGD"),
        ] {
            // As when the functional currency changes: the business is locked, and then its accounts.
            let lock_business = format!("BEGIN; SELECT id FROM workspaces WHERE id = '{ws_id}' FOR UPDATE");
            books.colleague.batch(&lock_business).await?;
            let change_currency = format!(
                "UPDATE accounts SET currency_code = '{currency}' WHERE workspace_id = '{ws_id}';
                 UPDATE workspaces SET functional_currency = '{currency}' WHERE id = '{ws_id}'"
            );
            let (added, changed) = tokio::join!(
                books
                    .app
                    .post(format!("/w/two-people-co/{path}"))
                    .acting_as(&books.owner)
                    .json(body),
                finish_once_waited_for(&mut books.colleague, 1, &change_currency),
            );
            changed?;
            assert_eq!(added.status(), 201, "{path}: {}", added.text());
            let stored: Option<String> = db::query!(
                "SELECT currency_code FROM accounts WHERE workspace_id = {ws_id} AND account_number = {number}"
            )
            .scalar()
            .await?;
            assert_eq!(stored.as_deref(), Some(currency), "{path}");
        }
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_chart_added_during_a_change_of_the_functional_currency_follows_it(_app: Application) -> laravel::Result<()> {
    in_own_database(async |mut books| {
        let ws_id = books.ws_id;
        // The chart brings this account back.
        db::query!("DELETE FROM accounts WHERE workspace_id = {ws_id} AND account_number = '60200'")
            .delete()
            .await?;
        // As when the functional currency changes: the business is locked, and then its accounts.
        let lock_business = format!("BEGIN; SELECT id FROM workspaces WHERE id = '{ws_id}' FOR UPDATE");
        books.colleague.batch(&lock_business).await?;
        let change_currency = format!(
            "UPDATE accounts SET currency_code = 'USD' WHERE workspace_id = '{ws_id}';
             UPDATE workspaces SET functional_currency = 'USD' WHERE id = '{ws_id}'"
        );
        let (applied, changed) = tokio::join!(
            books
                .app
                .post("/w/two-people-co/accounts/presets/apply")
                .acting_as(&books.owner)
                .json(json!({ "preset_id": "philippines_smb" })),
            finish_once_waited_for(&mut books.colleague, 1, &change_currency),
        );
        changed?;
        assert_eq!(applied.status(), 200, "{}", applied.text());
        assert!(applied.json()["created"].as_u64() > Some(0), "{}", applied.json());
        let currencies: Vec<String> =
            db::query!("SELECT DISTINCT currency_code FROM accounts WHERE workspace_id = {ws_id}")
                .select_as()
                .await?;
        assert_eq!(currencies, ["USD"]);
        Ok(())
    })
    .await
}
