//! Every report before a cost, with it, and after its Undo. The Carinderia sold 397,100 on December 20, 2026, and paid a
//! rent of 15,000 from the bank.

use app::accounting::{CreateJournalInput, JournalLineInput, JournalService, TransactionKind};
use app::models::WorkspaceRole;
use app::tenancy::with_workspace_context;
use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use report_snapshot::{ReportSnapshot, amount, ends, row};
use serde_json::{Value, json};
use shop::{Business, with};

#[path = "support/report_snapshot.rs"]
mod report_snapshot;
#[path = "support/shop.rs"]
mod shop;
#[path = "support/undo.rs"]
mod undo;

const DECEMBER: [&str; 2] = ["2026-12-01", "2026-12-31"];
const LAST_QUARTER: [&str; 2] = ["2026-10-01", "2026-12-31"];
const JANUARY: [&str; 2] = ["2027-01-01", "2027-01-31"];

fn pesos(amount: i64) -> Decimal {
    Decimal::from(amount)
}

struct Carinderia {
    jen: Business,
    shop_id: Uuid,
}

impl Carinderia {
    /// 397,100 in the bank from the sales of December 20, 2026.
    async fn open(app: &Application) -> laravel::Result<Self> {
        let (jen, shop_id) = Business::with_shop(app, "carinderia").await?;
        let (id, owner) = (jen.id, jen.owner.id as i64);
        db::query!("UPDATE workspaces SET tax_id = '123-456-789-00000', country_code = 'PH' WHERE id = {id}")
            .update()
            .await?;
        // The rent is one of the operating expenses, so the page of those shows it as a part.
        db::query!(
            "UPDATE accounts SET parent_id = (SELECT id FROM accounts WHERE workspace_id = {id} AND account_number = '60100')
             WHERE workspace_id = {id} AND name = 'Rent Expense'"
        )
        .update()
        .await?;
        let mut lines = Vec::new();
        for (number, debit, credit) in [("10200", 397_100, 0), ("40100", 0, 397_100)] {
            let account = db::query!("SELECT id FROM accounts WHERE workspace_id = {id} AND account_number = {number}")
                .scalar::<Uuid>()
                .await?;
            lines.push(JournalLineInput {
                account_id: account.expect("an account"),
                description: None,
                debit: pesos(debit),
                credit: pesos(credit),
                party_id: None,
                tax_code_id: None,
                dimension_id: None,
            });
        }
        let sales = CreateJournalInput {
            entry_date: "2026-12-20".parse::<Date>()?,
            transaction_type: TransactionKind::Journal,
            description: "Sales".into(),
            reference: None,
            currency_code: "PHP".into(),
            exchange_rate: None,
            party_id: None,
            idempotency_key: None,
            lines,
        };
        with_workspace_context(id, Some(owner), WorkspaceRole::Owner, async move |_| {
            JournalService::create_journal(id, "PHP", owner, sales, true).await
        })
        .await?;
        Ok(Self { jen, shop_id })
    }

    /// Pays the rent from the bank, and gives its receipt.
    async fn pay_rent(&self, day: &str) -> laravel::Result<String> {
        let from_the_bank = json!({
            "day": day, "what": "Rent", "amount": "15,000", "paid_from": self.jen.place("10200").await?,
        });
        let rent = with(self.jen.ice(self.shop_id).await?, from_the_bank);
        Ok(self.jen.cost("rent-key-1", rent).await)
    }

    async fn reports(&self, [from, to]: [&str; 2]) -> laravel::Result<ReportSnapshot> {
        ReportSnapshot::read(self.jen.id, self.jen.owner.id as i64, from, to).await
    }
}

/// The reports of one period: before the rent of January 5, with it, and after its Undo.
async fn before_with_and_after(app: &Application, period: [&str; 2]) -> laravel::Result<[ReportSnapshot; 3]> {
    let carinderia = Carinderia::open(app).await?;
    let before = carinderia.reports(period).await?;
    let rent = carinderia.pay_rent("2027-01-05").await?;
    let with_it = carinderia.reports(period).await?;
    let undone = carinderia.jen.undo(&rent, json!({})).await?;
    assert_eq!(undone["answer"], "done", "{undone}");
    Ok([before, with_it, carinderia.reports(period).await?])
}

