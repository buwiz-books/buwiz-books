use std::collections::BTreeSet;

use laravel::Application;
use laravel::db;
use laravel::event;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

use super::books::{Part, Record, planned_lines, show};
use crate::accounting::bank_reference::{RepeatCandidate, find_possible_duplicates_except};
use crate::accounting::journal::DoorLine;
use crate::accounting::{
    AccountService, AmendJournalInput, CoaPreset, CreateFinancialAccountInput, CreateJournalInput,
    CreateReconciliationInput, FinancialAccountService, JournalLineInput, JournalService, PeriodCloseService,
    ReconciliationService, StatementLineInput, TaxExportService, TransactionKind, apply_coa_preset,
};
use crate::events::{JournalAmended, JournalPosted};
use crate::models::{User, WorkspaceRole};
use crate::tenancy::with_workspace_context;

const COSTS: &str = "60100";
const DRAWER: &str = "10100";
const BANK: &str = "10200";
const RENT: &str = "60200";
const DECEMBER: [&str; 2] = ["2026-12-01", "2026-12-31"];
const JANUARY: [&str; 2] = ["2027-01-01", "2027-01-31"];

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
    slug: &'static str,
    owner: i64,
    cost: Uuid,
    day: Date,
}

impl Carinderia {
    async fn open(cost_day: &str) -> laravel::Result<Self> {
        Self::open_as("carinderia", cost_day).await
    }

