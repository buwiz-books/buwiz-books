use app::accounting::parse_import_date;
use app::models::User;
use app::tenancy::with_admin_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::{InteractsWithDatabase, MakesHttpRequests};
use serde_json::{Value, json};
use tokio::sync::oneshot;

#[path = "support/external_database.rs"]
mod external_database;

const SLUG: &str = "import-co";

struct Books<'a> {
    app: &'a Application,
    owner: User,
    accounts: Vec<Value>,
}

impl<'a> Books<'a> {
    async fn open(app: &'a Application) -> Self {
        let pw = Password::from("Import!2026");
        let owner = create!(User {
            name: "Import Owner",
            email: "import@example.com",
            email_verified_at: laravel::now(),
            password: &pw,
        })
        .await
        .expect("create user");
        app.post("/workspaces")
            .acting_as(&owner)
            .json(json!({
                "name": "Import Co",
                "slug": SLUG,
                "functional_currency": "PHP",
                "timezone": "Asia/Manila",
                "coa_preset": "philippines_smb",
            }))
            .await
            .assert_status(201);
        let mut books = Self {
            app,
            owner,
            accounts: Vec::new(),
        };
        let listed = books.get("accounts").await;
        books.accounts = listed["accounts"]
            .as_array()
            .or_else(|| listed["accounts"]["data"].as_array())
            .expect("accounts")
            .clone();
        books
    }

    fn account(&self, number: &str) -> String {
        self.accounts
            .iter()
            .find(|account| account["account_number"] == number)
            .and_then(|account| account["id"].as_str())
            .expect("preset account")
            .to_string()
    }

    async fn get(&self, path: &str) -> Value {
        let response = self.app.get(format!("/w/{SLUG}/{path}")).acting_as(&self.owner).await;
        response.assert_status(200);
        response.json()
    }

    async fn send(&self, path: &str, body: Value) -> (u16, Value) {
        let response = self
            .app
            .post(format!("/w/{SLUG}/{path}"))
            .acting_as(&self.owner)
            .json(body)
            .await;
        (response.status().as_u16(), response.json())
    }

    async fn create(&self, path: &str, body: Value) -> Value {
        let (status, created) = self.send(path, body).await;
        assert_eq!(status, 201, "{created}");
        created
    }

    async fn party(&self, name: &str, party_type: &str) -> String {
        let created = self
            .create("parties", json!({ "name": name, "party_type": party_type }))
            .await;
        created["party"]["id"].as_str().expect("party id").to_string()
    }

    async fn bank_step(&self, step: &str, bank_id: &str, date_format: &str, rows: &Value) -> (u16, Value) {
        let body = json!({
            "bank_account_id": bank_id,
            "default_category_id": self.account("60100"),
            "date_format": date_format,
            "positive_is_inflow": true,
            "post": step == "commit",
            "rows": rows,
        });
        self.send(&format!("transactions/import/bank/{step}"), body).await
    }

    async fn bank(&self, step: &str, date_format: &str, rows: &Value) -> Value {
        let (status, result) = self.bank_step(step, &self.account("10200"), date_format, rows).await;
        assert_eq!(status, 200, "{result}");
        result
    }

    async fn journals(&self, step: &str, date_format: &str, rows: &Value) -> Value {
        let body = json!({ "date_format": date_format, "post": step == "commit", "rows": rows });
        let (status, result) = self.send(&format!("transactions/import/journals/{step}"), body).await;
        assert_eq!(status, 200, "{result}");
        result
    }

    async fn journal(&self, id: &Value) -> Value {
        let shown = self
            .get(&format!("transactions/{}", id.as_str().expect("journal id")))
            .await;
        shown["transaction"].clone()
    }
}

fn bank_row(row: usize, date: &str, extra: Value) -> Value {
    let mut fields = json!({ "row": row, "date": date, "amount": "100.00", "description": format!("Row {row}") });
    merge(&mut fields, extra);
    fields
}

