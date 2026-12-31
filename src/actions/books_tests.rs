use std::collections::BTreeSet;

use laravel::Application;
use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

use super::books::{Part, Record, show};
use crate::accounting::bank_reference::{RepeatCandidate, find_possible_duplicates_except};
use crate::accounting::journal::DoorLine;
use crate::accounting::{
    AccountService, CoaPreset, CreateFinancialAccountInput, CreateReconciliationInput, FinancialAccountService,
    JournalService, PeriodCloseService, ReconciliationService, StatementLineInput, TaxExportService, apply_coa_preset,
};
use crate::models::{User, WorkspaceRole};
use crate::tenancy::with_workspace_context;

const COSTS: &str = "60100";
const DRAWER: &str = "10100";
const BANK: &str = "10200";
const RENT: &str = "60200";
const DECEMBER: [&str; 2] = ["2026-12-01", "2026-12-31"];
const JANUARY: [&str; 2] = ["2027-01-01", "2027-01-31"];
const FEBRUARY: [&str; 2] = ["2027-02-01", "2027-02-28"];

fn day(text: &str) -> Date {
    text.parse().expect("a day")
}

fn amount(text: &str) -> Decimal {
    text.parse().expect("an amount")
}

#[derive(Debug, PartialEq, db::FromRow)]
struct Entry {
    id: Uuid,
    status: String,
    entry_date: Date,
    tax_day: Option<Date>,
    reverses_journal_id: Option<Uuid>,
    reversed_by_journal_id: Option<Uuid>,
}

/// A business with one cost, which the tests save again and again.
struct Carinderia {
    id: Uuid,
    owner: i64,
    cost: Uuid,
    day: Date,
}