#[laravel::test]
async fn profit_and_loss_is_the_same_after_undo(app: Application) -> laravel::Result<()> {
    let reports = before_with_and_after(&app, JANUARY).await?;
    let costs = reports
        .each_ref()
        .map(|report| amount(&report.profit_and_loss["total_expenses"]));
    assert_eq!(costs, [pesos(0), pesos(15_000), pesos(0)]);
    assert_eq!(reports[2].profit_and_loss, reports[0].profit_and_loss);
    Ok(())
}

#[laravel::test]
async fn balance_sheet_is_the_same_after_undo(app: Application) -> laravel::Result<()> {
    let reports = before_with_and_after(&app, JANUARY).await?;
    let assets = reports
        .each_ref()
        .map(|report| amount(&report.balance_sheet["total_assets"]));
    assert_eq!(assets, [pesos(397_100), pesos(382_100), pesos(397_100)]);
    assert_eq!(reports[2].balance_sheet, reports[0].balance_sheet);
    Ok(())
}

#[laravel::test]
async fn trial_balance_ends_the_same_after_undo(app: Application) -> laravel::Result<()> {
    let reports = before_with_and_after(&app, JANUARY).await?;
    let bank = reports
        .each_ref()
        .map(|report| row(&report.trial_balance["rows"], "10200"));
    let ended = bank.map(|bank| amount(&bank["net_debit"]));
    assert_eq!(ended, [pesos(397_100), pesos(382_100), pesos(397_100)]);
    assert_eq!(ends(&reports[2].trial_balance), ends(&reports[0].trial_balance));

    // Both entries stay, so what moved grows: all debits, and those of all accounts with it.
    let moved = reports
        .each_ref()
        .map(|report| amount(&report.trial_balance["total_debits"]));
    assert_eq!(moved, [pesos(397_100), pesos(412_100), pesos(427_100)]);
    Ok(())
}

#[laravel::test]
async fn general_ledger_ends_the_same_after_undo(app: Application) -> laravel::Result<()> {
    // From the first sale on, so that the bank has all its lines.
    let reports = before_with_and_after(&app, ["2026-12-01", "2027-01-31"]).await?;
    let bank = reports
        .each_ref()
        .map(|report| row(&report.general_ledger["accounts"], "10200"));
    let lines = bank.map(|bank| bank["lines"].as_array().expect("lines").len());
    assert_eq!(lines, [1, 2, 3]);
    let ended = bank.map(|bank| amount(&bank["closing_balance"]));
    assert_eq!(ended, [pesos(397_100), pesos(382_100), pesos(397_100)]);
    assert_eq!(bank[2]["lines"][0], bank[0]["lines"][0]);
    assert_eq!(ends(&reports[2].general_ledger), ends(&reports[0].general_ledger));
    Ok(())
}

#[laravel::test]
async fn cash_flow_is_the_same_after_undo(app: Application) -> laravel::Result<()> {
    let reports = before_with_and_after(&app, JANUARY).await?;
    let cash = reports
        .each_ref()
        .map(|report| amount(&report.cash_flow["ending_cash"]));
    assert_eq!(cash, [pesos(397_100), pesos(382_100), pesos(397_100)]);
    assert_eq!(reports[2].cash_flow, reports[0].cash_flow);
    Ok(())
}

#[laravel::test]
async fn dashboard_is_the_same_after_undo(app: Application) -> laravel::Result<()> {
    let reports = before_with_and_after(&app, JANUARY).await?;
    let cash = reports
        .each_ref()
        .map(|report| amount(&report.dashboard["cash_on_hand"]));
    assert_eq!(cash, [pesos(397_100), pesos(382_100), pesos(397_100)]);
    assert_eq!(ends(&reports[2].dashboard), ends(&reports[0].dashboard));
    let entries = reports.each_ref().map(|report| {
        report.dashboard["recent_transactions"]
            .as_array()
            .expect("entries")
            .len()
    });
    assert_eq!(entries, [1, 2, 3]);
    Ok(())
}

#[laravel::test]
async fn category_pages_are_the_same_after_undo(app: Application) -> laravel::Result<()> {
    let reports = before_with_and_after(&app, JANUARY).await?;
    let total = reports
        .each_ref()
        .map(|report| amount(&report.category_pages["summary"]["total_amount"]));
    assert_eq!(total, [pesos(0), pesos(15_000), pesos(0)]);
    assert_eq!(ends(&reports[2].category_pages), ends(&reports[0].category_pages));
    let entries = reports
        .each_ref()
        .map(|report| report.category_pages["transactions"].as_array().expect("entries").len());
    assert_eq!(entries, [0, 1, 2]);
    Ok(())
}