/// A balanced entry on two lines: rent paid from the bank.
fn journal_rows(reference: &str, date: &str, extra: Value) -> Vec<Value> {
    [("60100", "100.00", ""), ("10200", "", "100.00")]
        .into_iter()
        .enumerate()
        .map(|(index, (number, debit, credit))| {
            let mut fields = json!({
                "row": index + 2,
                "reference_number": reference,
                "date": date,
                "category_number": number,
                "debit": debit,
                "credit": credit,
                "description": "Rent",
            });
            merge(&mut fields, extra.clone());
            fields
        })
        .collect()
}

fn merge(fields: &mut Value, extra: Value) {
    if let (Value::Object(fields), Value::Object(extra)) = (fields, extra) {
        fields.extend(extra);
    }
}

fn texts(list: &Value) -> Vec<&str> {
    list.as_array()
        .expect("a list")
        .iter()
        .map(|text| text.as_str().expect("text"))
        .collect()
}

#[laravel::test]
async fn a_bank_import_books_only_into_an_account_in_the_books_currency(app: Application) {
    let books = Books::open(&app).await;
    let rows = json!([bank_row(2, "2026-12-01", json!({}))]);
    // The linked bank account says in which currency the bank keeps the money. Without one, the account does.
    for (number, currency, linked_currency, refused) in [
        ("10291", "PHP", Some("USD"), true),
        ("10292", "USD", None, true),
        ("10293", "PHP", Some("PHP"), false),
        ("10294", "PHP", None, false),
        ("10295", "USD", Some("PHP"), false),
    ] {
        let account = json!({ "account_number": number, "name": format!("Bank {number}"), "account_type": "asset", "subtype": "checking", "currency_code": currency });
        let created = books.create("accounts", account).await;
        let bank_id = created["account"]["id"].as_str().expect("account id");
        if let Some(currency_code) = linked_currency {
            let link = json!({ "account_id": bank_id, "name": number, "account_kind": "bank", "currency_code": currency_code });
            books.create("financial-accounts", link).await;
        }

        let (_, preview) = books.bank_step("validate", bank_id, "YYYY-MM-DD", &rows).await;
        let (status, result) = books.bank_step("commit", bank_id, "YYYY-MM-DD", &rows).await;
        if refused {
            assert_eq!(preview["valid_count"], 0, "{number}: {preview}");
            let refusal = result["message"].as_str().expect("message");
            assert!(
                refusal.contains("is in USD") && refusal.contains("PHP"),
                "{number}: {refusal}"
            );
            // Only an account without a link can get one.
            assert_eq!(
                refusal.contains("link it under Reconciliations with the currency PHP"),
                linked_currency.is_none(),
                "{number}: {refusal}"
            );
            assert_eq!(texts(&preview["rows"][0]["errors"]), [refusal]);
            assert_eq!(status, 422);
        } else {
            assert_eq!(preview["valid_count"], 1, "{number}: {preview}");
            assert_eq!(result["created"], 1, "{number}: {result}");
        }
    }
    app.assert_database_count("journal_headers", 3).await;
}

#[laravel::test]
async fn a_bank_import_books_in_the_currency_that_was_set_before_the_first_journal(app: Application) {
    let books = Books::open(&app).await;
    app.patch(format!("/w/{SLUG}/settings"))
        .acting_as(&books.owner)
        .json(json!({ "functional_currency": "USD" }))
        .await
        .assert_status(200);

    let rows = json!([bank_row(2, "2026-12-01", json!({}))]);
    let preview = books.bank("validate", "YYYY-MM-DD", &rows).await;
    assert_eq!(preview["valid_count"], 1, "{preview}");
    assert_eq!(texts(&preview["rows"][0]["errors"]), [""; 0]);

    let result = books.bank("commit", "YYYY-MM-DD", &rows).await;
    let entry = books.journal(&result["results"][0]["journal_id"]).await;
    assert_eq!(entry["header"]["currency_code"], "USD");
}

