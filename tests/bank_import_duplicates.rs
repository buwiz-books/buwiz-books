use app::models::User;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::testing::MakesHttpRequests;
use serde_json::{Value, json};

const SLUG: &str = "repeat-co";

struct Bank<'a> {
    app: &'a Application,
    owner: User,
    bank_id: String,
    category_id: String,
}

impl<'a> Bank<'a> {
    async fn open(app: &'a Application) -> Self {
        let pw = Password::from("Repeat!2026");
        let owner = create!(User {
            name: "Repeat Owner",
            email: "repeat@example.com",
            email_verified_at: laravel::now(),
            password: &pw,
        })
        .await
        .expect("create user");
        app.post("/workspaces")
            .acting_as(&owner)
            .json(json!({
                "name": "Repeat Co",
                "slug": SLUG,
                "functional_currency": "PHP",
                "timezone": "Asia/Manila",
                "coa_preset": "philippines_smb",
            }))
            .await
            .assert_status(201);
        let accounts = app.get(format!("/w/{SLUG}/accounts")).acting_as(&owner).await.json();
        let list = accounts["accounts"]["data"]
            .as_array()
            .or_else(|| accounts["accounts"].as_array())
            .expect("accounts");
        let id = |number: &str| {
            list.iter()
                .find(|a| a["account_number"] == number)
                .and_then(|a| a["id"].as_str())
                .expect("preset account")
                .to_string()
        };
        Self {
            app,
            bank_id: id("10200"),
            category_id: id("40100"),
            owner,
        }
    }

    /// Each row is (amount, description, reference), all on one day. Rows are numbered from 2, as in a CSV file.
    async fn send(&self, step: &str, rows: &[(&str, &str, &str)]) -> Value {
        let rows: Vec<Value> = rows
            .iter()
            .enumerate()
            .map(|(index, (amount, description, reference))| {
                json!({
                    "row": index + 2,
                    "date": "2026-12-01",
                    "amount": amount,
                    "description": description,
                    "reference": reference,
                })
            })
            .collect();
        let response = self
            .app
            .post(format!("/w/{SLUG}/transactions/import/bank/{step}"))
            .acting_as(&self.owner)
            .json(json!({
                "bank_account_id": self.bank_id,
                "default_category_id": self.category_id,
                "date_format": "YYYY-MM-DD",
                "positive_is_inflow": true,
                "post": true,
                "rows": rows,
            }))
            .await;
        response.assert_status(200);
        response.json()
    }

    /// The description of the entry that each row may repeat.
    async fn repeats(&self, rows: &[(&str, &str, &str)]) -> Vec<Option<String>> {
        let result = self.send("validate", rows).await;
        assert_eq!(result["valid_count"], rows.len());
        result["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| row["possible_duplicate"]["description"].as_str().map(str::to_string))
            .collect()
    }

    async fn import(&self, rows: &[(&str, &str, &str)]) -> Value {
        let result = self.send("commit", rows).await;
        assert_eq!(result["created"], rows.len());
        result
    }
}

#[laravel::test]
async fn a_repeated_file_with_a_new_first_row_warns_about_the_repeated_rows(app: Application) {
    let bank = Bank::open(&app).await;
    let file = [("1500", "Client deposit", ""), ("-250", "Grab ride", "")];
    assert_eq!(bank.repeats(&file).await, [None, None]);
    bank.import(&file).await;

    let again = [("80", "Interest", ""), file[0], file[1]];
    let expected = [None, Some("Client deposit".to_string()), Some("Grab ride".to_string())];
    assert_eq!(bank.repeats(&again).await, expected);

    // The warning advises. The user can still import every row.
    bank.import(&again).await;
}

#[laravel::test]
async fn each_entry_explains_one_row_only(app: Application) {
    let bank = Bank::open(&app).await;
    let fee = ("-15", "Transfer fee", "");
    assert_eq!(bank.repeats(&[fee, fee]).await, [None, None]);
    bank.import(&[fee, fee]).await;

    let fee_text = Some("Transfer fee".to_string());
    // A different description pairs last, so the two known fees are matched to each other.
    let other = ("-15", "Coffee", "");
    assert_eq!(
        bank.repeats(&[other, fee, fee]).await,
        [None, fee_text.clone(), fee_text.clone()]
    );
    assert_eq!(bank.repeats(&[other]).await, [fee_text]);
    // Money in is not money out.
    assert_eq!(bank.repeats(&[("15", "Transfer fee", "")]).await, [None]);
}

#[laravel::test]
async fn different_bank_references_and_void_entries_are_not_repeats(app: Application) {
    let bank = Bank::open(&app).await;
    let first = ("900", "Customer payment", "BPI83920174");
    let imported = bank.import(&[first]).await;

    assert_eq!(
        bank.repeats(&[("900", "Customer payment", "BPI55018263")]).await,
        [None]
    );
    assert_eq!(bank.repeats(&[first]).await, [Some("Customer payment".to_string())]);

    let journal = imported["results"][0]["journal_id"].as_str().expect("journal id");
    app.post(format!("/w/{SLUG}/transactions/{journal}/void"))
        .acting_as(&bank.owner)
        .json(json!({}))
        .await
        .assert_status(200);
    assert_eq!(bank.repeats(&[first]).await, [None]);
}

#[laravel::test]
async fn the_same_bank_reference_pairs_before_the_same_description(app: Application) {
    let bank = Bank::open(&app).await;
    let known = ("900", "Payment", "BPI83920174");
    bank.import(&[known]).await;

    let file = [
        ("900", "Payment", ""),
        ("900", "Payment, corrected text", "BPI83920174"),
    ];
    assert_eq!(bank.repeats(&file).await, [None, Some("Payment".to_string())]);
}

#[laravel::test]
async fn manual_entries_count_once_with_their_net_amount_until_reversed(app: Application) {
    let bank = Bank::open(&app).await;
    let entry = |bank_lines: &[(&str, &str)], other_credit: &str| {
        let mut lines: Vec<Value> = bank_lines
            .iter()
            .map(|(debit, credit)| json!({ "account_id": bank.bank_id, "debit": debit, "credit": credit }))
            .collect();
        lines.push(json!({ "account_id": bank.category_id, "debit": "0", "credit": other_credit }));
        json!({
            "entry_date": "2026-12-01",
            "transaction_type": "journal",
            "description": "Sale less card fee",
            "post": true,
            "lines": lines,
        })
    };
    let created = app
        .post(format!("/w/{SLUG}/transactions"))
        .acting_as(&bank.owner)
        .json(entry(&[("1000", "0"), ("0", "25")], "975"))
        .await;
    created.assert_status(201);
    let created = created.json();
    let id = created["transaction"]["header"]["id"].as_str().expect("journal id");

    let deposit = ("975", "Card settlement", "");
    assert_eq!(
        bank.repeats(&[deposit, deposit]).await,
        [Some("Sale less card fee".to_string()), None]
    );
    assert_eq!(bank.repeats(&[("1000", "Card settlement", "")]).await, [None]);

    let reversed = app
        .post(format!("/w/{SLUG}/transactions/{id}/amend"))
        .acting_as(&bank.owner)
        .json(json!({ "amendment_date": "2026-12-01", "reason": "Entered twice" }))
        .await;
    assert!(reversed.status().is_success(), "{}", reversed.text());
    assert_eq!(bank.repeats(&[deposit]).await, [None]);
}
