use app::models::{User, WorkspaceRole};
use app::tenancy::with_workspace_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::MakesHttpRequests;
use serde_json::{Value, json};

const SLUG: &str = "refused-co";
// PostgreSQL refuses this character in a text, and nothing before it checks for one.
const REFUSED: &str = "Not\u{0}text";
const REFUSED_MESSAGE: &str = "The database refused it. Whoever runs Books can find the reason in the server log.";

struct Books<'a> {
    app: &'a Application,
    owner: User,
    ws_id: Uuid,
    accounts: Value,
}

impl<'a> Books<'a> {
    async fn open(app: &'a Application) -> Self {
        let password = Password::from("Refused!2026");
        let owner = create!(User {
            name: "Ana Reyes",
            email: "refused@example.com",
            email_verified_at: laravel::now(),
            password: &password,
        })
        .await
        .expect("create user");
        let created = app
            .post("/workspaces")
            .acting_as(&owner)
            .json(json!({
                "name": "Refused Co",
                "slug": SLUG,
                "functional_currency": "PHP",
                "coa_preset": "philippines_smb",
            }))
            .await;
        created.assert_status(201);
        let ws_id = created.json()["workspace"]["id"].as_str().unwrap().parse().unwrap();
        let accounts = app.get(format!("/w/{SLUG}/accounts")).acting_as(&owner).await.json();
        Self {
            app,
            owner,
            ws_id,
            accounts: accounts["accounts"].clone(),
        }
    }

    fn account(&self, number: &str) -> &str {
        self.accounts
            .as_array()
            .or_else(|| self.accounts["data"].as_array())
            .expect("accounts")
            .iter()
            .find(|account| account["account_number"] == number)
            .and_then(|account| account["id"].as_str())
            .expect("preset account")
    }

    async fn send(&self, path: &str, body: Value) -> Value {
        let response = self
            .app
            .post(format!("/w/{SLUG}/transactions/import/{path}"))
            .acting_as(&self.owner)
            .json(body)
            .await;
        response.assert_status(200);
        response.json()
    }

    /// Each row is (amount, description).
    async fn bank_import(&self, step: &str, rows: &[(&str, &str)]) -> Value {
        let rows: Vec<Value> = rows
            .iter()
            .enumerate()
            .map(|(index, (amount, description))| {
                json!({ "row": index + 1, "date": "2026-12-01", "amount": amount, "description": description })
            })
            .collect();
        self.send(
            &format!("bank/{step}"),
            json!({
                "bank_account_id": self.account("10200"),
                "default_category_id": self.account("40100"),
                "post": true,
                "rows": rows,
            }),
        )
        .await
    }

    /// Each journal is (reference, amount, memo). It has a line for each half of the amount and one for all of it.
    async fn journal_import(&self, step: &str, journals: &[(&str, &str, &str, &str)]) -> Value {
        let mut rows = Vec::new();
        for (reference, half, total, memo) in journals {
            for (account, debit, credit) in [("60100", half, &"0"), ("60200", half, &"0"), ("10200", &"0", total)] {
                rows.push(json!({
                    "row": rows.len() + 1,
                    "reference_number": reference,
                    "date": "2026-12-01",
                    "category_number": account,
                    "debit": debit,
                    "credit": credit,
                    "memo": memo,
                }));
            }
        }
        self.send(
            &format!("journals/{step}"),
            json!({ "date_format": "YYYY-MM-DD", "post": true, "rows": rows }),
        )
        .await
    }

    async fn descriptions(&self) -> Vec<String> {
        let ws_id = self.ws_id;
        with_workspace_context(
            ws_id,
            Some(self.owner.id as i64),
            WorkspaceRole::Owner,
            async move |_| {
                db::query!("SELECT description FROM journal_headers WHERE workspace_id = {ws_id} ORDER BY entry_number")
                    .select_as()
                    .await
            },
        )
        .await
        .expect("descriptions")
    }