#[laravel::test]
async fn an_automatic_date_format_is_decided_for_the_whole_file(app: Application) {
    let books = Books::open(&app).await;
    for (dates, read) in [
        (&["03/12/2026"][..], &[None][..]),
        (&["25/12/2026", "03/12/2026"], &[Some("2026-12-25"), Some("2026-12-03")]),
        (&["12/25/2026", "12/03/2026"], &[Some("2026-12-25"), Some("2026-12-03")]),
        (
            &["12/25/2026", "25/12/2026", "03/12/2026"],
            &[Some("2026-12-25"), Some("2026-12-25"), None],
        ),
        (
            &["2026-12-03", "2026/12/03", "Dec 3, 2026", "12/12/2026"],
            &[
                Some("2026-12-03"),
                Some("2026-12-03"),
                Some("2026-12-03"),
                Some("2026-12-12"),
            ],
        ),
    ] {
        let rows: Value = dates
            .iter()
            .enumerate()
            .map(|(row, date)| bank_row(row, date, json!({})))
            .collect();
        let preview = books.bank("validate", "AUTO", &rows).await;
        for (row, expected) in preview["rows"].as_array().expect("rows").iter().zip(read) {
            assert_eq!(row["normalized_date"].as_str(), *expected, "{dates:?}");
            if expected.is_none() {
                let [error] = texts(&row["errors"])[..] else {
                    panic!("one error, got {row}")
                };
                assert!(error.contains("month/day or day/month"), "{error}");
            }
        }

        let entries: Value = dates
            .iter()
            .enumerate()
            .flat_map(|(entry, date)| journal_rows(&format!("JE-{entry}"), date, json!({})))
            .collect();
        let preview = books.journals("validate", "AUTO", &entries).await;
        for (group, expected) in preview["groups"].as_array().expect("groups").iter().zip(read) {
            assert_eq!(group["entry_date"].as_str(), *expected, "{dates:?}");
        }
    }

    let rows = json!([
        bank_row(2, "25/12/2026", json!({})),
        bank_row(3, "03/12/2026", json!({}))
    ]);
    let result = books.bank("commit", "AUTO", &rows).await;
    let entry = books.journal(&result["results"][1]["journal_id"]).await;
    assert_eq!(entry["header"]["entry_date"], "2026-12-03");
    let entries: Value = journal_rows("JE-A", "25/12/2026", json!({}))
        .into_iter()
        .chain(journal_rows("JE-B", "03/12/2026", json!({})))
        .collect();
    assert_eq!(books.journals("commit", "AUTO", &entries).await["imported"], 2);
}

#[test]
fn the_server_reads_every_date_format_that_the_import_windows_offer() {
    for window in [
        include_str!("../resources/js/components/ledger/ImportBankTransactionsModal.tsx"),
        include_str!("../resources/js/components/ledger/ImportJournalEntriesModal.tsx"),
    ] {
        let offered: Vec<(&str, &str)> = window
            .lines()
            .filter_map(|line| line.trim().strip_prefix("{ value: '")?.split_once("', label: '"))
            .filter_map(|(format, label)| Some((format, label.split_once('(')?.1.split_once(')')?.0)))
            .collect();
        assert_eq!(offered.len(), 6);
        for (format, example) in offered {
            let date = parse_import_date(example, format).map(|date| date.to_string());
            assert_eq!(date.as_deref(), Ok("2026-12-01"), "{format}");
        }
    }
}

#[test]
fn a_two_digit_year_format_takes_two_digits_only() {
    for (date, read) in [
        ("12/1/26", true),
        ("12/01/2026", false),
        ("12/01/6", false),
        ("12/01/-6", false),
    ] {
        assert_eq!(parse_import_date(date, "MM/DD/YY").is_ok(), read, "{date}");
    }
}