#[laravel::test]
async fn the_largest_cost_and_the_assistant_sums_are_the_same_after_undo(app: Application) -> laravel::Result<()> {
    let reports = before_with_and_after(&app, JANUARY).await?;
    let largest = reports.each_ref().map(|report| amount(&report.largest_cost["amount"]));
    assert_eq!(largest, [pesos(0), pesos(15_000), pesos(0)]);
    assert_eq!(reports[2].largest_cost, reports[0].largest_cost);
    let earned = reports
        .each_ref()
        .map(|report| amount(&report.assistant_sums["net_income"]));
    assert_eq!(earned, [pesos(0), pesos(-15_000), pesos(0)]);
    assert_eq!(ends(&reports[2].assistant_sums), ends(&reports[0].assistant_sums));
    Ok(())
}

#[laravel::test]
async fn tax_summary_and_forms_are_the_same_after_undo(app: Application) -> laravel::Result<()> {
    let carinderia = Carinderia::open(&app).await?;
    let quarters = [LAST_QUARTER, ["2027-01-01", "2027-03-31"]];
    let mut before = Vec::new();
    for quarter in quarters {
        before.push(carinderia.reports(quarter).await?);
    }
    assert_eq!(base(&before[0]), pesos(397_100));
    assert_eq!(
        before[0].forms["income_sources"].as_array().map(Vec::len),
        Some(1),
        "{}",
        before[0].forms
    );

    let rent = carinderia.pay_rent("2027-01-05").await?;
    assert_eq!(base(&carinderia.reports(LAST_QUARTER).await?), pesos(397_100));
    assert_eq!(carinderia.jen.undo(&rent, json!({})).await?["answer"], "done");
    for (quarter, before) in quarters.into_iter().zip(before) {
        let after = carinderia.reports(quarter).await?;
        assert_eq!(after.tax_summary, before.tax_summary);
        assert_eq!(after.forms, before.forms);
    }
    Ok(())
}

/// What the tax is counted on.
fn base(report: &ReportSnapshot) -> Decimal {
    let sources = report.tax_summary["income_sources"].as_array().expect("sources");
    sources
        .iter()
        .map(|source: &Value| amount(&source["gross_amount"]))
        .fold(pesos(0), |sum, one| sum + one)
}

#[laravel::test]
async fn a_closed_month_stays_as_it_is(app: Application) -> laravel::Result<()> {
    let carinderia = Carinderia::open(&app).await?;
    let jen = &carinderia.jen;
    jen.today_is("2027-01-18")?;
    let rent = carinderia.pay_rent("2026-12-05").await?;
    jen.closed_until("2026-12-31").await?;
    let december = carinderia.reports(DECEMBER).await?;
    let quarter = carinderia.reports(LAST_QUARTER).await?;

    let asked = jen.undo(&rent, json!({})).await?;
    assert_eq!(asked["question"], "closed_month", "{asked}");
    let undone = jen.undo(&rent, json!({ "write_today": true })).await?;
    assert_eq!(undone["answer"], "done", "{undone}");

    assert_eq!(amount(&december.profit_and_loss["total_expenses"]), pesos(15_000));
    let after = carinderia.reports(DECEMBER).await?;
    // The page of today lists the last entries of all months, so only its sums belong to December.
    assert_eq!(ends(&after.dashboard), ends(&december.dashboard));
    let same_page = |report: ReportSnapshot| ReportSnapshot {
        dashboard: Value::Null,
        ..report
    };
    assert_eq!(same_page(after), same_page(december));
    let after = carinderia.reports(LAST_QUARTER).await?;
    assert_eq!((after.tax_summary, after.forms), (quarter.tax_summary, quarter.forms));

    let january = carinderia.reports(JANUARY).await?;
    assert_eq!(amount(&january.profit_and_loss["total_expenses"]), pesos(-15_000));
    assert_eq!(amount(&january.balance_sheet["total_assets"]), pesos(397_100));
    let id = jen.id;
    let days: Option<(Date, Date)> = db::query!(
        "SELECT entry_date, tax_day FROM journal_headers WHERE workspace_id = {id} AND reverses_journal_id IS NOT NULL"
    )
    .select_one_as()
    .await?;
    assert_eq!(days, Some(("2027-01-18".parse()?, "2026-12-05".parse()?)));
    Ok(())
}
