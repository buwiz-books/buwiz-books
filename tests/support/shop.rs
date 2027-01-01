#![allow(dead_code)]

use app::models::User;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::{MakesHttpRequests, TestResponse};
use laravel::time::Timestamp;
use serde_json::{Value, json};

/// A business that has no VAT.
pub struct Business {
    pub app: Application,
    pub owner: User,
    pub id: Uuid,
    pub slug: &'static str,
}

/// How many rows a cost left: entries, costs, money lines, receipts of costs, and bridge rows.
pub type Rows = [i64; 5];
pub const NOTHING: Rows = [0; 5];
pub const ONE_COST: Rows = [1; 5];

pub async fn person(email: &str) -> laravel::Result<User> {
    let password = Password::from("Carinderia!2027");
    create!(User {
        name: "Jen",
        email,
        email_verified_at: laravel::now(),
        password: &password,
    })
    .await
}

/// The blanks of a shop with every place of money.
pub fn shop(name: &str) -> Value {
    json!({
        "name": name,
        "colour": "green",
        "closes_at": "20:30",
        "open_days": "123456",
        "drawer": true,
        "box_at_home": true,
        "gcash": true,
        "stays_in_drawer": "2,700",
    })
}

/// `blanks` with other values for some of them.
pub fn with(mut blanks: Value, changes: Value) -> Value {
    for (name, value) in changes.as_object().expect("an object") {
        blanks[name] = value.clone();
    }
    blanks
}

pub fn id_of(value: &Value) -> Uuid {
    value.as_str().expect("an ID").parse().expect("a UUID")
}

/// The middle of January 20, 2027 in Manila, two days after the costs of these tests.
const NOW: &str = "2027-01-20T04:00:00Z";

impl Business {
    pub async fn open(app: &Application, slug: &'static str, coa_preset: &str) -> laravel::Result<Self> {
        app.travel_to(NOW.parse::<Timestamp>()?);
        let owner = person(&format!("{slug}@example.com")).await?;
        let created = app
            .post("/workspaces")
            .acting_as(&owner)
            .json(json!({ "name": slug, "slug": slug, "functional_currency": "PHP", "coa_preset": coa_preset }))
            .await;
        created.assert_status(201);
        Ok(Self {
            app: app.clone(),
            owner,
            id: id_of(&created.json()["workspace"]["id"]),
            slug,
        })
    }

    pub async fn without_vat(app: &Application, slug: &'static str) -> laravel::Result<Self> {
        Self::open(app, slug, "philippines_smb_non_vat").await
    }