#[laravel::test]
async fn a_name_that_two_records_share_is_not_guessed(app: Application) {
    let books = Books::open(&app).await;
    books.party("Santos Trading", "customer").await;
    books.party("Santos Trading", "vendor").await;
    for (dimension_type, code) in [
        ("department", "OPS"),
        ("department", "OPS2"),
        ("location", "MKT"),
        ("location", "MKT2"),
    ] {
        let name = if dimension_type == "department" {
            "Operations"
        } else {
            "Makati"
        };
        books
            .create(
                "dimensions",
                json!({ "dimension_type": dimension_type, "code": code, "name": name }),
            )
            .await;
    }
    let shared_party = "More than one party is named 'Santos Trading'; the row is saved without a party.";

    let rows = json!([bank_row(2, "2026-12-01", json!({ "party": "santos trading" }))]);
    let preview = books.bank("validate", "YYYY-MM-DD", &rows).await;
    assert_eq!(preview["valid_count"], 1);
    assert_eq!(texts(&preview["rows"][0]["warnings"]).len(), 1);
    let result = books.bank("commit", "YYYY-MM-DD", &rows).await;
    assert_eq!(result["results"][0]["warnings"], preview["rows"][0]["warnings"]);
    let entry = books.journal(&result["results"][0]["journal_id"]).await;
    assert_eq!(entry["header"]["party_id"], Value::Null);

    let mut entries = journal_rows("JE-1", "2026-12-01", json!({}));
    entries[0]["party"] = json!("Santos Trading");
    let entries = Value::Array(entries);
    let preview = books.journals("validate", "YYYY-MM-DD", &entries).await;
    assert_eq!(preview["valid_count"], 1);
    assert_eq!(
        texts(&preview["groups"][0]["warnings"]),
        [format!("Row 2: {shared_party}")]
    );
    let result = books.journals("commit", "YYYY-MM-DD", &entries).await;
    assert_eq!(result["results"][0]["warnings"], preview["groups"][0]["warnings"]);

    for (field, name) in [("department", "Operations"), ("location", "Makati")] {
        let error = format!("Ambiguous {field} '{name}': more than one has this name");
        let rows = json!([bank_row(2, "2026-12-01", json!({ field: name }))]);
        let preview = books.bank("validate", "YYYY-MM-DD", &rows).await;
        assert_eq!(texts(&preview["rows"][0]["errors"]), [error.as_str()]);
        let result = books.bank("commit", "YYYY-MM-DD", &rows).await;
        assert_eq!(result["results"][0]["error"], error);

        let mut entries = journal_rows("JE-2", "2026-12-01", json!({}));
        entries[0][field] = json!(name);
        let preview = books.journals("validate", "YYYY-MM-DD", &Value::Array(entries)).await;
        assert_eq!(texts(&preview["groups"][0]["errors"]), [format!("Row 2: {error}")]);
    }
}