    async fn open_as(slug: &'static str, cost_day: &str) -> laravel::Result<Self> {
        let owner = User::factory().create().await?.id as i64;
        let id = str::uuid();
        db::query!(
            "INSERT INTO workspaces (id, name, slug, functional_currency, timezone, created_by)
             VALUES ({id}, 'Carinderia', {slug}, 'PHP', 'Asia/Manila', {owner})"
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
            slug,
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
            entry_day: None,
        })
    }

    /// The same between an account and the bank, as a person types it.
    async fn typed(&self, debit: &str, sum: &str, entry_date: Date) -> laravel::Result<CreateJournalInput> {
        let part = self.between(debit, BANK, sum).await?;
        let lines = part.lines.into_iter().zip([(sum, "0"), ("0", sum)]);
        Ok(CreateJournalInput {
            entry_date,
            transaction_type: TransactionKind::Journal,
            description: "Rice".into(),
            reference: None,
            currency_code: "PHP".into(),
            exchange_rate: None,
            party_id: None,
            idempotency_key: None,
            lines: lines
                .map(|(line, (debit, credit))| JournalLineInput {
                    account_id: line.account_id,
                    description: None,
                    debit: amount(debit),
                    credit: amount(credit),
                    party_id: None,
                    tax_code_id: None,
                    dimension_id: None,
                })
                .collect(),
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
            entry_day: None,
        })
    }

    fn record(&self) -> Record<'static> {
        Record {
            kind: "cost",
            id: self.cost,
            day: self.day,
            entry_day: None,
            words: "Rice".into(),
            keeps: &[],
        }
    }

    /// Saves a version of the cost the way the door does: the books, and then the receipt.
    async fn save(&self, version: i32, parts: Vec<Part>) -> laravel::Result<Vec<Uuid>> {
        let (owner, receipt) = (self.owner, str::uuid());
        let record = self.record();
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

    /// Starts a bank check with one line of the statement, on the day of the cost.
    async fn bank_check(&self, days: [&str; 2], sum: &str) -> laravel::Result<BankCheck> {
        let (bank, line) = (self.line(BANK, "0", None).await?.account_id, amount(sum));
        self.run(async |id| {
            let account = FinancialAccountService::create(
                id,
                CreateFinancialAccountInput {
                    account_id: bank,
                    name: "Bank".into(),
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
        let line = db::query!(
            "SELECT l.id FROM journal_lines l JOIN accounts a ON a.id = l.account_id
             WHERE l.journal_header_id = {entry} AND a.account_number = {BANK}"
        )
        .scalar()
        .await?;
        Ok(line.expect("a line on the account"))
    }

    async fn match_bank(&self, check: &BankCheck, entry: Uuid) -> laravel::Result<()> {
        let (owner, line) = (self.owner, self.bank_line(entry).await?);
        self.run(async |id| {
            ReconciliationService::match_statement_line(id, owner, check.id, check.line, vec![line]).await?;
            Ok(())
        })
        .await
    }

    /// The lines of entries that are matched in a bank check.
    async fn matched(&self, check: Uuid) -> laravel::Result<Vec<Uuid>> {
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
        let (owner, slug) = (User::find(self.owner as u64).await?.expect("the owner"), self.slug);
        let page = app
            .get(format!("/w/{slug}/reconciliations/{check}"))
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

    /// The activity log of the entries: what happened, to which entry, and by which entries.
    async fn told(&self) -> laravel::Result<Vec<Told>> {
        let id = self.id;
        db::query!(
            "SELECT action, entity_id,
                    metadata->>'original_entry_number' AS original_number,
                    (metadata->>'reversal_id')::uuid AS reversal_id,
                    (metadata->>'replacement_id')::uuid AS replacement_id
             FROM activity_logs
             WHERE workspace_id = {id} AND entity_type = 'journal'
             ORDER BY ctid"
        )
        .select_as()
        .await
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

#[derive(Debug, PartialEq, db::FromRow)]
struct Told {
    action: String,
    entity_id: Uuid,
    original_number: Option<String>,
    reversal_id: Option<Uuid>,
    replacement_id: Option<Uuid>,
}

impl Told {
    fn posted(entry: Uuid) -> Self {
        Self {
            action: "journal.posted".into(),
            entity_id: entry,
            original_number: None,
            reversal_id: None,
            replacement_id: None,
        }
    }

    fn amended(original: Uuid, number: &str, reversal: Uuid, replacement: Option<Uuid>) -> Self {
        Self {
            action: "journal.amended".into(),
            entity_id: original,
            original_number: Some(number.into()),
            reversal_id: Some(reversal),
            replacement_id: replacement,
        }
    }
}

struct BankCheck {
    id: Uuid,
    account: Uuid,
    line: Uuid,
}

/// The entry of each posting, and the business, original, reversal and replacement of each amendment.
type Events = (Vec<Uuid>, Vec<(Uuid, Uuid, Uuid, Option<Uuid>)>);

fn events_of(events: &event::EventFake) -> Events {
    let posted = events.dispatched::<JournalPosted>();
    let amended = events.dispatched::<JournalAmended>();
    (
        posted.iter().map(|event| event.journal_id).collect(),
        amended
            .iter()
            .map(|event| {
                (
                    event.workspace_id,
                    event.original_journal_id,
                    event.reversal_journal_id,
                    event.replacement_journal_id,
                )
            })
            .collect(),
    )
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
async fn a_record_keeps_an_account_that_is_inactive_by_now(_app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    books.save(1, vec![books.between(COSTS, DRAWER, "90").await?]).await?;
    let rent = books.line(RENT, "0", None).await?.account_id;
    books.run(async |id| AccountService::deactivate(id, rent).await).await?;
    let before = books.counts().await?;
    let refused = books
        .save(2, vec![books.between(RENT, DRAWER, "95").await?])
        .await
        .expect_err("the record did not have this account yet");
    let sentence = refused.to_string();
    assert!(sentence.starts_with("The account '60200 ") && sentence.ends_with("' is not active. Activate it first."));
    assert!(!sentence.contains(&rent.to_string()), "{sentence}");
    assert_eq!(books.counts().await?, before);

    books.run(async |id| AccountService::activate(id, rent).await).await?;
    books.save(2, vec![books.between(RENT, DRAWER, "95").await?]).await?;
    books.run(async |id| AccountService::deactivate(id, rent).await).await?;
    let changed = books.save(3, vec![books.between(RENT, DRAWER, "100").await?]).await?;
    assert_eq!(books.balance(RENT, None).await?, amount("100"));
    let back = books.save(4, Vec::new()).await?;
    assert_eq!(books.entry(back[0]).await?.reverses_journal_id, Some(changed[1]));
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
async fn a_second_fix_stays_in_the_month_of_the_first(app: Application) -> laravel::Result<()> {
    for (slug, opens_december) in [("closed", false), ("opened", true)] {
        app.travel_to("2027-01-18T04:00:00Z".parse::<Timestamp>()?);
        let books = Carinderia::open_as(slug, "2026-12-05").await?;
        let owner = books.owner;
        books.save(1, vec![books.paid("cost", "90", "90", None).await?]).await?;
        books.close_december().await?;
        let first = books
            .save(2, vec![books.paid("cost", "100", "100", None).await?])
            .await?;
        if opens_december {
            books
                .run(async |id| PeriodCloseService::reopen_period(id, None, "A late receipt", owner).await)
                .await?;
        }
        app.travel_to("2027-02-03T04:00:00Z".parse::<Timestamp>()?);
        let second = books
            .save(3, vec![books.paid("cost", "110", "110", None).await?])
            .await?;

        assert_eq!((first.len(), second.len()), (2, 2));
        for id in first.into_iter().chain(second) {
            let entry = books.entry(id).await?;
            assert_eq!(
                (entry.entry_date, entry.tax_day),
                (day("2027-01-18"), Some(day("2026-12-05"))),
                "{slug}"
            );
        }
        assert_eq!(books.costs_on("2026-12-05").await?, amount("90"));
        assert_eq!(books.costs_on("2027-01-18").await?, amount("20"));
        assert_eq!(books.costs_on("2027-02-03").await?, amount("0"));
    }
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_changed_day_moves_the_new_entry_to_that_day(app: Application) -> laravel::Result<()> {
    app.travel_to("2027-01-18T04:00:00Z".parse::<Timestamp>()?);
    let mut books = Carinderia::open("2026-12-05").await?;
    books.save(1, vec![books.paid("cost", "90", "90", None).await?]).await?;
    books.day = day("2026-12-07");
    let moved = books
        .save(2, vec![books.paid("cost", "100", "100", None).await?])
        .await?;
    let (back, new) = (books.entry(moved[0]).await?, books.entry(moved[1]).await?);
    assert_eq!((back.entry_date, back.tax_day), (day("2026-12-05"), None));
    assert_eq!((new.entry_date, new.tax_day), (day("2026-12-07"), None));
    assert_eq!(books.costs_on("2026-12-05").await?, amount("0"));
    assert_eq!(books.costs_on("2026-12-07").await?, amount("100"));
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

/// Who corrects the entry: a card, or a person on the page of the entry.
#[derive(Clone, Copy, Debug)]
enum By {
    Card,
    Person,
}

/// What bank matching shows of the entries of one correction, in the order old, back, new.
#[derive(Debug, PartialEq)]
struct BankSide {
    offered: Vec<&'static str>,
    matched: Vec<&'static str>,
    open: Decimal,
}

fn bank_side(offered: &[&'static str], matched: &[&'static str], open: &str) -> BankSide {
    BankSide {
        offered: offered.to_vec(),
        matched: matched.to_vec(),
        open: amount(open),
    }
}

/// A payment from the bank with its bank check, before somebody corrects it.
struct Payment {
    books: Carinderia,
    by: By,
    check: BankCheck,
    entry: Uuid,
}

impl Payment {
    /// 1,500 for costs. The bank check of its month has a line of 1,500.
    async fn made(by: By, paid_on: &str, month: [&str; 2]) -> laravel::Result<Self> {
        let slug = match by {
            By::Card => "card",
            By::Person => "person",
        };
        let books = Carinderia::open_as(slug, paid_on).await?;
        let entry = match by {
            By::Card => books.save(1, vec![books.between(COSTS, BANK, "1500").await?]).await?[0],
            By::Person => {
                let (input, owner) = (books.typed(COSTS, "1500", books.day).await?, books.owner);
                books
                    .run(async |id| JournalService::create_journal(id, "PHP", owner, input, true).await)
                    .await?
                    .header
                    .id
            }
        };
        let check = books.bank_check(month, "-1500").await?;
        Ok(Self {
            books,
            by,
            check,
            entry,
        })
    }

    async fn is_matched(&self) -> laravel::Result<()> {
        self.books.match_bank(&self.check, self.entry).await
    }

    /// Corrects the payment on the day `on`, or only takes it back. Returns the entries old, back and new.
    async fn corrected(&self, on: &str, new: Option<(&str, &str)>) -> laravel::Result<Vec<Uuid>> {
        let books = &self.books;
        let mut entries = vec![self.entry];
        match self.by {
            By::Card => {
                let mut parts = Vec::new();
                if let Some((account, sum)) = new {
                    parts.push(books.between(account, BANK, sum).await?);
                }
                entries.extend(books.save(2, parts).await?);
            }
            By::Person => {
                let replacement = match new {
                    Some((account, sum)) => Some(books.typed(account, sum, day(on)).await?),
                    None => None,
                };
                let input = AmendJournalInput {
                    amendment_date: day(on),
                    reason: "Wrong".into(),
                    replacement,
                };
                let (owner, entry) = (books.owner, self.entry);
                let amended = books
                    .run(async |id| JournalService::amend_journal(id, "PHP", owner, entry, input).await)
                    .await?;
                entries.push(amended.reversal.header.id);
                entries.extend(amended.replacement.map(|new| new.header.id));
            }
        }
        Ok(entries)
    }

    async fn bank_side(&self, app: &Application, check: Uuid, entries: &[Uuid]) -> laravel::Result<BankSide> {
        let offered = self.books.offered(app, check).await?;
        let matched = self.books.matched(check).await?;
        let mut side = bank_side(&[], &[], "0");
        side.open = self.books.open_sum(check).await?;
        for (name, entry) in ["old", "back", "new"].into_iter().zip(entries) {
            let line = self.books.bank_line(*entry).await?;
            if offered.contains(&line.to_string()) {
                side.offered.push(name);
            }
            if matched.contains(&line) {
                side.matched.push(name);
            }
        }
        assert_eq!((side.offered.len(), side.matched.len()), (offered.len(), matched.len()));
        Ok(side)
    }

    /// The correction is refused with `sentence`, and everything stays as it was.
    async fn stays(&self, on: &str, new: Option<(&str, &str)>, sentence: &str) -> laravel::Result<()> {
        let before = (
            self.books.counts().await?,
            self.books.matched(self.check.id).await?,
            self.books.entry(self.entry).await?,
        );
        let refused = self.corrected(on, new).await.expect_err("it is refused");
        assert_eq!(refused.to_string(), sentence, "{:?}", self.by);
        if let By::Card = self.by {
            let parts = match new {
                Some((account, sum)) => vec![self.books.between(account, BANK, sum).await?],
                None => Vec::new(),
            };
            let record = self.books.record();
            let looked = self.books.run(async |id| planned_lines(id, &record, parts).await).await;
            let refused = looked.err().expect("the look refuses it too");
            assert_eq!(refused.to_string(), sentence);
        }
        let after = (
            self.books.counts().await?,
            self.books.matched(self.check.id).await?,
            self.books.entry(self.entry).await?,
        );
        assert_eq!(after, before, "{:?}", self.by);
        Ok(())
    }
}

const FINISHED: &str = "Journal is cleared in a finalized reconciliation; reopen the reconciliation first";
const MATCHED: &str = "This entry is matched in an open reconciliation. Unmatch it first.";

#[laravel::test(app = crate::testing::create)]
async fn a_fix_of_a_matched_payment_is_an_amendment_for_the_bank_check(app: Application) -> laravel::Result<()> {
    for by in [By::Person, By::Card] {
        let payment = Payment::made(by, "2027-01-18", JANUARY).await?;
        payment.is_matched().await?;
        let entries = payment.corrected("2027-01-18", Some((RENT, "1500"))).await?;
        let side = payment.bank_side(&app, payment.check.id, &entries).await?;
        assert_eq!(side, bank_side(&["new"], &["new"], "0"), "{by:?}");
    }
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_fix_of_an_open_payment_is_an_amendment_for_the_bank_check(app: Application) -> laravel::Result<()> {
    for by in [By::Person, By::Card] {
        let payment = Payment::made(by, "2027-01-18", JANUARY).await?;
        let entries = payment.corrected("2027-01-18", Some((COSTS, "1800"))).await?;
        let side = payment.bank_side(&app, payment.check.id, &entries).await?;
        assert_eq!(side, bank_side(&["new"], &[], "-1800"), "{by:?}");
        for entry in &entries[..2] {
            let refused = payment.books.match_bank(&payment.check, *entry).await;
            assert_eq!(
                refused.expect_err("it was corrected").to_string(),
                "This entry was corrected. Match the entry that replaced it."
            );
        }
    }
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_fix_in_a_closed_month_is_an_amendment_for_the_bank_check(app: Application) -> laravel::Result<()> {
    app.travel_to("2027-01-18T04:00:00Z".parse::<Timestamp>()?);
    for by in [By::Person, By::Card] {
        let payment = Payment::made(by, "2026-12-05", DECEMBER).await?;
        payment.books.close_december().await?;
        let next = payment.books.check_after(&payment.check, JANUARY).await?;
        let entries = payment.corrected("2027-01-18", Some((RENT, "1500"))).await?;
        let december = payment.bank_side(&app, payment.check.id, &entries).await?;
        assert_eq!(december, bank_side(&[], &[], "0"), "{by:?}");
        let january = payment.bank_side(&app, next, &entries).await?;
        assert_eq!(january, bank_side(&["new"], &[], "-1500"), "{by:?}");
    }
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn an_undo_is_a_reversal_for_the_bank_check(app: Application) -> laravel::Result<()> {
    for by in [By::Person, By::Card] {
        let payment = Payment::made(by, "2027-01-18", JANUARY).await?;
        let entries = payment.corrected("2027-01-18", None).await?;
        let side = payment.bank_side(&app, payment.check.id, &entries).await?;
        assert_eq!(side, bank_side(&["old", "back"], &[], "0"), "{by:?}");
        payment.is_matched().await?;
        let side = payment.bank_side(&app, payment.check.id, &entries).await?;
        assert_eq!(side, bank_side(&["old", "back"], &["old"], "1500"), "{by:?}");
    }
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn an_undo_of_a_matched_payment_keeps_the_match(app: Application) -> laravel::Result<()> {
    for by in [By::Person, By::Card] {
        let payment = Payment::made(by, "2027-01-18", JANUARY).await?;
        payment.is_matched().await?;
        let entries = payment.corrected("2027-01-18", None).await?;
        let side = payment.bank_side(&app, payment.check.id, &entries).await?;
        assert_eq!(side, bank_side(&["old", "back"], &["old"], "1500"), "{by:?}");
    }
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_fix_that_no_amendment_may_do_writes_nothing(app: Application) -> laravel::Result<()> {
    app.travel_to("2027-01-18T04:00:00Z".parse::<Timestamp>()?);
    for by in [By::Person, By::Card] {
        let payment = Payment::made(by, "2026-12-05", DECEMBER).await?;
        payment.is_matched().await?;
        payment.stays("2026-12-05", Some((COSTS, "1800")), MATCHED).await?;

        // In a closed month the new entry is after the last day of the statement.
        payment.books.close_december().await?;
        payment.stays("2027-01-18", Some((RENT, "1500")), MATCHED).await?;
    }
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_finished_bank_check_keeps_its_payments(_app: Application) -> laravel::Result<()> {
    for by in [By::Person, By::Card] {
        let payment = Payment::made(by, "2027-01-18", JANUARY).await?;
        payment.is_matched().await?;
        payment.books.finish(&payment.check).await?;
        payment.stays("2027-01-18", Some((RENT, "1500")), FINISHED).await?;
        payment.stays("2027-01-18", None, FINISHED).await?;
    }
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_save_after_an_undo_is_a_new_entry_for_the_bank_check(app: Application) -> laravel::Result<()> {
    let payment = Payment::made(By::Card, "2027-01-18", JANUARY).await?;
    payment.is_matched().await?;
    let mut entries = payment.corrected("2027-01-18", None).await?;
    let (books, check) = (&payment.books, payment.check.id);
    let (owner, back) = (books.owner, books.bank_line(entries[1]).await?);
    books
        .run(async |id| {
            let line = StatementLineInput {
                transaction_date: books.day,
                description: "Rice".into(),
                reference: None,
                amount: amount("1500"),
                external_id: None,
                bbox: None,
                page: None,
            };
            let line = ReconciliationService::add_statement_lines(id, check, vec![line]).await?[0].id;
            ReconciliationService::match_statement_line(id, owner, check, line, vec![back]).await?;
            Ok(())
        })
        .await?;

    entries.extend(books.save(3, vec![books.between(COSTS, BANK, "1500").await?]).await?);
    let side = payment.bank_side(&app, check, &entries).await?;
    assert_eq!(side, bank_side(&["old", "back", "new"], &["old", "back"], "-1500"));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_correction_by_a_card_tells_what_one_by_a_person_tells(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let mut amended = Vec::new();
    let mut posted = Vec::new();
    for by in [By::Person, By::Card] {
        let payment = Payment::made(by, "2027-01-18", JANUARY).await?;
        let entries = payment.corrected("2027-01-18", Some((RENT, "1800"))).await?;
        let [old, back, new] = entries[..] else {
            panic!("three entries: {entries:?}")
        };
        let told = [
            Told::posted(old),
            Told::posted(back),
            Told::posted(new),
            Told::amended(old, "JE-000001", back, Some(new)),
        ];
        assert_eq!(payment.books.told().await?, told, "{by:?}");
        posted.extend(entries);
        amended.push((payment.books.id, old, back, Some(new)));
    }
    assert_eq!(events_of(&events), (posted, amended));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn an_undo_tells_what_a_reversal_tells(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let mut amended = Vec::new();
    let mut posted = Vec::new();
    for by in [By::Person, By::Card] {
        let payment = Payment::made(by, "2027-01-18", JANUARY).await?;
        let entries = payment.corrected("2027-01-18", None).await?;
        let [old, back] = entries[..] else {
            panic!("two entries: {entries:?}")
        };
        let told = [
            Told::posted(old),
            Told::posted(back),
            Told::amended(old, "JE-000001", back, None),
        ];
        assert_eq!(payment.books.told().await?, told, "{by:?}");
        posted.extend(entries);
        amended.push((payment.books.id, old, back, None));
    }
    assert_eq!(events_of(&events), (posted, amended));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_fix_of_two_parts_tells_of_each_original(_app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    let parts = async |cost: &str, owner: &str| {
        laravel::Result::<Vec<Part>>::Ok(vec![
            books.paid("cost", cost, cost, None).await?,
            books.paid("owner", owner, owner, None).await?,
        ])
    };
    let old = books.save(1, parts("90", "300").await?).await?;
    let events = event::fake();
    let new = books.save(2, parts("95", "350").await?).await?;
    let amended = vec![
        (books.id, old[0], new[0], Some(new[1])),
        (books.id, old[1], new[2], Some(new[3])),
    ];
    assert_eq!(events_of(&events), (new, amended));
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn a_fix_that_fails_tells_nothing(_app: Application) -> laravel::Result<()> {
    let books = Carinderia::open("2027-01-18").await?;
    books.save(1, vec![books.paid("cost", "90", "90", None).await?]).await?;
    let told = books.told().await?;
    let events = event::fake();
    // The first part is corrected already when the second one fails.
    let good = books.paid("cost", "95", "95", None).await?;
    let unbalanced = books.paid("owner", "100", "99", None).await?;
    let refused = books.save(2, vec![good, unbalanced]).await.expect_err("100 against 99");
    assert!(refused.to_string().contains("unbalanced"), "{refused}");
    assert_eq!(books.told().await?, told);
    events.assert_nothing_dispatched();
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