    pub async fn member(&self, role: &str) -> laravel::Result<User> {
        let user = person(&format!("{role}@{}.example.com", self.slug)).await?;
        let (id, workspace_id, user_id) = (str::uuid(), self.id, user.id as i64);
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({id}, {workspace_id}, {user_id}, {role})"
        )
        .insert()
        .await?;
        Ok(user)
    }

    pub async fn knock(&self, user: &User, body: Value) -> TestResponse {
        self.app
            .post(format!("/w/{}/act", self.slug))
            .acting_as(user)
            .header("X-Books-Person", user.id.to_string())
            .json(body)
            .await
    }

    /// The body of a save by somebody who has looked first.
    pub async fn seen(&self, action: &str, key: &str, blanks: Value) -> Value {
        let mut body = json!({
            "action": action,
            "version": 1,
            "repeat_key": key,
            "save": false,
            "blanks": blanks,
            "answers": { "another_one": true },
        });
        let look = self.knock(&self.owner, body.clone()).await;
        body["seen_hash"] = look.json()["seen_hash"].clone();
        body["save"] = json!(true);
        body["answers"] = json!({});
        body
    }

    /// Looks and then saves with nothing changed in between. The save is done when the look was ready, and else it gives
    /// the same answer as the look. What a fix, a rest day or an Undo posts is what its card said.
    pub async fn look_then_save(&self, mut body: Value) -> Value {
        body["save"] = json!(false);
        let look = self.knock(&self.owner, body.clone()).await;
        look.assert_status(200);
        let look = look.json();
        body["save"] = json!(true);
        body["seen_hash"] = look["seen_hash"].clone();
        let (blanks, before) = (body["blanks"].clone(), self.parts().await);
        let fix = blanks["receipt"].as_str().and_then(|receipt| receipt.parse().ok());
        let before_the_fix = self.standing_entries(fix).await;
        let saved = self.knock(&self.owner, body).await;
        saved.assert_status(200);
        let saved = saved.json();
        if look["answer"] == "ready" {
            assert_eq!(saved["answer"], "done", "{look} {saved}");
            if let Some("day.fix" | "day.rest" | "undo") = saved["receipt"]["action"].as_str() {
                self.assert_the_card_was_true(&look, &saved).await;
            }
            if saved["receipt"]["action"] == "day.fix" {
                self.assert_other_parts_stay(&blanks, &before, &saved).await;
            }
            if saved["receipt"]["action"] == "undo" && self.is_a_fix(fix).await {
                assert_eq!(self.standing_entries(None).await, before_the_fix, "{blanks}");
            }
        } else {
            assert_eq!(saved, look);
        }
        saved
    }

    async fn is_a_fix(&self, receipt: Option<Uuid>) -> bool {
        let action: Option<String> = db::query!("SELECT action FROM action_receipts WHERE id = {receipt}::uuid")
            .scalar()
            .await
            .expect("the receipt");
        action.as_deref() == Some("day.fix")
    }

    /// Every line of the entries that stand, with the words of its entry, or that stood before this newest fix.
    async fn standing_entries(&self, before_fix: Option<Uuid>) -> Vec<(String, String, String, String, String)> {
        let id = self.id;
        db::query!(
            "SELECT s.record_type || ' ' || s.record_id || ' ' || s.part, h.description, a.account_number,
                    COALESCE(l.party_id::text, ''), trim_scale(l.debit - l.credit)::text
             FROM entry_sources s
             JOIN journal_headers h ON h.id = s.journal_id
             JOIN journal_lines l ON l.journal_header_id = h.id
             JOIN accounts a ON a.id = l.account_id
             WHERE s.workspace_id = {id} AND NOT s.takes_back AND (
                 (h.reversed_by_journal_id IS NULL AND NOT EXISTS (
                     SELECT 1 FROM entry_sources f
                     WHERE f.receipt_id = {before_fix}::uuid AND f.record_type = s.record_type
                       AND f.record_id = s.record_id AND f.part = s.part
                 ))
                 OR h.reversed_by_journal_id IN (
                     SELECT journal_id FROM entry_sources WHERE receipt_id = {before_fix}::uuid AND takes_back
                 )
             )
             ORDER BY 1, 2, 3, 4, 5"
        )
        .select_as()
        .await
        .expect("the entries")
    }

    /// What each account holds in each part of the cards, for each person.
    async fn parts(&self) -> Vec<(String, String, String, Decimal)> {
        let id = self.id;
        db::query!(
            "SELECT s.part, a.account_number, COALESCE(l.party_id::text, ''), SUM(l.debit - l.credit)
             FROM entry_sources s
             JOIN journal_lines l ON l.journal_header_id = s.journal_id
             JOIN accounts a ON a.id = l.account_id
             WHERE s.workspace_id = {id}
             GROUP BY 1, 2, 3
             HAVING SUM(l.debit - l.credit) <> 0
             ORDER BY 1, 2, 3"
        )
        .select_as()
        .await
        .expect("the parts")
    }

    /// A part that a fix did not name holds what it held before, account by account, and the fix posts nothing for it. The
    /// sales follow every change.
    async fn assert_other_parts_stay(
        &self,
        blanks: &Value,
        before: &[(String, String, String, Decimal)],
        saved: &Value,
    ) {
        let mut may_change = vec!["sales"];
        for (blank, parts) in [
            ("drawer_now", &["to_box"][..]),
            ("stays_for_tomorrow", &["to_box"]),
            ("sale_after", &["to_box"]),
            ("i_took", &["owner"]),
            ("wallet_in", &["paid_into"]),
            ("paid_out", &["costs", "cost"]),
            ("old_debts_paid", &["old_debts", "old_debt", "paid_into"]),
            ("money_in_no_sale", &["other_in"]),
        ] {
            if blanks[blank]
                .as_array()
                .map_or(!blanks[blank].is_null(), |lines| !lines.is_empty())
            {
                may_change.extend(parts);
            }
        }
        let others = |parts: &[(String, String, String, Decimal)]| {
            let mut parts = parts.to_vec();
            parts.retain(|(part, ..)| !may_change.contains(&part.as_str()));
            parts
        };
        assert_eq!(others(&self.parts().await), others(before), "{blanks}");
        let receipt = id_of(&saved["receipt"]["id"]);
        let posted: Vec<String> = db::query!("SELECT DISTINCT part FROM entry_sources WHERE receipt_id = {receipt}")
            .select_as()
            .await
            .expect("the parts of the receipt");
        assert!(
            posted.iter().all(|part| may_change.contains(&part.as_str())),
            "{blanks}: {posted:?}"
        );
    }

    /// The card had every line that the save posted, with the same account, amount and days, and no other line.
    async fn assert_the_card_was_true(&self, look: &Value, saved: &Value) {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let lines = [&look["takes_back"], &look["lines"]]
            .into_iter()
            .filter_map(Value::as_array);
        let mut seen: Vec<[String; 5]> = lines
            .flatten()
            .map(|line| ["account", "side", "amount", "day", "tax_day"].map(|name| text(&line[name])))
            .collect();
        let receipt = id_of(&saved["receipt"]["id"]);
        let posted: Vec<(String, String, String, String, String)> = db::query!(
            "SELECT a.name, CASE WHEN l.debit > 0 THEN 'debit' ELSE 'credit' END,
                    trim_scale(l.debit + l.credit)::text, h.entry_date::text, COALESCE(h.tax_day::text, '')
             FROM entry_sources s
             JOIN journal_headers h ON h.id = s.journal_id
             JOIN journal_lines l ON l.journal_header_id = h.id
             JOIN accounts a ON a.id = l.account_id
             WHERE s.receipt_id = {receipt}"
        )
        .select_as()
        .await
        .expect("the entries of the receipt");
        let mut posted: Vec<[String; 5]> = posted
            .into_iter()
            .map(|(account, side, amount, day, tax_day)| [account, side, amount, day, tax_day])
            .collect();
        seen.sort();
        posted.sort();
        assert_eq!(
            seen, posted,
            "the card and the entries of {}",
            saved["receipt"]["action"]
        );
    }

    /// Looks and saves as the owner, and gives the answer of the door.
    pub async fn act(&self, action: &str, key: &str, blanks: Value) -> Value {
        let body = self.seen(action, key, blanks).await;
        self.look_then_save(body).await
    }

    pub async fn save_shop(&self, key: &str, blanks: Value) -> Uuid {
        let answer = self.act("shop.save", key, blanks).await;
        assert_eq!(answer["answer"], "done", "{answer}");
        id_of(&answer["receipt"]["records"][0]["id"])
    }

    /// The first place of money on the account with this number.
    pub async fn place(&self, account_number: &str) -> laravel::Result<Uuid> {
        let id = self.id;
        let place = db::query!(
            "SELECT p.id FROM financial_accounts p JOIN accounts a ON a.id = p.account_id
             WHERE p.workspace_id = {id} AND a.account_number = {account_number}"
        )
        .scalar()
        .await?;
        Ok(place.expect("a place of money"))
    }

    /// "Ice 90" of January 18, paid from the drawer of the shop.
    pub async fn ice(&self, shop_id: Uuid) -> laravel::Result<Value> {
        Ok(json!({
            "shop": shop_id,
            "day": "2027-01-18",
            "what": "Ice",
            "amount": "90",
            "paid_from": self.place("10100").await?,
        }))
    }

    pub async fn rows(&self) -> laravel::Result<Rows> {
        let id = self.id;
        let rows: Option<(i64, i64, i64, i64, i64)> = db::query!(
            "SELECT (SELECT COUNT(*) FROM journal_headers WHERE workspace_id = {id}),
                    (SELECT COUNT(*) FROM costs WHERE workspace_id = {id}),
                    (SELECT COUNT(*) FROM money_lines WHERE workspace_id = {id}),
                    (SELECT COUNT(*) FROM action_receipts WHERE workspace_id = {id} AND action = 'cost.save'),
                    (SELECT COUNT(*) FROM entry_sources WHERE workspace_id = {id})"
        )
        .select_one_as()
        .await?;
        let (entries, costs, money_lines, receipts, bridge) = rows.expect("five counts");
        Ok([entries, costs, money_lines, receipts, bridge])
    }

    /// How many shops, places of money, accounts, locations and receipts there are.
    pub async fn setup(&self) -> laravel::Result<[i64; 5]> {
        let id = self.id;
        let rows: Option<(i64, i64, i64, i64, i64)> = db::query!(
            "SELECT (SELECT COUNT(*) FROM shops WHERE workspace_id = {id}),
                    (SELECT COUNT(*) FROM financial_accounts WHERE workspace_id = {id}),
                    (SELECT COUNT(*) FROM accounts WHERE workspace_id = {id}),
                    (SELECT COUNT(*) FROM dimensions WHERE workspace_id = {id}),
                    (SELECT COUNT(*) FROM action_receipts WHERE workspace_id = {id})"
        )
        .select_one_as()
        .await?;
        let (shops, places, accounts, locations, receipts) = rows.expect("five counts");
        Ok([shops, places, accounts, locations, receipts])
    }

    /// Debit less credit of the account with this number.
    pub async fn balance(&self, account_number: &str) -> laravel::Result<Decimal> {
        let id = self.id;
        let balance = db::query!(
            "SELECT COALESCE(SUM(l.debit - l.credit), 0)
             FROM journal_lines l
             JOIN journal_headers h ON h.id = l.journal_header_id
             JOIN accounts a ON a.id = l.account_id
             WHERE l.workspace_id = {id} AND h.status = 'posted' AND a.account_number = {account_number}"
        )
        .scalar()
        .await?;
        Ok(balance.expect("a sum"))
    }
}