#[laravel::test]
async fn a_name_is_found_when_it_looks_the_same(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app).await;
    let party = books.party("Jose\u{301}  Santos", "vendor").await;
    books
        .create(
            "dimensions",
            json!({ "dimension_type": "location", "code": "CL", "name": "Cafe\u{301} Luz\u{200B}" }),
        )
        .await;
    db::query!("UPDATE accounts SET name = 'Rente\u{301}  Expense' WHERE account_number = '60200'")
        .update()
        .await?;
    let names = json!({ "party": "Jos\u{E9} Santos", "location": "caf\u{E9} luz" });

    let rows = json!([bank_row(2, "2026-12-01", names.clone())]);
    let result = books.bank("commit", "YYYY-MM-DD", &rows).await;
    assert_eq!(texts(&result["results"][0]["warnings"]), Vec::<&str>::new(), "{result}");
    let entry = books.journal(&result["results"][0]["journal_id"]).await;
    assert_eq!(entry["header"]["party_id"], party, "{entry}");

    let mut entries = journal_rows("JE-1", "2026-12-01", names);
    entries[0]["category_number"] = json!("");
    entries[0]["category_name"] = json!("Rent\u{E9} expense");
    let entries = Value::Array(entries);
    let group = books.journals("validate", "YYYY-MM-DD", &entries).await["groups"][0].clone();
    assert_eq!(group["valid"], true, "{group}");
    assert_eq!(group["lines"][0]["account_number"], "60200", "{group}");

    // Two stored names that look the same are not guessed.
    books
        .create(
            "dimensions",
            json!({ "dimension_type": "location", "code": "CL2", "name": "Caf\u{E9} Luz" }),
        )
        .await;
    let rows = json!([bank_row(3, "2026-12-01", json!({ "location": "Caf\u{E9} Luz" }))]);
    let preview = books.bank("validate", "YYYY-MM-DD", &rows).await;
    assert_eq!(
        texts(&preview["rows"][0]["errors"]),
        ["Ambiguous location 'Caf\u{E9} Luz': more than one has this name"]
    );
    Ok(())
}

#[laravel::test]
async fn a_category_number_that_no_active_account_has_is_an_error(app: Application) {
    let books = Books::open(&app).await;
    let name = books
        .accounts
        .iter()
        .find(|account| account["account_number"] == "60100")
        .expect("preset account")["name"]
        .clone();
    let step = async |number: &str, name: &Value| {
        let mut entries = journal_rows("JE-1", "2026-12-01", json!({}));
        entries[0]["category_number"] = json!(number);
        entries[0]["category_name"] = name.clone();
        books.journals("validate", "YYYY-MM-DD", &Value::Array(entries)).await["groups"][0].clone()
    };

    let unknown = step("60999", &name).await;
    assert_eq!(texts(&unknown["errors"]), ["Row 2: No active account has number 60999"]);
    assert_eq!(unknown["lines"][0]["account_id"], Value::Null);

    let by_name = step("", &name).await;
    assert_eq!(by_name["valid"], true, "{by_name}");
    assert_eq!(by_name["lines"][0]["account_number"], "60100");

    let number_wins = step("60100", &json!("Another name")).await;
    assert_eq!(number_wins["valid"], true, "{number_wins}");
    assert_eq!(number_wins["lines"][0]["account_number"], "60100");
    assert_eq!(number_wins["lines"][0]["account_name"], name);
}

#[laravel::test]
async fn a_party_that_is_not_in_the_business_is_named_in_a_warning(app: Application) {
    let books = Books::open(&app).await;
    let party_id = books.party("Peña Trading", "vendor").await;
    let unknown = "Party 'New Supplier' is not in this business; the row is saved without a party.";
    let before_import = format!(
        "{unknown} To keep the party, add it before you import: the same file imported again after that can make a second entry."
    );

    let rows = json!([
        bank_row(2, "2026-12-01", json!({ "party": "New Supplier" })),
        bank_row(3, "2026-12-01", json!({ "party": "PEÑA TRADING" })),
        bank_row(4, "2026-12-01", json!({})),
    ]);
    let preview = books.bank("validate", "YYYY-MM-DD", &rows).await;
    let result = books.bank("commit", "YYYY-MM-DD", &rows).await;
    assert_eq!((&preview["valid_count"], &result["created"]), (&json!(3), &json!(3)));
    for (index, party) in [Value::Null, json!(party_id), Value::Null].into_iter().enumerate() {
        let (previewed, saved) = (
            &preview["rows"][index]["warnings"],
            &result["results"][index]["warnings"],
        );
        if index == 0 {
            assert_eq!(
                (texts(previewed), texts(saved)),
                (vec![before_import.as_str()], vec![unknown])
            );
        } else {
            assert_eq!((previewed, saved), (&json!([]), &json!([])));
        }
        let entry = books.journal(&result["results"][index]["journal_id"]).await;
        assert_eq!(entry["header"]["party_id"], party);
    }

    // A repeat saves nothing, so it has nothing to warn about.
    let again = books.bank("commit", "YYYY-MM-DD", &rows).await;
    assert_eq!(again["already_imported"], 3);
    assert_eq!(again["results"][0]["warnings"], json!([]));

    let mut entries = journal_rows("JE-1", "2026-12-01", json!({ "party": "peña trading" }));
    entries[1]["party"] = json!("New Supplier");
    let entries = Value::Array(entries);
    let preview = books.journals("validate", "YYYY-MM-DD", &entries).await;
    assert_eq!(
        texts(&preview["groups"][0]["warnings"]),
        [format!("Row 3: {before_import}")]
    );
    assert_eq!(preview["groups"][0]["valid"], true);
    let result = books.journals("commit", "YYYY-MM-DD", &entries).await;
    assert_eq!(result["imported"], 1);
    assert_eq!(texts(&result["results"][0]["warnings"]), [format!("Row 3: {unknown}")]);
}

