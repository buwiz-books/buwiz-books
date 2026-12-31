#![allow(dead_code)]

use app::accounting::{CategoryActivityService, FormsPayload, LedgerReadService, ReportService, TaxExportService};
use app::models::WorkspaceRole;
use app::tenancy::with_workspace_context;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde_json::{Map, Value, json};

/// All reports from `from` to `to`, each as one value. An amount is written without the zeros at its end, and a row whose
/// amounts are all 0 is no row.
#[derive(Debug, Clone, PartialEq)]
pub struct ReportSnapshot {
    pub profit_and_loss: Value,
    pub balance_sheet: Value,
    pub trial_balance: Value,
    pub general_ledger: Value,
    pub cash_flow: Value,
    pub dashboard: Value,
    /// The pages of the account for costs.
    pub category_pages: Value,
    pub largest_cost: Value,
    /// The sums that the assistant reads.
    pub assistant_sums: Value,
    pub tax_summary: Value,
    pub forms: Value,
}

/// What a list of entries adds to a report. An Undo leaves both entries to be seen, so these grow, and `ends` leaves them
/// out. Everything else in a report is a sum.
const MOVEMENTS: [&str; 13] = [
    "lines",
    "recent_transactions",
    "transactions",
    "journals",
    "count",
    "transaction_count",
    "total_debit",
    "total_credit",
    "total_debits",
    "total_credits",
    "debit",
    "credit",
    "remainder_count",
];

/// The amounts of a row. A row that has one of them, and only zeros, is no row.
const AMOUNTS: [&str; 10] = [
    "amount",
    "net_debit",
    "net_credit",
    "opening_balance",
    "closing_balance",
    "gross_amount",
    "net_tax_amount",
    "period_delta",
    "value",
    "balance",
];

impl ReportSnapshot {
    pub async fn read(workspace_id: Uuid, user_id: i64, from: &str, to: &str) -> laravel::Result<Self> {
        let (from, to): (Date, Date) = (from.parse()?, to.parse()?);
        let ws = workspace_id;
        with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, async move |_| {
            let accounts = app::accounting::AccountService::list(ws).await?;
            let number = |number: &str| {
                let account = accounts.iter().find(|account| account.account_number == number);
                account.expect("a preset account").id
            };
            let (bank, costs) = (number("10200"), number("60100"));

            let summary = CategoryActivityService::summary(ws, costs, from, to, true).await?;
            let transactions = CategoryActivityService::transactions(ws, costs, from, to, true).await?;
            let children = CategoryActivityService::child_stats(ws, costs, from, to).await?;
            let mut months = CategoryActivityService::child_time_series(ws, costs, from, to).await?;
            // A part without an amount in any month is no row either.
            months.retain(|_, points| points.iter().any(|point| !amount(&json!(point.value)).is_zero()));

            let largest = LedgerReadService::largest_expense(ws, from, to, 5).await?;
            let largest_entry = LedgerReadService::largest_journal(ws, from, to, 5).await?;
            let (with_refs, ..) = ReportService::profit_and_loss_with_refs(ws, from, to, 5).await?;
            let by_account = LedgerReadService::breakdown_profit_and_loss(ws, from, to, 5, 5).await?;
            let of_costs = LedgerReadService::breakdown_category(ws, costs, from, to, true, 5, 5).await?;
            let activity = LedgerReadService::activity(ws, bank, from, to, "posted", 5).await?;
            let ((now, ..), (before, ..)) =
                LedgerReadService::compare_profit_and_loss(ws, from, to, "2026-12-01".parse()?, "2026-12-31".parse()?, 5, 5)
                    .await?;

            let tax = TaxExportService::tax_summary(ws, from, to).await?;
            let forms = FormsPayload::from_summary(&tax);
            Ok(Self {
                profit_and_loss: tidy(json!(ReportService::profit_and_loss(ws, from, to).await?)),
                balance_sheet: tidy(json!(ReportService::balance_sheet(ws, to).await?)),
                trial_balance: tidy(json!(ReportService::trial_balance(ws, None, to).await?)),
                general_ledger: tidy(json!(ReportService::general_ledger(ws, None, from, to).await?)),
                cash_flow: tidy(json!(ReportService::cash_flow(ws, from, to).await?)),
                dashboard: tidy(json!(ReportService::dashboard_summary(ws, to).await?)),
                category_pages: tidy(json!({
                    "summary": summary,
                    "transactions": transactions,
                    "children": children,
                    "months": months,
                })),
                largest_cost: tidy(json!({ "amount": largest.amount, "entries": largest.entries })),
                assistant_sums: tidy(json!({
                    "profit_and_loss": with_refs,
                    "by_account": { "total": by_account.total, "rows": by_account.contributors, "remainder": by_account.remainder },
                    "of_costs": { "total": of_costs.total, "remainder": of_costs.remainder },
                    "bank": { "net": activity.net, "opening": activity.opening, "closing": activity.closing },
                    "net_income": now.net_income,
                    "expenses": now.expenses,
                    "net_income_of_december": before.net_income,
                    "largest_entry": { "amount": largest_entry.amount, "entries": largest_entry.entries },
                })),
                tax_summary: tidy(json!(tax)),
                forms: tidy(match forms {
                    Ok(payload) => json!(payload),
                    Err(problems) => json!({ "problems": problems }),
                }),
            })
        })
        .await
    }
}

/// The report without what a list of entries adds to it.
pub fn ends(report: &Value) -> Value {
    let without = match report {
        Value::Object(fields) => {
            let sums = fields.iter().filter(|(name, _)| !MOVEMENTS.contains(&name.as_str()));
            Value::Object(sums.map(|(name, value)| (name.clone(), ends(value))).collect())
        }
        Value::Array(rows) => Value::Array(rows.iter().map(ends).collect()),
        other => other.clone(),
    };
    tidy(without)
}

/// The row with this account number.
pub fn row<'a>(rows: &'a Value, account_number: &str) -> &'a Value {
    let mut rows = rows.as_array().expect("rows").iter();
    rows.find(|row| row["account_number"] == account_number)
        .unwrap_or(&Value::Null)
}

pub fn amount(value: &Value) -> Decimal {
    value.as_str().expect("an amount").parse().expect("an amount")
}

fn tidy(value: Value) -> Value {
    match value {
        Value::Object(fields) => {
            let kept: Map<String, Value> = fields
                .into_iter()
                .map(|(name, value)| (name, tidy(value)))
                .filter(|(_, value)| !is_zero_row(value))
                .collect();
            Value::Object(kept)
        }
        Value::Array(rows) => Value::Array(rows.into_iter().map(tidy).filter(|row| !is_zero_row(row)).collect()),
        // An account number has no point, so it stays as it is.
        Value::String(text) if text.contains('.') => match text.parse::<Decimal>() {
            Ok(amount) => Value::String(amount.normalized().to_string()),
            Err(_) => Value::String(text),
        },
        other => other,
    }
}

fn is_zero_row(value: &Value) -> bool {
    let Value::Object(fields) = value else { return false };
    let is_empty_section = fields.get("lines").and_then(Value::as_array).is_none_or(Vec::is_empty);
    let mut amounts = AMOUNTS
        .iter()
        .chain(["total_debit", "total_credit"].iter())
        .filter_map(|name| fields.get(*name))
        .peekable();
    is_empty_section
        && amounts.peek().is_some()
        && amounts.all(|amount| {
            let text = amount.as_str().map_or_else(|| amount.to_string(), str::to_string);
            text.parse::<Decimal>().is_ok_and(|amount| amount.is_zero())
        })
}
