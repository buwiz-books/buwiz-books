use app::accounting::{
    AccountService, CreateAccountInput, CreateJournalInput, JournalLineInput, JournalService, ReportService,
    TransactionKind,
};
use app::models::{User, WorkspaceRole};
use app::tenancy::with_workspace_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use laravel::time::civil::Date;
use serde_json::{Value, json};

const SLUG: &str = "bulk-cash-co";

fn d(s: &str) -> Decimal {
    s.parse().expect("valid decimal")
}

fn dt(s: &str) -> Date {
    s.parse().expect("valid ISO date")
}

struct Books {
    owner: User,
    ws_id: Uuid,
    bank: Uuid,
    second_bank: Uuid,
    card: Uuid,
    bank_fees: Uuid,
    utilities: Uuid,
    rent: Uuid,
}

impl Books {
    async fn within<T, Fut>(&self, work: impl FnOnce() -> Fut + Send + 'static) -> T
    where
        T: Send + 'static,
        Fut: Future<Output = laravel::Result<T>> + Send + 'static,
    {
        with_workspace_context(
            self.ws_id,
            Some(self.owner.id as i64),
            WorkspaceRole::Owner,
            async move |_| work().await,
        )
        .await
        .expect("workspace work")
    }

    /// Posts `debit` against `credit`; the debit line comes first, as in an imported payment.
    async fn entry(&self, debit: Uuid, credit: Uuid, post: bool) -> Uuid {
        let (ws_id, owner_id) = (self.ws_id, self.owner.id as i64);
        let line = |account_id, debit: &str, credit: &str| JournalLineInput {
            account_id,
            description: None,
            debit: d(debit),
            credit: d(credit),
            party_id: None,
            tax_code_id: None,
            dimension_id: None,
        };
        let input = CreateJournalInput {
            entry_date: dt("2026-11-10"),
            transaction_type: TransactionKind::PayOut,
            description: "Electric bill".into(),
            reference: None,
            currency_code: "PHP".into(),
            exchange_rate: None,
            party_id: None,
            idempotency_key: None,
            lines: vec![line(debit, "2500.00", "0"), line(credit, "0", "2500.00")],
        };
        self.within(move || async move {
            Ok(JournalService::create_journal(ws_id, "PHP", owner_id, input, post)
                .await?
                .header
                .id)
        })
        .await
    }

    async fn change_account(&self, app: &Application, entry: Uuid, to: Uuid, viewing: Option<Uuid>) -> Value {
        let mut body = json!({ "ids": [entry], "updates": { "account_id": to } });
        if let Some(account) = viewing {
            body["line_account_id"] = json!(account);
        }
        let response = app
            .patch(format!("/w/{SLUG}/transactions/batch"))
            .acting_as(&self.owner)
            .json(body)
            .await;
        response.assert_status(200);
        response.json()
    }

    async fn change(&self, app: &Application, entries: &[Uuid], updates: Value) -> Value {
        let response = app
            .patch(format!("/w/{SLUG}/transactions/batch"))
            .acting_as(&self.owner)
            .json(json!({ "ids": entries, "updates": updates }))
            .await;
        response.assert_status(200);
        response.json()
    }

    /// The entry that cancels `entry`, and the one that replaces it.
    async fn cancelling_and_replacing(&self, entry: Uuid) -> (Uuid, Uuid) {
        self.within(move || async move {
            let cancelling = db::query!("SELECT id FROM journal_headers WHERE reverses_journal_id = {entry}")
                .scalar()
                .await?;
            let replacing = db::query!("SELECT id FROM journal_headers WHERE replaces_journal_id = {entry}")
                .scalar()
                .await?;
            Ok((cancelling.expect("a reversal"), replacing.expect("a replacement")))
        })
        .await
    }

    async fn dimension(&self, kind: &'static str, code: &'static str) -> Uuid {
        let (ws_id, id) = (self.ws_id, str::uuid());
        self.within(move || async move {
            db::query!(
                "INSERT INTO dimensions (id, workspace_id, dimension_type, code, name, is_active)
                 VALUES ({id}, {ws_id}, {kind}, {code}, {code}, TRUE)"
            )
            .insert()
            .await
        })
        .await;
        id
    }

    async fn entry_count(&self) -> i64 {
        let ws_id = self.ws_id;
        self.within(move || async move {
            let count = db::query!("SELECT COUNT(*) FROM journal_headers WHERE workspace_id = {ws_id}")
                .scalar()
                .await?;
            Ok(count.unwrap_or(0))
        })
        .await
    }

    async fn balance(&self, account: Uuid) -> Decimal {
        let ws_id = self.ws_id;
        self.within(move || async move {
            let report = ReportService::trial_balance(ws_id, None, dt("2026-12-31")).await?;
            Ok(report
                .rows
                .into_iter()
                .filter(|row| row.account_id == account)
                .fold(Decimal::from(0), |sum, row| sum + (row.total_debit - row.total_credit)))
        })
        .await
    }
}

async fn books(app: &Application) -> Books {
    let password = Password::from("BulkCash!2026");
    let owner = create!(User {
        name: "Ana Reyes",
        email: "bulk-cash@example.com",
        email_verified_at: laravel::now(),
        password: &password
    })
    .await
    .expect("create user");
    let created = app
        .post("/workspaces")
        .acting_as(&owner)
        .json(json!({
            "name": "Bulk Cash Co",
            "slug": SLUG,
            "functional_currency": "PHP",
            "coa_preset": "philippines_smb",
        }))
        .await;
    created.assert_status(201);
    let ws_id: Uuid = created.json()["workspace"]["id"].as_str().unwrap().parse().unwrap();

    let ids = with_workspace_context(ws_id, Some(owner.id as i64), WorkspaceRole::Owner, async move |_| {
        let mut ids = Vec::new();
        // The subtypes the category form offers.
        for (name, kind, subtype) in [
            ("BPI Checking", "asset", "bank_accounts"),
            ("BDO Savings", "asset", "bank_accounts"),
            ("Visa", "liability", "credit_cards"),
            ("Bank Fees", "expense", "bank_accounts"),
        ] {
            let input = CreateAccountInput {
                parent_id: None,
                account_number: String::new(),
                name: name.into(),
                account_type: kind.into(),
                subtype: Some(subtype.into()),
                currency_code: None,
                description: None,
                bir_income_category: None,
                vat_classification: None,
                is_vat_exempt: Default::default(),
                default_atc_code: None,
            };
            ids.push(AccountService::create(ws_id, "PHP", input).await?.id);
        }
        let accounts = AccountService::list(ws_id).await?;
        for number in ["60400", "60200"] {
            ids.push(
                accounts
                    .iter()
                    .find(|a| a.account_number == number)
                    .expect("account")
                    .id,
            );
        }
        Ok(ids)
    })
    .await
    .expect("accounts");

    Books {
        owner,
        ws_id,
        bank: ids[0],
        second_bank: ids[1],
        card: ids[2],
        bank_fees: ids[3],
        utilities: ids[4],
        rent: ids[5],
    }
}

#[laravel::test]
async fn a_category_change_keeps_the_money_line(app: Application) {
    let books = books(&app).await;
    let mut paid = Decimal::from(0);
    for money in [books.bank, books.card] {
        for viewing in [None, Some(money), Some(books.utilities)] {
            let entry = books.entry(books.utilities, money, true).await;
            let before = books.balance(money).await;
            let result = books.change_account(&app, entry, books.rent, viewing).await;
            paid += d("2500.00");

            assert_eq!(result["updated_count"], 1, "viewing {viewing:?}: {result}");
            assert_eq!(books.balance(money).await, before, "viewing {viewing:?}");
            assert_eq!(books.balance(books.utilities).await, Decimal::from(0));
            assert_eq!(books.balance(books.rent).await, paid);
        }
    }
}

#[laravel::test]
async fn picking_another_bank_moves_the_payment_to_it(app: Application) {
    let books = books(&app).await;
    let entry = books.entry(books.utilities, books.bank, true).await;

    let result = books
        .change_account(&app, entry, books.second_bank, Some(books.utilities))
        .await;
    assert_eq!(result["updated_count"], 1, "{result}");
    assert_eq!(books.balance(books.bank).await, Decimal::from(0));
    assert_eq!(books.balance(books.second_bank).await, d("-2500.00"));
    assert_eq!(books.balance(books.utilities).await, d("2500.00"));
}

#[laravel::test]
async fn picking_a_bank_as_the_category_makes_a_transfer(app: Application) {
    let books = books(&app).await;
    for viewing in [None, Some(books.bank)] {
        let entry = books.entry(books.utilities, books.bank, true).await;
        let before = books.balance(books.bank).await;
        let result = books.change_account(&app, entry, books.second_bank, viewing).await;
        assert_eq!(result["updated_count"], 1, "viewing {viewing:?}: {result}");
        assert_eq!(books.balance(books.bank).await, before, "viewing {viewing:?}");
        assert_eq!(books.balance(books.utilities).await, Decimal::from(0));
    }
    assert_eq!(books.balance(books.second_bank).await, d("5000.00"));
}

#[laravel::test]
async fn an_account_that_is_not_on_the_entry_does_not_block_the_change(app: Application) {
    let books = books(&app).await;
    let entry = books.entry(books.utilities, books.bank, true).await;
    let result = books.change_account(&app, entry, books.rent, Some(books.card)).await;
    assert_eq!(result["updated_count"], 1, "{result}");
    assert_eq!(books.balance(books.bank).await, d("-2500.00"));
    assert_eq!(books.balance(books.rent).await, d("2500.00"));
}

#[laravel::test]
async fn an_account_cannot_be_on_both_sides_of_an_entry(app: Application) {
    let books = books(&app).await;
    let entry = books.entry(books.utilities, books.bank, true).await;
    for viewing in [None, Some(books.bank)] {
        let result = books.change_account(&app, entry, books.bank, viewing).await;
        assert_eq!(result["updated_count"], 0, "viewing {viewing:?}: {result}");
    }
    assert_eq!(books.balance(books.bank).await, d("-2500.00"));
    assert_eq!(books.balance(books.utilities).await, d("2500.00"));
}

#[laravel::test]
async fn an_expense_with_a_bank_subtype_is_a_category(app: Application) {
    let books = books(&app).await;
    let entry = books.entry(books.bank_fees, books.bank, true).await;
    let result = books.change_account(&app, entry, books.rent, None).await;
    assert_eq!(result["updated_count"], 1, "{result}");
    assert_eq!(books.balance(books.bank).await, d("-2500.00"));
    assert_eq!(books.balance(books.rent).await, d("2500.00"));
}

#[laravel::test]
async fn a_department_change_applies_when_viewing_a_parent_account(app: Application) {
    let books = books(&app).await;
    let created = app
        .post(format!("/w/{SLUG}/transactions"))
        .acting_as(&books.owner)
        .json(json!({
            "entry_date": "2026-11-10",
            "transaction_type": "journal",
            "description": "Accrued electricity",
            "post": true,
            "lines": [
                { "account_id": books.utilities, "debit": "2500.00", "credit": "0" },
                { "account_id": books.bank, "debit": "0", "credit": "2500.00" },
            ],
        }))
        .await;
    created.assert_status(201);
    let entry: Uuid = created.json()["transaction"]["header"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let (ws_id, department) = (books.ws_id, str::uuid());
    books
        .within(move || async move {
            db::query!(
                "INSERT INTO dimensions (id, workspace_id, dimension_type, code, name, is_active)
                 VALUES ({department}, {ws_id}, 'department', 'OPS', 'Operations', TRUE)"
            )
            .insert()
            .await
        })
        .await;

    // An account that is not on the entry, as when a parent account is open.
    app.patch(format!("/w/{SLUG}/transactions/batch"))
        .acting_as(&books.owner)
        .json(json!({
            "ids": [entry],
            "updates": { "department_id": department },
            "line_account_id": books.rent,
        }))
        .await
        .assert_status(200);

    let saved = books
        .within(move || async move { JournalService::get_journal(ws_id, entry).await })
        .await;
    assert!(saved.lines.iter().all(|line| line.dimension_id == Some(department)));
}

#[laravel::test]
async fn a_category_change_leaves_an_entry_and_its_reversal_as_they_are(app: Application) {
    let books = books(&app).await;
    let original = books.entry(books.utilities, books.bank, true).await;
    books.change_account(&app, original, books.rent, None).await;
    let (cancelling, replacing) = books.cancelling_and_replacing(original).await;

    for category in [books.rent, books.bank_fees] {
        let result = books
            .change(
                &app,
                &[original, cancelling, replacing],
                json!({ "account_id": category }),
            )
            .await;
        assert_eq!(result["skipped_ids"], json!([original, cancelling]), "{result}");
        assert_eq!(
            result["errors"][1]["message"],
            "This entry cancels another one and cannot be edited"
        );
        assert_eq!(books.balance(books.utilities).await, d("0"));
        assert_eq!(books.balance(category).await, d("2500.00"));
    }
    assert_eq!(books.balance(books.rent).await, d("0"));
}

#[laravel::test]
async fn a_category_change_after_a_party_change_moves_the_live_entry_only(app: Application) {
    let books = books(&app).await;
    let original = books.entry(books.utilities, books.bank, true).await;
    let (ws_id, party) = (books.ws_id, str::uuid());
    books
        .within(move || async move {
            db::query!(
                "INSERT INTO parties (id, workspace_id, name, party_type, is_active)
                 VALUES ({party}, {ws_id}, 'Meralco', 'vendor', TRUE)"
            )
            .insert()
            .await
        })
        .await;
    books.change(&app, &[original], json!({ "party_id": party })).await;
    let (cancelling, replacing) = books.cancelling_and_replacing(original).await;

    let result = books
        .change(
            &app,
            &[original, cancelling, replacing],
            json!({ "account_id": books.rent }),
        )
        .await;
    assert_eq!(result["updated_count"], 1, "{result}");
    assert_eq!(books.balance(books.utilities).await, d("0"));
    assert_eq!(books.balance(books.rent).await, d("2500.00"));
}

#[laravel::test]
async fn a_department_change_leaves_an_entry_and_its_reversal_as_they_are(app: Application) {
    let books = books(&app).await;
    let department = books.dimension("department", "OPS").await;
    let original = books.entry(books.utilities, books.bank, true).await;
    books.change_account(&app, original, books.rent, None).await;
    let (cancelling, _) = books.cancelling_and_replacing(original).await;

    let result = books
        .change(&app, &[original, cancelling], json!({ "department_id": department }))
        .await;
    assert_eq!(result["skipped_ids"], json!([original, cancelling]), "{result}");
}

#[laravel::test]
async fn ledger_rows_tell_which_entries_are_reversed_and_which_reverse(app: Application) {
    let books = books(&app).await;
    let original = books.entry(books.utilities, books.bank, true).await;
    books.change_account(&app, original, books.rent, None).await;
    let (cancelling, replacing) = books.cancelling_and_replacing(original).await;

    let ledger = app
        .get(format!(
            "/w/{SLUG}/transactions?account_id={}&date_from=2026-11-01&date_to=2026-11-30",
            books.bank
        ))
        .acting_as(&books.owner)
        .await;
    ledger.assert_status(200);
    let ledger: Value = ledger.json();
    for (entry, is_reversed, is_reversal) in [
        (original, true, false),
        (cancelling, false, true),
        (replacing, false, false),
    ] {
        let row = ledger["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .find(|row| row["id"] == json!(entry))
            .expect("a row of the entry");
        assert_eq!(row["is_reversed"], is_reversed, "{row}");
        assert_eq!(row["is_reversal"], is_reversal, "{row}");
    }
}

#[laravel::test]
async fn a_change_to_what_an_entry_already_has_leaves_it_alone(app: Application) {
    let books = books(&app).await;
    let (ws_id, party) = (books.ws_id, str::uuid());
    books
        .within(move || async move {
            db::query!(
                "INSERT INTO parties (id, workspace_id, name, party_type, is_active)
                 VALUES ({party}, {ws_id}, 'Meralco', 'vendor', TRUE)"
            )
            .insert()
            .await
        })
        .await;
    let department = books.dimension("department", "OPS").await;
    let location = books.dimension("location", "MKT").await;
    let bill = books.entry(books.rent, books.bank, true).await;
    let all = json!({
        "account_id": books.rent, "party_id": party, "department_id": department, "location_id": location,
    });
    books.change(&app, &[bill], all.clone()).await;
    let (_, posted) = books.cancelling_and_replacing(bill).await;
    let draft = books.entry(books.rent, books.bank, false).await;
    books.change(&app, &[draft], all.clone()).await;
    let count = books.entry_count().await;

    for updates in [
        json!({ "account_id": books.rent }),
        json!({ "party_id": party }),
        json!({ "department_id": department, "location_id": location }),
        all,
    ] {
        let result = books.change(&app, &[posted, draft], updates).await;
        assert_eq!(
            result,
            json!({ "updated_count": 0, "unchanged_count": 2, "skipped_ids": [], "errors": [] })
        );
    }
    assert_eq!(books.entry_count().await, count);

    // An entry can have its party without one on its lines.
    let of_the_entry = books.entry(books.rent, books.bank, false).await;
    let owner_id = books.owner.id as i64;
    books
        .within(move || async move {
            db::query!("UPDATE journal_headers SET party_id = {party} WHERE id = {of_the_entry}")
                .update()
                .await?;
            JournalService::post_draft(ws_id, owner_id, of_the_entry).await
        })
        .await;
    let result = books.change(&app, &[of_the_entry], json!({ "party_id": party })).await;
    assert_eq!(result["unchanged_count"], 1, "{result}");
    let count = count + 1;
    assert_eq!(books.entry_count().await, count);

    // Next to a party that is already set, a new department is an edit in place.
    let other_department = books.dimension("department", "SALES").await;
    let result = books
        .change(
            &app,
            &[posted],
            json!({ "party_id": party, "department_id": other_department }),
        )
        .await;
    assert_eq!(result["updated_count"], 1, "{result}");
    assert_eq!(books.entry_count().await, count);
    let saved = books
        .within(move || async move { JournalService::get_journal(ws_id, posted).await })
        .await;
    assert!(
        saved
            .lines
            .iter()
            .all(|line| line.dimension_id == Some(other_department))
    );
}

#[laravel::test]
async fn a_bulk_request_over_the_limit_is_refused_with_the_limit(app: Application) {
    let books = books(&app).await;
    let mut entries = vec![books.entry(books.utilities, books.bank, true).await];
    entries.push(books.entry(books.utilities, books.bank, false).await);
    entries.resize_with(501, str::uuid);

    let path = format!("/w/{SLUG}/transactions/batch");
    let change = json!({ "ids": entries, "updates": { "account_id": books.rent } });
    for request in [
        app.patch(&path).json(change),
        app.delete(&path).json(json!({ "ids": entries })),
    ] {
        let refused = request.acting_as(&books.owner).await;
        refused.assert_status(422);
        assert_eq!(
            refused.json()["message"],
            "You selected 501 transactions. The limit is 500. Select fewer and repeat this for the rest."
        );
    }
    assert_eq!(books.entry_count().await, 2);
    assert_eq!(books.balance(books.utilities).await, d("2500.00"));
}

#[laravel::test]
async fn a_category_change_without_one_clear_category_is_refused(app: Application) {
    let books = books(&app).await;
    let transfer = books.entry(books.second_bank, books.bank, true).await;
    let accrual = books.entry(books.utilities, books.rent, true).await;

    for (entry, viewing) in [(transfer, None), (transfer, Some(books.bank)), (accrual, None)] {
        let result = books.change_account(&app, entry, books.rent, viewing).await;
        assert_eq!(result["updated_count"], 0, "{result}");
        assert_eq!(result["errors"].as_array().expect("errors").len(), 1);
    }
    assert_eq!(books.balance(books.bank).await, d("-2500.00"));
    assert_eq!(books.balance(books.second_bank).await, d("2500.00"));
    assert_eq!(books.balance(books.utilities).await, d("2500.00"));
}

#[laravel::test]
async fn dashboard_cash_equals_cash_flow_ending_cash(app: Application) {
    let books = books(&app).await;
    books.entry(books.utilities, books.bank, true).await;
    books.entry(books.utilities, books.card, true).await;
    books.entry(books.bank_fees, books.bank, true).await;

    let ws_id = books.ws_id;
    for (from, to) in [("2026-11-01", "2026-11-30"), ("2026-12-01", "2026-12-31")] {
        let (dashboard, cash_flow) = books
            .within(move || async move {
                let dashboard = ReportService::dashboard_summary(ws_id, dt(to)).await?;
                let cash_flow = ReportService::cash_flow(ws_id, dt(from), dt(to)).await?;
                Ok((dashboard.cash_on_hand, cash_flow.ending_cash))
            })
            .await;
        assert_eq!(dashboard, d("-5000.00"), "{from}");
        assert_eq!(dashboard, cash_flow, "{from}");
    }
}

#[laravel::test]
async fn a_draft_cannot_be_matched_as_the_duplicate(app: Application) {
    let books = books(&app).await;
    let posted = books.entry(books.utilities, books.bank, true).await;
    let draft = books.entry(books.utilities, books.bank, false).await;
    let pair = json!({ "canonical_transaction_id": posted, "duplicate_transaction_id": draft });

    let preview = app
        .post(format!("/w/{SLUG}/transactions/match/preview"))
        .acting_as(&books.owner)
        .json(pair.clone())
        .await;
    preview.assert_status(200);
    assert_eq!(preview.json()["can_merge"], false);

    let mut confirm = pair;
    confirm["reason"] = json!("Same bill");
    confirm["idempotency_key"] = json!("draft-duplicate");
    let refused = app
        .post(format!("/w/{SLUG}/transactions/match"))
        .acting_as(&books.owner)
        .json(confirm)
        .await;
    refused.assert_status(422);
    assert!(
        refused.json()["message"]
            .as_str()
            .unwrap_or_default()
            .contains("is a draft")
    );
}