#[laravel::test]
async fn a_journal_file_that_was_imported_before_names_the_existing_entries(app: Application) {
    let books = Books::open(&app).await;
    let file: Value = ["JE-1", "JE-2, part 1", "JE-3", "JE-4"]
        .into_iter()
        .flat_map(|reference| journal_rows(reference, "2026-12-01", json!({ "party": "New Supplier" })))
        .collect();
    let repeats = async |rows: &Value| {
        let preview = books.journals("validate", "YYYY-MM-DD", rows).await;
        let groups = preview["groups"].as_array().expect("groups").clone();
        assert!(groups.iter().all(|group| group["valid"] == true), "{preview}");
        groups
            .into_iter()
            .map(|group| group["possible_duplicate"].clone())
            .collect::<Vec<Value>>()
    };
    assert_eq!(repeats(&file).await, vec![Value::Null; 4]);
    let imported = books.journals("commit", "YYYY-MM-DD", &file).await;

    // The party was not in the business at the first import. The entries are the same ones.
    books.party("New Supplier", "vendor").await;
    let existing = repeats(&file).await;
    for (entry, result) in existing.iter().zip(imported["results"].as_array().expect("results")) {
        assert_eq!(entry["entry_number"], result["entry_number"]);
        assert_eq!(entry["status"], "posted");
    }

    let path = |entry: &Value, step: &str| format!("transactions/{}/{step}", entry["journal_id"].as_str().expect("id"));
    let (status, voided) = books.send(&path(&existing[2], "void"), json!({})).await;
    assert_eq!(status, 200, "{voided}");
    let reversal = json!({ "amendment_date": "2026-12-01", "reason": "Entered twice" });
    let (status, reversed) = books.send(&path(&existing[3], "amend"), reversal).await;
    assert!((200..300).contains(&status), "{reversed}");
    let active = [existing[0].clone(), existing[1].clone(), Value::Null, Value::Null];
    assert_eq!(repeats(&file).await, active);

    // Blanks around the reference in the books do not make another entry.
    let entry_id: Uuid = existing[0]["journal_id"].as_str().expect("id").parse().expect("uuid");
    let padded = "\u{a0}JE-1\t".to_string();
    with_admin_context(async move || {
        db::query!("UPDATE journal_headers SET reference = {padded} WHERE id = {entry_id}")
            .statement()
            .await
    })
    .await
    .expect("pad the reference");
    assert_eq!(repeats(&file).await, active);

    // Another date or another total is another entry.
    let other_date = Value::Array(journal_rows("JE-1", "2026-12-02", json!({})));
    assert_eq!(repeats(&other_date).await, [Value::Null]);
    let mut other_total = journal_rows("JE-1", "2026-12-01", json!({}));
    other_total[0]["debit"] = json!("90.00");
    other_total[1]["credit"] = json!("90.00");
    assert_eq!(repeats(&Value::Array(other_total)).await, [Value::Null]);
}

