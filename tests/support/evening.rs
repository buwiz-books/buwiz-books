#![allow(dead_code)]

use app::accounting::JournalService;
use app::accounting::journal::{AmendJournalInput, CreateJournalInput, JournalLineInput, TransactionKind};
use app::actions::receipts::misfits;
use app::models::WorkspaceRole;
use app::tenancy::with_workspace_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use serde_json::{Value, json};

use super::shop::{Business, shop, with};

/// How many rows a business has in every table that an evening can write.
pub type Everything = [i64; 11];

/// A day and its state, how many totals it has, where its drawer moved to, and what it ends with.
type DrawerOfADay = (String, String, i64, Option<Decimal>, Option<Decimal>);

impl Business {
    /// A business with one shop, before its first numbers. Today is January 20, 2027.
    pub async fn before_the_start(
        app: &Application,
        slug: &'static str,
        name: &str,
        changes: Value,
    ) -> laravel::Result<(Self, Uuid)> {
        let business = Self::without_vat(app, slug).await?;
        let shop_id = business.save_shop("shop-key-1", with(shop(name), changes)).await;
        Ok((business, shop_id))
    }

    /// Looks and saves as the owner. Whatever the answer is, the evening invariants hold after it, and every answer
    /// except done writes nothing.
    pub async fn press(&self, action: &str, key: &str, blanks: Value, answers: Value) -> laravel::Result<Value> {
        let before = self.everything().await?;
        let answer = self
            .look_then_save(json!({
                "action": action, "version": 1, "repeat_key": key, "save": false, "blanks": blanks, "answers": answers,
            }))
            .await;
        if answer["answer"] != "done" {
            assert_eq!(self.everything().await?, before, "{answer}");
        }
        self.assert_the_evenings_fit().await?;
        Ok(answer)
    }

    /// Presses, and gives the receipt.
    pub async fn done(&self, action: &str, key: &str, blanks: Value, answers: Value) -> laravel::Result<String> {
        let answer = self.press(action, key, blanks, answers).await?;
        assert_eq!(answer["answer"], "done", "{answer}");
        Ok(answer["receipt"]["id"].as_str().expect("a receipt").to_string())
    }

    pub async fn everything(&self) -> laravel::Result<Everything> {
        let mut rows = [0; 11];
        for (count, table) in rows.iter_mut().zip([
            "journal_headers",
            "journal_lines",
            "entry_sources",
            "action_receipts",
            "shop_days",
            "sales",
            "costs",
            "money_lines",
            "parties",
            "accounts",
            "category_mappings",
        ]) {
            let id = self.id;
            let sql = format!("SELECT COUNT(*) FROM {table} WHERE workspace_id = '{id}'");
            let found: Option<i64> = db::default_connection()?.query(db::AssertSqlSafe(sql)).scalar().await?;
            *count = found.expect("a count");
        }
        Ok(rows)
    }

    /// What always holds after an answer of the door:
    /// - every entry and every receipt fits the bridge;
    /// - in the entries of the cards, the money lines of a place, the open debts of a person, the bills, the sales and the costs that count are the
    ///   same as in the books;
    /// - no day begins with less than 0 in its drawer, and none leaves less than 0 for tomorrow;
    /// - a saved day has one total and a day that is not saved has none;
    /// - a rest day has no entry that stands, no cost and no money line, except a first number;
    /// - a counted drawer ends with what was counted, or with what stays;
    /// - the account of a drawer holds what the last saved day says stays, or else the first number, and what moved since.
    pub async fn assert_the_evenings_fit(&self) -> laravel::Result<()> {
        assert_eq!(misfits().await?, []);
        let id = self.id;
        let differences: Vec<(String, String, Decimal, Decimal)> = db::query!(
            "WITH booked AS (
                 SELECT a.id AS account_id, a.account_number, a.account_type, a.subtype, l.party_id,
                        SUM(l.debit - l.credit) AS amount
                 FROM journal_lines l
                 JOIN journal_headers h ON h.id = l.journal_header_id
                 JOIN accounts a ON a.id = l.account_id
                 WHERE l.workspace_id = {id} AND h.status = 'posted' AND h.source = 'system'
                 GROUP BY a.id, a.account_number, a.account_type, a.subtype, l.party_id
             ),
             rows AS (
                 SELECT 'place' AS what, p.account_id::text AS key,
                        CASE m.direction WHEN 'in' THEN m.amount ELSE -m.amount END AS amount
                 FROM money_lines m JOIN financial_accounts p ON p.id = m.place_id
                 WHERE m.workspace_id = {id} AND m.state = 'counted'
                 UNION ALL
                 SELECT 'owes', person_id::text, total FROM sales
                 WHERE workspace_id = {id} AND state = 'counted' AND kind IN ('unpaid', 'old_debt')
                 UNION ALL
                 SELECT 'owes', person_id::text, -amount FROM money_lines
                 WHERE workspace_id = {id} AND state = 'counted' AND why = 'old_debt'
                 UNION ALL
                 SELECT 'bill', person_id::text, -total FROM costs
                 WHERE workspace_id = {id} AND state = 'counted' AND came_from = 'start'
                 UNION ALL
                 SELECT 'cost', account_id::text, total FROM costs
                 WHERE workspace_id = {id} AND state = 'counted' AND came_from <> 'start'
                 UNION ALL
                 SELECT 'sold', income_account_id::text, -total FROM sales
                 WHERE workspace_id = {id} AND state = 'counted' AND kind = 'day_total'
             ),
             books AS (
                 SELECT 'place' AS what, b.account_id::text AS key, b.amount
                 FROM booked b JOIN financial_accounts p ON p.account_id = b.account_id
                 UNION ALL
                 SELECT 'owes', party_id::text, amount FROM booked WHERE subtype = 'accounts_receivable'
                 UNION ALL
                 SELECT 'bill', party_id::text, amount FROM booked WHERE subtype = 'accounts_payable'
                 UNION ALL
                 SELECT 'cost', account_id::text, amount FROM booked
                 WHERE account_type IN ('expense', 'cost_of_revenue')
                 UNION ALL
                 SELECT 'sold', account_id::text, amount FROM booked WHERE account_type = 'revenue'
             )
             SELECT what, COALESCE(key, 'nobody'), SUM(row_amount), SUM(book_amount)
             FROM (
                 SELECT what, key, amount AS row_amount, 0 AS book_amount FROM rows
                 UNION ALL
                 SELECT what, key, 0, amount FROM books
             ) both_sides
             GROUP BY what, key
             HAVING SUM(row_amount) <> SUM(book_amount)"
        )
        .select_as()
        .await?;
        assert!(differences.is_empty(), "rows and books: {differences:?}");