    /// Two drafts, and one between them that the database refuses to change, and is too busy to delete.
    async fn drafts(&self) -> Vec<Value> {
        db::query!(
            "CREATE FUNCTION refuse_change() RETURNS trigger LANGUAGE plpgsql
             AS $$ BEGIN
                 IF TG_OP = 'DELETE' THEN RAISE deadlock_detected; END IF;
                 RAISE foreign_key_violation;
             END $$"
        )
        .statement()
        .await
        .expect("create function");
        db::query!(
            "CREATE TRIGGER refuse_change BEFORE UPDATE OR DELETE ON journal_headers
             FOR EACH ROW WHEN (OLD.description = 'Linked') EXECUTE FUNCTION refuse_change()"
        )
        .statement()
        .await
        .expect("create trigger");

        let mut ids = Vec::new();
        for description in ["First", "Linked", "Last"] {
            let created = self
                .app
                .post(format!("/w/{SLUG}/transactions"))
                .acting_as(&self.owner)
                .json(json!({
                    "entry_date": "2026-12-01",
                    "transaction_type": "pay_out",
                    "description": description,
                    "currency_code": "PHP",
                    "lines": [
                        { "account_id": self.account("60400"), "debit": "100", "credit": "0" },
                        { "account_id": self.account("10200"), "debit": "0", "credit": "100" },
                    ],
                }))
                .await;
            created.assert_status(201);
            ids.push(created.json()["transaction"]["header"]["id"].clone());
        }
        ids
    }
}

#[laravel::test]
async fn a_refused_bank_row_leaves_the_others(app: Application) {
    let books = Books::open(&app).await;
    let result = books
        .bank_import(
            "commit",
            &[("1500", "Client deposit"), ("-80", REFUSED), ("-250", "Grab ride")],
        )
        .await;

    assert_eq!(
        (&result["imported"], &result["failed"]),
        (&json!(2), &json!(1)),
        "{result}"
    );
    assert_eq!(result["results"][1]["error"], REFUSED_MESSAGE);
    assert_eq!(books.descriptions().await, ["Client deposit", "Grab ride"]);
}

#[laravel::test]
async fn a_refused_journal_leaves_the_others(app: Application) {
    let books = Books::open(&app).await;
    let result = books
        .journal_import(
            "commit",
            &[
                ("JV-1", "50", "100", "Rent"),
                ("JV-2", "50", "100", REFUSED),
                ("JV-3", "50", "100", "Water"),
            ],
        )
        .await;

    assert_eq!(
        (&result["imported"], &result["failed"]),
        (&json!(2), &json!(1)),
        "{result}"
    );
    assert_eq!(result["results"][1]["error"], REFUSED_MESSAGE);
    assert_eq!(books.descriptions().await, ["Rent", "Water"]);
}

#[laravel::test]
async fn a_refused_statement_line_leaves_the_others(app: Application) {
    let books = Books::open(&app).await;
    let create = async |path: &str, body: Value| {
        let created = app
            .post(format!("/w/{SLUG}/{path}"))
            .acting_as(&books.owner)
            .json(body)
            .await;
        created.assert_status(201);
        created.json()
    };
    let account = create(
        "financial-accounts",
        json!({ "account_id": books.account("10200"), "name": "Checking", "account_kind": "bank" }),
    )
    .await;
    let reconciliation = create(
        "reconciliations",
        json!({
            "financial_account_id": account["financial_account"]["id"],
            "statement_start_date": "2026-12-01",
            "statement_end_date": "2026-12-31",
            "statement_ending_balance": "1250",
        }),
    )
    .await;
    let id = reconciliation["reconciliation"]["id"].as_str().expect("an ID");
    let add = async |lines: &[(&str, &str, &str)]| {
        let lines: Vec<Value> = lines
            .iter()
            .map(|(date, description, amount)| {
                json!({ "transaction_date": date, "description": description, "amount": amount })
            })
            .collect();
        app.post(format!("/w/{SLUG}/reconciliations/{id}/statement-lines"))
            .acting_as(&books.owner)
            .json(json!({ "lines": lines }))
            .await
    };

    let result = add(&[
        ("2026-12-01", "Client deposit", "1500"),
        ("12/02/2026", "Wrong format", "-80"),
        ("2026-11-31", "No such day", "-80"),
        ("2026-12-02", REFUSED, "-80"),
        ("2026-12-02", "Too large", "1000000000000"),
        ("2026-12-03T09:30:00", "Grab ride", "-250"),
    ])
    .await;
    result.assert_status(201);
    let result = result.json();
    let added: Vec<&Value> = result["statement_lines"]
        .as_array()
        .expect("lines")
        .iter()
        .map(|line| &line["description"])
        .collect();
    assert_eq!(added, ["Client deposit", "Grab ride"]);
    assert_eq!(
        result["errors"],
        json!([
            { "index": 1, "message": "'12/02/2026' is not a valid date in the form YYYY-MM-DD" },
            { "index": 2, "message": "'2026-11-31' is not a valid date in the form YYYY-MM-DD" },
            { "index": 3, "message": REFUSED_MESSAGE },
            { "index": 4, "message": "An amount is too large." },
        ])
    );

    let result = add(&[("2026-12-02", "Nothing", "0")]).await;
    result.assert_status(200);
    assert_eq!(
        result.json(),
        json!({
            "statement_lines": [],
            "errors": [{ "index": 0, "message": "Statement line amount cannot be zero" }],
        })
    );
}