#[laravel::test]
async fn a_repeated_journal_import_reports_the_entry_that_exists(app: Application) {
    let books = Books::open(&app).await;
    let file: Value = ["JE-1", "JE-2", "JE-3"]
        .into_iter()
        .flat_map(|reference| journal_rows(reference, "2026-12-01", json!({})))
        .collect();
    let first = books.journals("commit", "YYYY-MM-DD", &file).await;
    assert_eq!((&first["imported"], &first["already_imported"]), (&json!(3), &json!(0)));
    assert_eq!(first["results"][0]["outcome"], "created");
    assert_eq!(first["results"][0]["journal_status"], "posted");
    let voided = first["results"][0]["journal_id"].as_str().expect("journal id");
    let (status, _) = books.send(&format!("transactions/{voided}/void"), json!({})).await;
    assert_eq!(status, 200);
    let amended = first["results"][2]["journal_id"].as_str().expect("journal id");
    let reversal = json!({ "amendment_date": "2026-12-01", "reason": "Entered twice" });
    let (status, reversed) = books.send(&format!("transactions/{amended}/amend"), reversal).await;
    assert!((200..300).contains(&status), "{reversed}");

    let again = books.journals("commit", "YYYY-MM-DD", &file).await;
    let counts = (
        &again["imported"],
        &again["already_imported"],
        &again["failed"],
        &again["total"],
    );
    assert_eq!(counts, (&json!(0), &json!(3), &json!(0), &json!(3)));
    for (index, (status, reversed)) in [("void", false), ("posted", false), ("posted", true)]
        .into_iter()
        .enumerate()
    {
        let (before, after) = (&first["results"][index], &again["results"][index]);
        assert_eq!(after["outcome"], "already_imported");
        assert_eq!(after["journal_status"], status);
        assert_eq!(after["journal_reversed"], reversed);
        assert_eq!(after["journal_id"], before["journal_id"]);
        assert_eq!(after["entry_number"], before["entry_number"]);
    }
    // Three entries of the file and one reversal.
    app.assert_database_count("journal_headers", 4).await;

    let logged = with_admin_context(async || {
        db::query!(
            "SELECT string_agg(metadata->>'imported', ',') FROM activity_logs WHERE action = 'journal.batch_imported'"
        )
        .scalar::<String>()
        .await
    })
    .await
    .expect("query");
    assert_eq!(logged.as_deref(), Some("3"), "the log counts new entries only");
}

#[laravel::test]
async fn a_repeated_journal_import_does_not_post_a_draft(app: Application) {
    let books = Books::open(&app).await;
    let rows = journal_rows("JE-1", "2026-12-01", json!({}));
    for (post, outcome) in [(false, "created"), (true, "already_imported")] {
        let (status, result) = books
            .send(
                "transactions/import/journals/commit",
                json!({ "post": post, "rows": rows }),
            )
            .await;
        assert_eq!(status, 200, "{result}");
        assert_eq!(result["results"][0]["outcome"], outcome);
        assert_eq!(result["results"][0]["journal_status"], "draft");
        assert_eq!(
            books.journal(&result["results"][0]["journal_id"]).await["header"]["status"],
            "draft"
        );
    }
    app.assert_database_count("journal_headers", 1).await;
}