impl Carinderia {
    async fn open(cost_day: &str) -> laravel::Result<Self> {
        let owner = User::factory().create().await?.id as i64;
        let id = str::uuid();
        db::query!(
            "INSERT INTO workspaces (id, name, slug, functional_currency, timezone, created_by)
             VALUES ({id}, 'Carinderia', 'carinderia', 'PHP', 'Asia/Manila', {owner})"
        )
        .insert()
        .await?;
        let member = str::uuid();
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role) VALUES ({member}, {id}, {owner}, 'owner')"
        )
        .insert()
        .await?;
        let books = Self {
            id,
            owner,
            cost: str::uuid(),
            day: day(cost_day),
        };
        books
            .run(async |id| {
                apply_coa_preset(id, "PHP", CoaPreset::PhilippinesSmb).await?;
                Ok(())
            })
            .await?;
        Ok(books)
    }

    async fn run<T>(&self, work: impl AsyncFnOnce(Uuid) -> laravel::Result<T>) -> laravel::Result<T> {
        let id = self.id;
        with_workspace_context(id, Some(self.owner), WorkspaceRole::Owner, async move |_| {
            work(id).await
        })
        .await
    }

    async fn line(&self, number: &str, sum: &str, shop: Option<Uuid>) -> laravel::Result<DoorLine> {
        let id = self.id;
        let account = db::query!("SELECT id FROM accounts WHERE workspace_id = {id} AND account_number = {number}")
            .scalar()
            .await?;
        Ok(DoorLine {
            account_id: account.expect("an account of the preset"),
            party_id: None,
            tax_code_id: None,
            location_id: shop,
            amount: amount(sum),
        })
    }

    /// One part between two accounts.
    async fn between(&self, debit: &str, credit: &str, sum: &str) -> laravel::Result<Part> {
        Ok(Part {
            name: "cost".into(),
            lines: vec![
                self.line(debit, sum, None).await?,
                self.line(credit, &format!("-{sum}"), None).await?,
            ],
        })
    }

    /// What the costs of one day come to.
    async fn costs_on(&self, date: &str) -> laravel::Result<Decimal> {
        let (id, date) = (self.id, day(date));
        let sum = db::query!(
            "SELECT COALESCE(SUM(l.debit - l.credit), 0)
             FROM journal_lines l
             JOIN journal_headers h ON h.id = l.journal_header_id
             JOIN accounts a ON a.id = l.account_id
             WHERE l.workspace_id = {id} AND h.entry_date = {date} AND a.account_number = {COSTS}"
        )
        .scalar()
        .await?;
        Ok(sum.expect("a sum"))
    }

    /// One part: a cost against the drawer.
    async fn paid(&self, name: &str, cost: &str, from_drawer: &str, shop: Option<Uuid>) -> laravel::Result<Part> {
        Ok(Part {
            name: name.into(),
            lines: vec![
                self.line(COSTS, cost, shop).await?,
                self.line(DRAWER, &format!("-{from_drawer}"), shop).await?,
            ],
        })
    }

    /// Saves a version of the cost the way the door does: the books, and then the receipt.
    async fn save(&self, version: i32, parts: Vec<Part>) -> laravel::Result<Vec<Uuid>> {
        let (owner, receipt) = (self.owner, str::uuid());
        let record = Record {
            kind: "cost",
            id: self.cost,
            day: self.day,
            words: "Rice",
        };
        self.run(async |id| {
            let posted = show(id, owner, receipt, &record, version, parts).await?;
            let (key, hash) = (receipt.to_string(), "a".repeat(64));
            db::query!(
                "INSERT INTO action_receipts (
                     id, workspace_id, action, action_version, effect, repeat_key, request_hash, blanks, actor_id
                 )
                 VALUES ({receipt}, {id}, 'cost.save', 1, 'book', {key}, {hash}, '{{}}', {owner})"
            )
            .insert()
            .await?;
            Ok(posted)
        })
        .await
    }

    async fn balance(&self, number: &str, shop: Option<Uuid>) -> laravel::Result<Decimal> {
        let id = self.id;
        let balance = db::query!(
            "SELECT COALESCE(SUM(l.debit - l.credit), 0)
             FROM journal_lines l
             JOIN journal_headers h ON h.id = l.journal_header_id
             JOIN accounts a ON a.id = l.account_id
             WHERE l.workspace_id = {id} AND h.status = 'posted' AND a.account_number = {number}
               AND l.location_dimension_id IS NOT DISTINCT FROM {shop}"
        )
        .scalar()
        .await?;
        Ok(balance.expect("a sum"))
    }

    async fn entry(&self, id: Uuid) -> laravel::Result<Entry> {
        let entry: Option<Entry> = db::query!(
            "SELECT id, status, entry_date, tax_day, reverses_journal_id, reversed_by_journal_id
             FROM journal_headers WHERE id = {id}"
        )
        .select_one_as()
        .await?;
        Ok(entry.expect("the entry"))
    }

    /// The lines of an entry as account number, debit and credit.
    async fn lines(&self, id: Uuid) -> laravel::Result<Vec<(String, Decimal, Decimal)>> {
        #[derive(db::FromRow)]
        struct Line {
            number: String,
            debit: Decimal,
            credit: Decimal,
        }
        let lines: Vec<Line> = db::query!(
            "SELECT a.account_number AS number, l.debit, l.credit
             FROM journal_lines l JOIN accounts a ON a.id = l.account_id
             WHERE l.journal_header_id = {id} ORDER BY l.line_number"
        )
        .select_as()
        .await?;
        Ok(lines
            .into_iter()
            .map(|line| (line.number, line.debit, line.credit))
            .collect())
    }

    /// Starts a bank check of January with one line of the statement, on the day of the cost.
    async fn bank_check(&self, sum: &str) -> laravel::Result<BankCheck> {
        self.bank_check_of(BANK, JANUARY, sum).await
    }

    async fn bank_check_of(&self, number: &'static str, days: [&str; 2], sum: &str) -> laravel::Result<BankCheck> {
        let (bank, line) = (self.line(number, "0", None).await?.account_id, amount(sum));
        self.run(async |id| {
            let account = FinancialAccountService::create(
                id,
                CreateFinancialAccountInput {
                    account_id: bank,
                    name: number.into(),
                    institution_name: None,
                    account_mask: None,
                    account_kind: "bank".into(),
                    currency_code: Some("PHP".into()),
                },
            )
            .await?
            .id;
            let check = self.next_bank_check(id, account, days, "0", sum).await?;
            let line = StatementLineInput {
                transaction_date: self.day,
                description: "Rice".into(),
                reference: None,
                amount: line,
                external_id: None,
                bbox: None,
                page: None,
            };
            let lines = ReconciliationService::add_statement_lines(id, check, vec![line]).await?;
            Ok(BankCheck {
                id: check,
                account,
                number,
                line: lines[0].id,
            })
        })
        .await
    }

    async fn next_bank_check(
        &self,
        id: Uuid,
        account: Uuid,
        [start, end]: [&str; 2],
        opening: &str,
        ending: &str,
    ) -> laravel::Result<Uuid> {
        let input = CreateReconciliationInput {
            financial_account_id: account,
            statement_start_date: day(start),
            statement_end_date: day(end),
            beginning_balance: Some(amount(opening)),
            statement_ending_balance: amount(ending),
        };
        Ok(ReconciliationService::create(id, input).await?.id)
    }

    /// The line of an entry on the bank account.
    async fn bank_line(&self, entry: Uuid) -> laravel::Result<Uuid> {
        self.line_on(BANK, entry).await
    }

    async fn line_on(&self, number: &str, entry: Uuid) -> laravel::Result<Uuid> {
        let line = db::query!(
            "SELECT l.id FROM journal_lines l JOIN accounts a ON a.id = l.account_id
             WHERE l.journal_header_id = {entry} AND a.account_number = {number}"
        )
        .scalar()
        .await?;
        Ok(line.expect("a line on the account"))
    }

    async fn match_bank(&self, check: &BankCheck, entry: Uuid) -> laravel::Result<()> {
        let (owner, line) = (self.owner, self.line_on(check.number, entry).await?);
        self.run(async |id| {
            ReconciliationService::match_statement_line(id, owner, check.id, check.line, vec![line]).await?;
            Ok(())
        })
        .await
    }

    /// The lines of entries that are matched in a bank check.
    async fn matched(&self, check: &BankCheck) -> laravel::Result<Vec<Uuid>> {
        let check = check.id;
        let detail = self
            .run(async |id| ReconciliationService::get_detail(id, check).await)
            .await?;
        Ok(detail.matches.iter().map(|matched| matched.journal_line_id).collect())
    }

    async fn finish(&self, check: &BankCheck) -> laravel::Result<()> {
        let owner = self.owner;
        self.run(async |id| {
            ReconciliationService::finalize(id, owner, check.id).await?;
            Ok(())
        })
        .await
    }

    /// The bank check after `check`, of the days from `start` to `end`.
    async fn check_after(&self, check: &BankCheck, days: [&str; 2]) -> laravel::Result<Uuid> {
        self.run(async |id| self.next_bank_check(id, check.account, days, "0", "0").await)
            .await
    }

    async fn close_december(&self) -> laravel::Result<()> {
        let owner = self.owner;
        self.run(async |id| {
            PeriodCloseService::close_period(id, day("2026-12-31"), owner).await?;
            Ok(())
        })
        .await
    }

    /// What the open lines of a bank check come to.
    async fn open_sum(&self, check: Uuid) -> laravel::Result<Decimal> {
        let detail = self
            .run(async |id| ReconciliationService::get_detail(id, check).await)
            .await?;
        Ok(detail.uncleared_total)
    }

    /// The lines of entries that the page of a bank check offers.
    async fn offered(&self, app: &Application, check: Uuid) -> laravel::Result<Vec<String>> {
        let owner = User::find(self.owner as u64).await?.expect("the owner");
        let page = app
            .get(format!("/w/carinderia/reconciliations/{check}"))
            .acting_as(&owner)
            .await;
        assert_eq!(page.status(), 200, "{}", page.text());
        let page = page.json();
        let lines = page["ledger_lines"].as_array().expect("the lines");
        Ok(lines
            .iter()
            .map(|line| line["journal_line_id"].as_str().expect("an id").to_string())
            .collect())
    }

    /// How many entries, and how many rows of the bridge.
    async fn counts(&self) -> laravel::Result<(Option<i64>, Option<i64>)> {
        let id = self.id;
        Ok((
            db::query!("SELECT COUNT(*) FROM journal_headers WHERE workspace_id = {id}")
                .scalar()
                .await?,
            db::query!("SELECT COUNT(*) FROM entry_sources WHERE workspace_id = {id}")
                .scalar()
                .await?,
        ))
    }
}