#[laravel::test]
async fn the_check_finds_amounts_that_do_not_fit_in_the_ledger(app: Application) {
    let books = Books::open(&app).await;
    let rows = [
        ("999999999999.99999999", "Largest"),
        ("1000000000000", "Too large"),
        ("-1000000000000", "Too small"),
    ];
    let checked = books.bank_import("validate", &rows).await;
    let too_large = "is too large (the limit is 12 digits before the decimal point)";
    assert_eq!(checked["valid_count"], 1, "{checked}");
    assert_eq!(
        checked["rows"][1]["errors"],
        json!([format!("Amount 1000000000000 {too_large}")])
    );
    assert_eq!(
        checked["rows"][2]["errors"],
        json!([format!("Amount -1000000000000 {too_large}")])
    );
    let saved = books.bank_import("commit", &rows).await;
    assert_eq!(saved["results"][1]["error"], checked["rows"][1]["errors"][0]);
    assert_eq!(books.descriptions().await, ["Largest"]);

    // Each line fits, but not their total.
    let journals = [("JV-1", "500000000000", "1000000000000", "Too large")];
    let checked = books.journal_import("validate", &journals).await;
    let saved = books.journal_import("commit", &journals).await;
    for error in [&checked["groups"][0]["errors"][0], &saved["results"][0]["error"]] {
        assert!(
            error.as_str().is_some_and(|error| error.ends_with(too_large)),
            "{checked} {saved}"
        );
    }
    assert_eq!(books.descriptions().await, ["Largest"]);
}

#[laravel::test]
async fn a_refused_change_leaves_the_other_entries_changed(app: Application) {
    let books = Books::open(&app).await;
    let drafts = books.drafts().await;
    let result = app
        .patch(format!("/w/{SLUG}/transactions/batch"))
        .acting_as(&books.owner)
        .json(json!({ "ids": drafts, "updates": { "account_id": books.account("60200") } }))
        .await;

    result.assert_status(200);
    let result = result.json();
    assert_eq!(result["updated_count"], 2, "{result}");
    assert_eq!(
        result["errors"],
        json!([{ "id": drafts[1], "message": REFUSED_MESSAGE }])
    );
}

#[laravel::test]
async fn a_refused_deletion_leaves_the_other_entries_deleted(app: Application) {
    let books = Books::open(&app).await;
    let drafts = books.drafts().await;
    let result = app
        .delete(format!("/w/{SLUG}/transactions/batch"))
        .acting_as(&books.owner)
        .json(json!({ "ids": drafts }))
        .await;

    result.assert_status(200);
    let result = result.json();
    assert_eq!(result["deleted_count"], 2, "{result}");
    assert_eq!(
        result["errors"],
        json!([{ "id": drafts[1], "message": "Someone else was changing it at the same moment. Try again." }])
    );
    assert_eq!(books.descriptions().await, ["Linked"]);
}