/// Runs both requests in sessions of their own. A lock on the number sequences stops them in the middle of the import
/// until both have started.
#[laravel::test]
async fn journal_imports_of_one_file_at_the_same_time_make_each_entry_once(_app: Application) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app("journal_imports").await?;
    let app = external_app.clone();
    let result = external_app
        .scope(async move || {
            let books = Books::open(&app).await;
            let file: Value = (1..=5)
                .flat_map(|entry| journal_rows(&format!("JE-{entry}"), "2026-12-01", json!({})))
                .collect();
            let (locked, start) = oneshot::channel::<()>();
            let (release, released) = oneshot::channel::<()>();
            let conn = db::default_connection()?.outside_transaction();
            let hold = conn.transaction(async move |tx| {
                db::query!(tx, "LOCK TABLE number_sequences IN SHARE MODE")
                    .statement()
                    .await?;
                let _ = locked.send(());
                let _ = released.await;
                Ok(())
            });
            let imports = async {
                let _ = start.await;
                tokio::join!(
                    books.journals("commit", "YYYY-MM-DD", &file),
                    books.journals("commit", "YYYY-MM-DD", &file)
                )
            };
            let both_started = async {
                let waiting = wait_for_two_blocked_sessions().await;
                let _ = release.send(());
                waiting
            };
            let (held, (one, other), waiting) = tokio::join!(hold, imports, both_started);
            held?;
            waiting?;

            let (made, repeated) = if one["imported"] == 5 {
                (one, other)
            } else {
                (other, one)
            };
            assert_eq!((&made["imported"], &made["failed"]), (&json!(5), &json!(0)), "{made}");
            assert_eq!(
                (&repeated["already_imported"], &repeated["failed"]),
                (&json!(5), &json!(0)),
                "{repeated}"
            );
            Ok(())
        })
        .await;
    drop(external_app);
    external_database::drop_database(database).await?;
    result
}

async fn wait_for_two_blocked_sessions() -> laravel::Result<()> {
    let conn = db::default_connection()?.outside_transaction();
    for _ in 0..500 {
        let blocked: Option<i64> = db::query!(
            conn.clone(),
            "SELECT COUNT(*)::bigint FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock'"
        )
        .scalar()
        .await?;
        if blocked >= Some(2) {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    Err(laravel::Error::msg("the two imports did not wait"))
}

#[laravel::test]
async fn a_journal_import_over_the_line_limit_is_refused_with_the_limit(app: Application) {
    let books = Books::open(&app).await;
    let line = &journal_rows("JE-1", "2026-12-01", json!({}))[0];
    let rows = Value::Array(vec![line.clone(); 5001]);
    for step in ["validate", "commit"] {
        let (status, refusal) = books
            .send(&format!("transactions/import/journals/{step}"), json!({ "rows": rows }))
            .await;
        assert_eq!(status, 422);
        assert_eq!(
            refusal["message"],
            "This import has 5001 lines. The limit is 5000. Split the file between two entries and import each part."
        );
    }
}

#[laravel::test]
async fn a_bank_file_goes_only_to_an_account_that_holds_money(app: Application) {
    let books = Books::open(&app).await;
    let rows = json!([bank_row(2, "2026-12-01", json!({}))]);
    let receivable = books.account("11000");
    let listed = books.get("transactions").await["money_account_ids"].clone();
    let listed = listed.as_array().expect("money accounts");
    assert!(listed.contains(&json!(books.account("10200"))));
    assert!(!listed.contains(&json!(receivable)));

    let message = "'Accounts Receivable' is not a bank, cash or card account. Choose another account, or change its subtype in the Category Manager.";
    let (status, checked) = books.bank_step("validate", &receivable, "YYYY-MM-DD", &rows).await;
    assert_eq!(status, 200, "{checked}");
    assert_eq!(checked["rows"][0]["errors"], json!([message]), "{checked}");
    let (status, refused) = books.bank_step("commit", &receivable, "YYYY-MM-DD", &rows).await;
    assert_eq!((status, &refused["message"]), (422, &json!(message)));

    // An account that is linked as a bank account holds money, whatever its subtype is.
    books
        .create(
            "financial-accounts",
            json!({ "account_id": receivable, "name": "Wallet", "account_kind": "bank", "currency_code": "PHP" }),
        )
        .await;
    let (status, imported) = books.bank_step("commit", &receivable, "YYYY-MM-DD", &rows).await;
    assert_eq!((status, &imported["created"]), (200, &json!(1)), "{imported}");
}