struct BankCheck {
    id: Uuid,
    account: Uuid,
    number: &'static str,
    line: Uuid,
}

fn cost_against_drawer(sum: &str) -> Vec<(String, Decimal, Decimal)> {
    vec![
        (COSTS.into(), amount(sum), amount("0")),
        (DRAWER.into(), amount("0"), amount(sum)),
    ]
}

fn drawer_against_cost(sum: &str) -> Vec<(String, Decimal, Decimal)> {
    let turned = cost_against_drawer(sum).into_iter();
    turned.map(|(number, debit, credit)| (number, credit, debit)).collect()
}

#[laravel::test(app = crate::testing::create)]
async fn a_changed_part_is_taken_back_and_posted_again(_app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    let owner_took = async || books.paid("owner", "300", "300", None).await;
    let first = books
        .save(
            1,
            vec![books.paid("cost", "1500", "1500", None).await?, owner_took().await?],
        )
        .await?;
    assert_eq!(books.lines(first[0]).await?, cost_against_drawer("1500"));

    // The part of the owner is the same, so nothing is posted for it.
    let second = books
        .save(
            2,
            vec![books.paid("cost", "1800", "1800", None).await?, owner_took().await?],
        )
        .await?;
    let [back, again] = second[..] else {
        panic!("two entries: {second:?}")
    };
    assert_eq!(books.lines(back).await?, drawer_against_cost("1500"));
    assert_eq!(books.entry(back).await?.reverses_journal_id, Some(first[0]));
    assert_eq!(books.entry(first[0]).await?.reversed_by_journal_id, Some(back));
    assert_eq!(books.lines(again).await?, cost_against_drawer("1800"));
    assert_eq!(books.entry(again).await?.reverses_journal_id, None);
    assert_eq!(books.balance(COSTS, None).await?, amount("2100"));

    let third = books.save(3, vec![owner_took().await?]).await?;
    assert_eq!(third.len(), 1);
    assert_eq!(books.lines(third[0]).await?, drawer_against_cost("1800"));
    assert_eq!(books.entry(third[0]).await?.reverses_journal_id, Some(again));
    books.save(4, Vec::new()).await?;
    assert_eq!(books.balance(COSTS, None).await?, amount("0"));
    assert_eq!(books.balance(DRAWER, None).await?, amount("0"));
    assert_eq!(books.counts().await?, (Some(6), Some(6)));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn the_same_again_posts_nothing(_app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    books
        .save(1, vec![books.paid("cost", "1500", "1500", None).await?])
        .await?;
    let again = books
        .save(2, vec![books.paid("cost", "1500", "1500", None).await?])
        .await?;
    assert!(again.is_empty());
    assert_eq!(books.counts().await?, (Some(1), Some(1)));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn every_line_keeps_its_shop(_app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    let (id, shop, department) = (books.id, str::uuid(), str::uuid());
    db::query!(
        "INSERT INTO dimensions (id, workspace_id, dimension_type, code, name)
         VALUES ({shop}, {id}, 'location', 'SHOP', 'Shop'), ({department}, {id}, 'department', 'OPS', 'Kitchen')"
    )
    .insert()
    .await?;
    books
        .save(1, vec![books.paid("cost", "90", "90", Some(shop)).await?])
        .await?;
    assert_eq!(books.balance(COSTS, Some(shop)).await?, amount("90"));
    assert_eq!(books.balance(COSTS, None).await?, amount("0"));

    // Without its shop it is another cost, although the amount is the same.
    books.save(2, vec![books.paid("cost", "90", "90", None).await?]).await?;
    assert_eq!(books.balance(COSTS, Some(shop)).await?, amount("0"));
    assert_eq!(books.balance(COSTS, None).await?, amount("90"));
    books
        .save(3, vec![books.paid("cost", "90", "90", Some(shop)).await?])
        .await?;
    books.save(4, Vec::new()).await?;
    assert_eq!(books.balance(COSTS, Some(shop)).await?, amount("0"));
    assert_eq!(books.balance(COSTS, None).await?, amount("0"));

    let refused = books
        .save(5, vec![books.paid("cost", "90", "90", Some(department)).await?])
        .await
        .expect_err("a department is no place");
    assert_eq!(refused.to_string(), "A place of this entry is not in this business");
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_closed_month_writes_today_and_keeps_the_tax_day(app: Application) -> laravel::Result<()> {
    // Early on January 18 in Manila, still January 17 in UTC.
    app.travel_to("2027-01-17T17:00:00Z".parse::<Timestamp>()?);
    let books = Carinderia::open("2026-12-05").await?;
    let first = books
        .save(1, vec![books.paid("cost", "1500", "1500", None).await?])
        .await?;
    let entry = books.entry(first[0]).await?;
    assert_eq!((entry.entry_date, entry.tax_day), (day("2026-12-05"), None));

    let owner = books.owner;
    books
        .run(async |id| PeriodCloseService::close_period(id, day("2026-12-31"), owner).await)
        .await?;
    let second = books
        .save(2, vec![books.paid("cost", "1800", "1800", None).await?])
        .await?;
    assert_eq!(second.len(), 2);
    for id in second {
        let entry = books.entry(id).await?;
        assert_eq!(entry.entry_date, day("2027-01-18"));
        assert_eq!(entry.tax_day, Some(day("2026-12-05")));
    }
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_full_take_back_links_the_two_entries(_app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    let saved = books.save(1, vec![books.paid("cost", "90", "90", None).await?]).await?[0];
    let back = books.save(2, Vec::new()).await?[0];
    let (saved_entry, back_entry) = (books.entry(saved).await?, books.entry(back).await?);
    assert_eq!(back_entry.reverses_journal_id, Some(saved));
    assert_eq!(saved_entry.reversed_by_journal_id, Some(back));
    assert_eq!(
        (saved_entry.status.as_str(), back_entry.status.as_str()),
        ("posted", "posted")
    );
    assert_eq!(books.lines(back).await?, drawer_against_cost("90"));

    // Saved once more, it is taken back once more.
    let saved = books.save(3, vec![books.paid("cost", "95", "95", None).await?]).await?[0];
    let back = books.save(4, Vec::new()).await?[0];
    assert_eq!(books.entry(back).await?.reverses_journal_id, Some(saved));
    assert_eq!(books.balance(COSTS, None).await?, amount("0"));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_part_that_fails_leaves_nothing(_app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    let good = books.paid("cost", "90", "90", None).await?;
    let unbalanced = books.paid("owner", "100", "99", None).await?;
    let refused = books.save(1, vec![good, unbalanced]).await.expect_err("100 against 99");
    assert!(refused.to_string().contains("unbalanced"), "{refused}");
    assert_eq!(books.counts().await?, (Some(0), Some(0)));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_record_on_another_day_moves_its_entry(_app: Application) -> laravel::Result<()> {
    let mut books = Carinderia::open("2027-01-17").await?;
    books.save(1, vec![books.paid("cost", "90", "90", None).await?]).await?;
    books.day = day("2027-01-18");
    let moved = books.save(2, vec![books.paid("cost", "90", "90", None).await?]).await?;
    assert_eq!(moved.len(), 2);
    assert_eq!(books.costs_on("2027-01-17").await?, amount("0"));
    assert_eq!(books.costs_on("2027-01-18").await?, amount("90"));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_corrected_tax_without_a_tax_code_ends_at_nothing(_app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    let uncoded_tax = async || {
        books
            .run(async |id| {
                let report = TaxExportService::tax_summary(id, day("2027-01-01"), day("2027-03-31")).await?;
                Ok(report
                    .uncoded_tax_accounts
                    .into_iter()
                    .map(|account| (account.account_number, account.amount))
                    .collect::<Vec<_>>())
            })
            .await
    };
    for (version, sum) in [(1, "120"), (2, "100")] {
        books
            .save(version, vec![books.between(DRAWER, "21100", sum).await?])
            .await?;
        assert_eq!(uncoded_tax().await?, [("21100".to_string(), amount(sum))]);
    }
    books.save(3, Vec::new()).await?;
    assert_eq!(uncoded_tax().await?, []);
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn an_entry_on_an_inactive_account_is_still_taken_back(_app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    let saved = books.save(1, vec![books.between(RENT, DRAWER, "90").await?]).await?[0];
    let rent = books.line(RENT, "0", None).await?.account_id;
    books.run(async |id| AccountService::deactivate(id, rent).await).await?;

    let refused = books
        .save(2, vec![books.between(RENT, DRAWER, "95").await?])
        .await
        .expect_err("a new entry needs active accounts");
    assert!(refused.to_string().contains("inactive"), "{refused}");
    assert_eq!(books.counts().await?, (Some(1), Some(1)));

    let back = books.save(2, Vec::new()).await?;
    assert_eq!(books.entry(back[0]).await?.reverses_journal_id, Some(saved));
    assert_eq!(books.balance(RENT, None).await?, amount("0"));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn after_a_month_is_opened_again_each_entry_is_taken_back_on_its_own_date(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to("2027-01-18T04:00:00Z".parse::<Timestamp>()?);
    let books = Carinderia::open("2026-12-05").await?;
    let (december, january, owner) = (day("2026-12-05"), day("2027-01-18"), books.owner);
    let first = books.save(1, vec![books.paid("cost", "90", "90", None).await?]).await?;
    books
        .run(async |id| PeriodCloseService::close_period(id, day("2026-12-31"), owner).await)
        .await?;
    let fixed = books
        .save(2, vec![books.paid("cost", "100", "100", None).await?])
        .await?;
    books
        .run(async |id| PeriodCloseService::reopen_period(id, None, "A late receipt", owner).await)
        .await?;
    app.travel_to("2027-01-20T04:00:00Z".parse::<Timestamp>()?);
    let undone = books.save(3, Vec::new()).await?;

    let ([saved], [back, new], [new_back]) = (&first[..], &fixed[..], &undone[..]) else {
        panic!("one, two and one entries: {first:?} {fixed:?} {undone:?}")
    };
    for (entry, entry_date, tax_day, reverses, reversed_by) in [
        (saved, december, None, None, Some(*back)),
        (back, january, Some(december), Some(*saved), None),
        (new, january, Some(december), None, Some(*new_back)),
        (new_back, january, Some(december), Some(*new), None),
    ] {
        let entry = books.entry(*entry).await?;
        assert_eq!((entry.entry_date, entry.tax_day), (entry_date, tax_day));
        assert_eq!(
            (entry.reverses_journal_id, entry.reversed_by_journal_id),
            (reverses, reversed_by)
        );
    }
    assert_eq!(books.balance(COSTS, None).await?, amount("0"));
    assert_eq!(books.balance(DRAWER, None).await?, amount("0"));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_bank_file_finds_the_corrected_cost(_app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    books.save(1, vec![books.between(COSTS, BANK, "1500").await?]).await?;
    let corrected = books.save(2, vec![books.between(COSTS, BANK, "1800").await?]).await?;

    let bank = books.line(BANK, "0", None).await?.account_id;
    let rows = ["-1800", "-1500", "1500"].map(|sum| {
        Some(RepeatCandidate {
            entry_date: day("2027-01-18"),
            signed_amount: amount(sum),
            description: "Rice".into(),
            reference: None,
        })
    });
    let found = books
        .run(async |id| find_possible_duplicates_except(id, bank, &rows, &BTreeSet::new()).await)
        .await?;
    let found: Vec<Option<Uuid>> = found.into_iter().map(|entry| Some(entry?.journal_id)).collect();
    assert_eq!(found, [Some(corrected[1]), None, None]);
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_finished_bank_check_stays_and_the_take_back_is_open_in_the_next(app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    let saved = books.save(1, vec![books.between(COSTS, BANK, "1500").await?]).await?[0];
    let check = books.bank_check("-1500").await?;
    books.match_bank(&check, saved).await?;
    let read = async || {
        books
            .run(async |id| {
                let detail = ReconciliationService::get_detail(id, check.id).await?;
                Ok(serde_json::json!([detail.reconciliation, detail.matches]))
            })
            .await
    };
    books.finish(&check).await?;
    let finished = read().await?;
    assert_eq!(finished[0]["status"], "completed");

    let back = books.save(2, Vec::new()).await?[0];
    assert_eq!(read().await?, finished);

    let next = books.check_after(&check, FEBRUARY).await?;
    let open = books.bank_line(back).await?.to_string();
    assert_eq!(books.offered(&app, next).await?, [open]);
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn after_a_finished_bank_check_only_another_amount_is_open(app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    let saved = books.save(1, vec![books.between(COSTS, BANK, "1500").await?]).await?[0];
    let check = books.bank_check("-1500").await?;
    books.match_bank(&check, saved).await?;
    books.finish(&check).await?;
    let next = books.check_after(&check, FEBRUARY).await?;

    books.save(2, vec![books.between(RENT, BANK, "1500").await?]).await?;
    assert_eq!(books.offered(&app, next).await?, Vec::<String>::new());
    assert_eq!(books.open_sum(next).await?, amount("0"));

    let other = books.save(3, vec![books.between(RENT, BANK, "1800").await?]).await?;
    let (back, new) = (books.bank_line(other[0]).await?, books.bank_line(other[1]).await?);
    assert_eq!(books.offered(&app, next).await?, [back.to_string(), new.to_string()]);
    assert_eq!(books.open_sum(next).await?, amount("-300"));
    assert_eq!(books.matched(&check).await?, [books.bank_line(saved).await?]);
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_bank_match_goes_along_when_the_amount_and_the_account_stay(app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    let saved = books.save(1, vec![books.between(COSTS, BANK, "1500").await?]).await?[0];
    let check = books.bank_check("-1500").await?;
    books.match_bank(&check, saved).await?;

    let fixed = books.save(2, vec![books.between(RENT, BANK, "1500").await?]).await?;
    let moved = books.bank_line(fixed[1]).await?;
    assert_eq!(books.matched(&check).await?, [moved]);
    assert_eq!(books.offered(&app, check.id).await?, [moved.to_string()]);
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_bank_match_that_does_not_fit_any_more_is_removed(_app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    let saved = books.save(1, vec![books.between(COSTS, BANK, "1500").await?]).await?[0];
    let check = books.bank_check("-1500").await?;
    let from_the_bank = async || books.between(COSTS, BANK, "1500").await;
    books.match_bank(&check, saved).await?;

    books.save(2, vec![books.between(COSTS, BANK, "1800").await?]).await?;
    assert_eq!(books.matched(&check).await?, Vec::<Uuid>::new());

    let again = books.save(3, vec![from_the_bank().await?]).await?[1];
    books.match_bank(&check, again).await?;
    books.save(4, vec![books.between(COSTS, DRAWER, "1500").await?]).await?;
    assert_eq!(books.matched(&check).await?, Vec::<Uuid>::new());

    let again = books.save(5, vec![from_the_bank().await?]).await?[1];
    books.match_bank(&check, again).await?;
    books.save(6, Vec::new()).await?;
    assert_eq!(books.matched(&check).await?, Vec::<Uuid>::new());
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_bank_check_offers_only_the_entry_that_stands(app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    let saved = books.save(1, vec![books.between(COSTS, BANK, "1500").await?]).await?[0];
    let check = books.bank_check("-1500").await?;
    let fixed = books.save(2, vec![books.between(COSTS, BANK, "1800").await?]).await?;
    let open = books.bank_line(fixed[1]).await?.to_string();
    assert_eq!(books.offered(&app, check.id).await?, [open]);
    let refused = books.match_bank(&check, saved).await.expect_err("it was corrected");
    assert!(refused.to_string().contains("This entry was corrected"), "{refused}");

    books.save(3, Vec::new()).await?;
    assert_eq!(books.offered(&app, check.id).await?, Vec::<String>::new());
    let refused = books.match_bank(&check, fixed[1]).await.expect_err("it was taken back");
    assert!(refused.to_string().contains("This entry was corrected"), "{refused}");
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_match_of_a_closed_month_stays_when_only_the_cost_changes(app: Application) -> laravel::Result<()> {
    app.travel_to("2027-01-18T04:00:00Z".parse::<Timestamp>()?);
    let books = Carinderia::open("2026-12-05").await?;
    let saved = books.save(1, vec![books.between(COSTS, BANK, "1500").await?]).await?[0];
    let check = books.bank_check_of(BANK, DECEMBER, "-1500").await?;
    books.match_bank(&check, saved).await?;
    books.close_december().await?;
    let next = books.check_after(&check, JANUARY).await?;

    let line = books.bank_line(saved).await?;
    for (version, account) in [(2, RENT), (3, COSTS), (4, RENT)] {
        books
            .save(version, vec![books.between(account, BANK, "1500").await?])
            .await?;
        assert_eq!(books.matched(&check).await?, [line]);
        assert_eq!(books.offered(&app, check.id).await?, [line.to_string()]);
        assert_eq!(books.offered(&app, next).await?, Vec::<String>::new());
        assert_eq!(books.open_sum(next).await?, amount("0"));
    }
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_match_stays_on_the_day_that_the_bank_shows(app: Application) -> laravel::Result<()> {
    app.travel_to("2027-02-10T04:00:00Z".parse::<Timestamp>()?);
    let books = Carinderia::open("2027-01-20").await?;
    let owner = books.owner;
    let saved = books.save(1, vec![books.between(COSTS, BANK, "1500").await?]).await?[0];
    let check = books.bank_check_of(BANK, ["2027-01-15", "2027-02-14"], "-1500").await?;
    books.match_bank(&check, saved).await?;
    books
        .run(async |id| PeriodCloseService::close_period(id, day("2027-01-31"), owner).await)
        .await?;

    let fixed = books.save(2, vec![books.between(RENT, BANK, "1500").await?]).await?;
    let line = books.bank_line(saved).await?;
    assert_eq!(books.matched(&check).await?, [line]);
    assert_eq!(books.offered(&app, check.id).await?, [line.to_string()]);
    assert_eq!(books.open_sum(check.id).await?, amount("0"));
    for entry in fixed {
        let refused = books.match_bank(&check, entry).await.expect_err("it is left out");
        assert!(refused.to_string().contains("This entry was corrected"), "{refused}");
    }
    assert_eq!(books.matched(&check).await?, [line]);
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn equal_lines_follow_the_bank_check_of_each(app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    let (id, owner, shop) = (books.id, books.owner, str::uuid());
    db::query!(
        "INSERT INTO dimensions (id, workspace_id, dimension_type, code, name)
         VALUES ({shop}, {id}, 'location', 'SHOP', 'Shop')"
    )
    .insert()
    .await?;
    let two_payments = async |account: &str| {
        laravel::Result::<Part>::Ok(Part {
            name: "cost".into(),
            lines: vec![
                books.line(account, "200", None).await?,
                books.line(BANK, "-100", None).await?,
                books.line(BANK, "-100", Some(shop)).await?,
            ],
        })
    };
    let bank_lines = async |entry: Uuid| {
        books
            .run(async |id| {
                let entry = JournalService::get_journal(id, entry).await?;
                Ok([entry.lines[1].id, entry.lines[2].id])
            })
            .await
    };
    let saved = books.save(1, vec![two_payments(COSTS).await?]).await?[0];
    let [first, second] = bank_lines(saved).await?;
    let finished = books.bank_check("-100").await?;
    let february = books.check_after(&finished, FEBRUARY).await?;
    books
        .run(async |id| {
            ReconciliationService::match_statement_line(id, owner, finished.id, finished.line, vec![first]).await?;
            let line = StatementLineInput {
                transaction_date: day("2027-02-01"),
                description: "Rice".into(),
                reference: None,
                amount: amount("-100"),
                external_id: None,
                bbox: None,
                page: None,
            };
            let line = ReconciliationService::add_statement_lines(id, february, vec![line]).await?[0].id;
            ReconciliationService::match_statement_line(id, owner, february, line, vec![second]).await?;
            Ok(())
        })
        .await?;
    books.finish(&finished).await?;

    let fixed = books.save(2, vec![two_payments(RENT).await?]).await?[1];
    let [_, moved] = bank_lines(fixed).await?;
    assert_eq!(books.matched(&finished).await?, [first]);
    assert_eq!(books.offered(&app, february).await?, [moved.to_string()]);
    assert_eq!(books.open_sum(february).await?, amount("0"));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn an_entry_of_a_closed_month_is_still_offered_to_its_bank_check(app: Application) -> laravel::Result<()> {
    app.travel_to("2027-01-18T04:00:00Z".parse::<Timestamp>()?);
    let books = Carinderia::open("2026-12-05").await?;
    let saved = books.save(1, vec![books.between(COSTS, BANK, "1500").await?]).await?[0];
    let check = books.bank_check_of(BANK, DECEMBER, "-1500").await?;
    books.close_december().await?;

    books.save(2, vec![books.between(RENT, BANK, "1500").await?]).await?;
    let line = books.bank_line(saved).await?;
    assert_eq!(books.offered(&app, check.id).await?, [line.to_string()]);
    assert_eq!(books.open_sum(check.id).await?, amount("-1500"));
    books.match_bank(&check, saved).await?;
    assert_eq!(books.matched(&check).await?, [line]);
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn an_undo_of_a_closed_month_leaves_two_ordinary_lines(app: Application) -> laravel::Result<()> {
    app.travel_to("2027-01-18T04:00:00Z".parse::<Timestamp>()?);
    let books = Carinderia::open("2026-12-05").await?;
    let saved = books.save(1, vec![books.between(COSTS, BANK, "1500").await?]).await?[0];
    let check = books.bank_check_of(BANK, DECEMBER, "-1500").await?;
    books.close_december().await?;
    let next = books.check_after(&check, JANUARY).await?;

    let back = books.save(2, Vec::new()).await?[0];
    let (line, back) = (books.bank_line(saved).await?, books.bank_line(back).await?);
    assert_eq!(books.offered(&app, check.id).await?, [line.to_string()]);
    assert_eq!(books.offered(&app, next).await?, [line.to_string(), back.to_string()]);
    books.match_bank(&check, saved).await?;
    assert_eq!(books.offered(&app, next).await?, [back.to_string()]);
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_save_after_an_undo_is_one_fix(app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    let cost = async || books.between(COSTS, BANK, "1500").await;
    let saved = books.save(1, vec![cost().await?]).await?[0];
    let check = books.bank_check("-1500").await?;
    books.match_bank(&check, saved).await?;
    books.finish(&check).await?;
    let next = books.check_after(&check, FEBRUARY).await?;

    for version in [2, 4] {
        books.save(version, Vec::new()).await?;
        assert_eq!(books.offered(&app, next).await?.len(), 1);
        books.save(version + 1, vec![cost().await?]).await?;
        assert_eq!(books.offered(&app, next).await?, Vec::<String>::new());
        assert_eq!(books.open_sum(next).await?, amount("0"));
    }
    assert_eq!(books.matched(&check).await?, [books.bank_line(saved).await?]);
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_cost_that_is_saved_again_on_its_day_stands_in_for_the_old_one(app: Application) -> laravel::Result<()> {
    app.travel_to("2027-01-18T04:00:00Z".parse::<Timestamp>()?);
    let books = Carinderia::open("2026-12-05").await?;
    let owner = books.owner;
    let cost = async || books.between(COSTS, BANK, "1500").await;
    let saved = books.save(1, vec![cost().await?]).await?[0];
    let check = books.bank_check_of(BANK, DECEMBER, "-1500").await?;
    books.close_december().await?;
    books.save(2, Vec::new()).await?;
    books
        .run(async |id| PeriodCloseService::reopen_period(id, None, "A late receipt", owner).await)
        .await?;

    let again = books.save(3, vec![cost().await?]).await?[0];
    let new = books.bank_line(again).await?.to_string();
    assert_eq!(books.offered(&app, check.id).await?, std::slice::from_ref(&new));
    assert_eq!(books.open_sum(check.id).await?, amount("-1500"));
    let next = books.check_after(&check, JANUARY).await?;
    assert_eq!(books.offered(&app, next).await?, [new]);
    let refused = books
        .match_bank(&check, saved)
        .await
        .expect_err("the new one stands in");
    assert!(refused.to_string().contains("This entry was corrected"), "{refused}");
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn an_undo_of_a_closed_month_keeps_the_match(app: Application) -> laravel::Result<()> {
    app.travel_to("2027-01-18T04:00:00Z".parse::<Timestamp>()?);
    let books = Carinderia::open("2026-12-05").await?;
    let saved = books.save(1, vec![books.between(COSTS, BANK, "1500").await?]).await?[0];
    let check = books.bank_check_of(BANK, DECEMBER, "-1500").await?;
    books.match_bank(&check, saved).await?;
    books.close_december().await?;
    let next = books.check_after(&check, JANUARY).await?;

    let back = books.save(2, Vec::new()).await?[0];
    assert_eq!(books.matched(&check).await?, [books.bank_line(saved).await?]);
    assert_eq!(
        books.offered(&app, next).await?,
        [books.bank_line(back).await?.to_string()]
    );
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_transfer_follows_the_bank_check_of_each_account(app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    let (id, shop) = (books.id, str::uuid());
    db::query!(
        "INSERT INTO dimensions (id, workspace_id, dimension_type, code, name)
         VALUES ({shop}, {id}, 'location', 'SHOP', 'Shop')"
    )
    .insert()
    .await?;
    let saved = books.save(1, vec![books.between(DRAWER, BANK, "500").await?]).await?[0];
    let finished = books.bank_check("-500").await?;
    books.match_bank(&finished, saved).await?;
    books.finish(&finished).await?;
    let open = books.bank_check_of(DRAWER, JANUARY, "500").await?;
    books.match_bank(&open, saved).await?;

    let mut at_the_shop = books.between(DRAWER, BANK, "500").await?;
    for line in &mut at_the_shop.lines {
        line.location_id = Some(shop);
    }
    let fixed = books.save(2, vec![at_the_shop]).await?;
    let moved = books.line_on(DRAWER, fixed[1]).await?;
    assert_eq!(books.matched(&open).await?, [moved]);
    assert_eq!(books.offered(&app, open.id).await?, [moved.to_string()]);
    assert_eq!(books.matched(&finished).await?, [books.bank_line(saved).await?]);
    let next = books.check_after(&finished, FEBRUARY).await?;
    assert_eq!(books.offered(&app, next).await?, Vec::<String>::new());

    for entry in [saved, fixed[0]] {
        let refused = books.match_bank(&open, entry).await.expect_err("it was taken back");
        assert!(refused.to_string().contains("This entry was corrected"), "{refused}");
    }
    assert_eq!(books.matched(&open).await?, [moved]);
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn books_that_are_closed_until_today_take_nothing(app: Application) -> laravel::Result<()> {
    app.travel_to("2027-01-18T04:00:00Z".parse::<Timestamp>()?);
    let books = Carinderia::open("2027-01-18").await?;
    let owner = books.owner;
    books
        .run(async |id| PeriodCloseService::close_period(id, day("2027-01-18"), owner).await)
        .await?;
    let refused = books
        .save(1, vec![books.paid("cost", "90", "90", None).await?])
        .await
        .expect_err("today is closed too");
    assert_eq!(
        refused.to_string(),
        "The books are closed until today. Open them first, or do this tomorrow."
    );
    assert_eq!(books.counts().await?, (Some(0), Some(0)));
    Ok(())
}