        let days: Vec<DrawerOfADay> = db::query!(
            "SELECT d.day::text, d.state,
                    (SELECT COUNT(*) FROM sales s
                     WHERE s.shop_day_id = d.id AND s.kind = 'day_total' AND s.state = 'counted'),
                    d.start_amount + (
                        SELECT COALESCE(SUM(CASE m.direction WHEN 'in' THEN m.amount ELSE -m.amount END), 0)
                        FROM money_lines m
                        JOIN financial_accounts p ON p.id = m.place_id AND p.shop_id = d.shop_id
                        WHERE m.shop_id = d.shop_id AND m.day = d.day AND m.state = 'counted' AND m.why <> 'start'
                    ),
                    COALESCE(d.stays_for_tomorrow, d.counted_amount)
             FROM shop_days d
             WHERE d.workspace_id = {id}"
        )
        .select_as()
        .await?;
        for (day, state, totals, moved_to, ends_with) in days {
            assert_eq!(totals, i64::from(state == "saved"), "{day} is {state}");
            if state == "saved" {
                assert_eq!(moved_to, ends_with, "the drawer of {day}");
            }
        }
        let busy_rest_days: Vec<String> = db::query!(
            "SELECT d.day::text FROM shop_days d
             WHERE d.workspace_id = {id} AND d.state = 'rest' AND (
                 EXISTS (SELECT 1 FROM money_lines m
                         WHERE m.shop_id = d.shop_id AND m.day = d.day AND m.state = 'counted' AND m.why <> 'start')
                 OR EXISTS (SELECT 1 FROM costs c
                            WHERE c.shop_id = d.shop_id AND c.day = d.day AND c.state = 'counted'
                              AND c.came_from <> 'start')
                 OR EXISTS (SELECT 1 FROM entry_sources e JOIN journal_headers h ON h.id = e.journal_id
                            WHERE e.record_id = d.id AND NOT e.takes_back AND h.reversed_by_journal_id IS NULL)
             )"
        )
        .select_as()
        .await?;
        assert!(busy_rest_days.is_empty(), "rest days with money: {busy_rest_days:?}");
        let below_zero: Vec<String> = db::query!(
            "SELECT day::text FROM shop_days
             WHERE workspace_id = {id} AND LEAST(start_amount, stays_for_tomorrow, counted_amount) < 0"
        )
        .select_as()
        .await?;
        assert!(below_zero.is_empty(), "a drawer below zero: {below_zero:?}");
        self.assert_the_drawers_hold_what_stays().await
    }

    /// The account of a drawer holds what its last saved day says stays and what moved since. Before its first saved day it
    /// holds what the cards wrote. An entry that no card wrote is in the first count when it is dated before that day, and
    /// a later one is left out. One that was taken back is left out with the entry that takes it back.
    async fn assert_the_drawers_hold_what_stays(&self) -> laravel::Result<()> {
        let id = self.id;
        let drawers: Vec<(String, Decimal, Decimal)> = db::query!(
            "WITH moved AS (
                 SELECT place_id, day, why, CASE direction WHEN 'in' THEN amount ELSE -amount END AS amount
                 FROM money_lines WHERE workspace_id = {id} AND state = 'counted'
             ),
             counted AS (
                 SELECT p.id, p.name, p.account_id, last.day AS last_day, last.stays,
                        (SELECT MIN(day) FROM shop_days
                         WHERE shop_id = p.shop_id AND state = 'saved' AND counted_amount IS NOT NULL) AS first_day
                 FROM financial_accounts p
                 LEFT JOIN LATERAL (
                     SELECT day, COALESCE(stays_for_tomorrow, counted_amount) AS stays FROM shop_days
                     WHERE shop_id = p.shop_id AND state = 'saved' AND counted_amount IS NOT NULL
                     ORDER BY day DESC LIMIT 1
                 ) last ON TRUE
                 WHERE p.workspace_id = {id} AND p.shop_id IS NOT NULL
             )
             SELECT c.name,
                    (SELECT COALESCE(SUM(l.debit - l.credit), 0) FROM journal_lines l
                     JOIN journal_headers h ON h.id = l.journal_header_id AND h.status = 'posted'
                     WHERE l.account_id = c.account_id AND (h.source = 'system' OR (
                         h.entry_date < c.first_day
                         AND h.reversed_by_journal_id IS NULL AND h.reverses_journal_id IS NULL
                     ))),
                    CASE WHEN c.last_day IS NULL
                    THEN (SELECT COALESCE(SUM(amount), 0) FROM moved WHERE place_id = c.id)
                    ELSE c.stays
                         + (SELECT COALESCE(SUM(amount), 0) FROM moved
                            WHERE place_id = c.id AND why <> 'start' AND day > c.last_day)
                    END
             FROM counted c"
        )
        .select_as()
        .await?;
        for (name, in_the_books, stays) in drawers {
            assert_eq!(in_the_books, stays, "{name} in the books and by the days");
        }
        Ok(())
    }

    /// The balances of the accounts with these numbers, in whole pesos.
    pub async fn balances<const N: usize>(&self, account_numbers: [&str; N]) -> laravel::Result<[i64; N]> {
        let mut balances = [0; N];
        for (balance, number) in balances.iter_mut().zip(account_numbers) {
            *balance = self.balance(number).await?.to_i64().expect("whole pesos");
        }
        Ok(balances)
    }

    /// A liability that a person makes by hand, without a mapping.
    pub async fn liability(&self, number: &str, name: &str) -> laravel::Result<()> {
        let id = self.id;
        db::query!(
            "INSERT INTO accounts (id, workspace_id, account_number, name, account_type, normal_balance, currency_code)
             VALUES (gen_random_uuid(), {id}, {number}, {name}, 'liability', 'credit', 'PHP')"
        )
        .insert()
        .await?;
        Ok(())
    }

    /// A place of this kind on an account of its own, the liability 29900.
    pub async fn place_of_kind(&self, kind: &str, name: &str) -> laravel::Result<Uuid> {
        self.liability("29900", name).await?;
        let (id, place) = (self.id, str::uuid());
        db::query!(
            "INSERT INTO financial_accounts (id, workspace_id, account_id, name, account_kind, currency_code)
             SELECT {place}::uuid, {id}::uuid, a.id, {name}::text, {kind}::text, 'PHP'
             FROM accounts a WHERE a.workspace_id = {id} AND a.account_number = '29900'"
        )
        .insert()
        .await?;
        Ok(place)
    }

    /// An imported entry of this day between two accounts.
    pub async fn imported(&self, day: &str, debit: &str, credit: &str, amount: i64) -> laravel::Result<Uuid> {
        let id = self.id;
        let accounts: Vec<(Uuid, String)> =
            db::query!("SELECT id, account_number FROM accounts WHERE workspace_id = {id}")
                .select_as()
                .await?;
        let line = |number: &str, debit: i64, credit: i64| JournalLineInput {
            account_id: accounts
                .iter()
                .find(|account| account.1 == number)
                .expect("an account")
                .0,
            description: None,
            debit: Decimal::from(debit),
            credit: Decimal::from(credit),
            party_id: None,
            tax_code_id: None,
            dimension_id: None,
        };
        let input = CreateJournalInput {
            entry_date: day.parse()?,
            transaction_type: TransactionKind::Journal,
            description: "Opening balance".into(),
            reference: None,
            currency_code: "PHP".into(),
            exchange_rate: None,
            party_id: None,
            idempotency_key: None,
            lines: vec![line(debit, amount, 0), line(credit, 0, amount)],
        };
        let owner_id = i64::try_from(self.owner.id).expect("a user ID");
        let entry = with_workspace_context(id, Some(owner_id), WorkspaceRole::Owner, async move |_| {
            JournalService::create_import_journal(id, "PHP", owner_id, input, true).await
        })
        .await?;
        Ok(entry.header.id)
    }

    /// The bookkeeper takes this entry back on this day.
    pub async fn reversed(&self, journal_id: Uuid, day: &str) -> laravel::Result<()> {
        let (id, day) = (self.id, day.parse()?);
        let owner_id = i64::try_from(self.owner.id).expect("a user ID");
        with_workspace_context(id, Some(owner_id), WorkspaceRole::Owner, async move |_| {
            let input = AmendJournalInput {
                amendment_date: day,
                reason: "A wrong opening balance".into(),
                replacement: None,
            };
            JournalService::amend_journal(id, "PHP", owner_id, journal_id, input).await
        })
        .await?;
        Ok(())
    }

    /// Places on these accounts with their first amounts.
    pub async fn places(&self, amounts: &[(&str, &str)]) -> laravel::Result<Value> {
        let mut lines = Vec::new();
        for (number, amount) in amounts {
            lines.push(json!({ "place": self.place(number).await?, "amount": amount }));
        }
        Ok(json!(lines))
    }

    /// The Carinderia on the morning of January 18, 2027.
    pub async fn start_of_the_carinderia(&self, shop_id: Uuid) -> laravel::Result<Value> {
        Ok(json!({
            "shop": shop_id,
            "first_day": "2027-01-18",
            "places": self
                .places(&[("10100", "2,700"), ("10110", "5,830"), ("10120", "13,889"), ("10200", "45,571")])
                .await?,
            "owed_to_us": [
                { "person": "Kiko", "amount": "350" },
                { "person": "Tess", "amount": "350" },
                { "person": "Nene", "amount": "95" },
            ],
            "we_owe": [{ "person": "The Carwash", "what": "Gas tank", "amount": "1,150" }],
        }))
    }

    /// The Carwash on the morning of January 18, 2027.
    pub async fn start_of_the_carwash(&self, shop_id: Uuid) -> laravel::Result<Value> {
        Ok(json!({
            "shop": shop_id,
            "first_day": "2027-01-18",
            "places": self
                .places(&[("10100", "1,000"), ("10110", "13,400"), ("10120", "15,940"), ("10200", "83,580")])
                .await?,
            "owed_to_us": [
                { "person": "Office van", "amount": "350" },
                { "person": "Ben", "amount": "280" },
                { "person": "Carlo", "amount": "200" },
                { "person": "Mila", "amount": "150" },
            ],
            "we_owe": [{ "person": "Sinag Prints", "what": "T-shirts", "amount": "4,395" }],
        }))
    }

    /// "Closed. Drawer 3,270. Market 1,500, helper 500, ice 90, I took 300. GCash 780. Dodong owes 260. Tess paid 150."
    pub async fn evening_of_the_carinderia(&self, shop_id: Uuid) -> laravel::Result<Value> {
        Ok(json!({
            "shop": shop_id,
            "day": "2027-01-18",
            "drawer_now": "3,270",
            "paid_out": [
                { "what": "Market", "amount": "1,500" },
                { "what": "Helper", "amount": "500" },
                { "what": "Ice", "amount": "90" },
            ],
            "i_took": "300",
            "wallet_in": self.places(&[("10120", "780")]).await?,
            "not_paid": [{ "person": "Dodong", "amount": "260" }],
            "old_debts_paid": [{ "person": "Tess", "amount": "150" }],
            "stays_for_tomorrow": "2,700",
        }))
    }

    /// "Closed. Drawer 2,250. Washers 1,200, soap 250, I took 500. GCash 950. Ben owes 200. Mila paid 150."
    pub async fn evening_of_the_carwash(&self, shop_id: Uuid) -> laravel::Result<Value> {
        Ok(json!({
            "shop": shop_id,
            "day": "2027-01-18",
            "drawer_now": "2,250",
            "paid_out": [{ "what": "Washers", "amount": "1,200" }, { "what": "Soap", "amount": "250" }],
            "i_took": "500",
            "wallet_in": self.places(&[("10120", "950")]).await?,
            "not_paid": [{ "person": "Ben", "amount": "200" }],
            "old_debts_paid": [{ "person": "Mila", "amount": "150" }],
            "stays_for_tomorrow": "1,000",
        }))
    }

    /// The Carinderia with its first numbers. The evening of January 18 is not saved yet.
    pub async fn carinderia_with_numbers(app: &Application, slug: &'static str) -> laravel::Result<(Self, Uuid)> {
        let (jen, shop_id) = Self::before_the_start(app, slug, "The Carinderia", json!({})).await?;
        let start = jen.start_of_the_carinderia(shop_id).await?;
        jen.done("start.numbers", "start-key-1", start, json!({})).await?;
        Ok((jen, shop_id))
    }
}
