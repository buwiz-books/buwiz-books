//! Takes back in full what one receipt saved, and what still stands of it.

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use super::books::{self, PlannedLine, Record};
use super::cost_save::{self, StandingCost};
use super::cost_words::CostAccount;
use super::day_close::{self, StandingDay};
use super::day_fix::StandingFix;
use super::door::{Plan, Save, Work, Written, write_this_today};
use super::kinds::{Blanks, NeedsBlank};
use super::question_answer::{self, StandingAnswer};
use super::receipts::{self, Receipt};
use super::start_numbers::{self, StandingStart};
use super::{Action, TakenBack};
use crate::accounting::PeriodCloseService;

pub(crate) struct Undo {
    receipt_id: Uuid,
}

fn taken_back(receipt: &Receipt) -> laravel::Result<TakenBack> {
    Action::find(&receipt.action, receipt.action_version)
        .map(|action| action.listed().taken_back)
        .ok_or_else(|| laravel::Error::msg("The app does not know the action of this receipt."))
}

impl Work for Undo {
    type Plan = UndoPlan;

    fn read(blanks: &Blanks) -> Result<Self, Vec<NeedsBlank>> {
        Ok(Self {
            receipt_id: blanks.id("receipt").expect("a needed blank"),
        })
    }

    /// Decided: the key is the ID of the receipt, so that a second Undo from another phone is the same Undo. The price is
    /// that a program can not choose its key.
    fn own_key(&self) -> Option<String> {
        Some(self.receipt_id.to_string())
    }

    /// Takes the row of what was saved, and then the workspace row, so that the month stays open or closed. It never locks
    /// the receipt, because the app login may not change it.
    async fn hold(&self, workspace_id: Uuid) -> laravel::Result<()> {
        // Without a receipt the plan refuses, with the same words as for a look.
        let Some(receipt) = receipts::with_id(workspace_id, self.receipt_id).await? else {
            return Ok(());
        };
        match taken_back(&receipt)? {
            TakenBack::Cost => cost_save::hold_saved(workspace_id, &receipt).await?,
            TakenBack::Start => start_numbers::hold_saved(workspace_id, &receipt).await?,
            TakenBack::Day | TakenBack::Fix => day_close::hold_saved(workspace_id, &receipt).await?,
            TakenBack::Answer => {
                // A save holds the workspace row when it leaves a question, so this takes them in the same order.
                PeriodCloseService::lock_workspace_for_share(workspace_id).await?;
                question_answer::hold_saved(workspace_id, &receipt).await?;
            }
            TakenBack::Never(_) => {}
        }
        PeriodCloseService::lock_workspace_for_share(workspace_id).await
    }

    /// The key says already whether it is the same Undo.
    async fn same_again(&self, _workspace_id: Uuid) -> laravel::Result<Option<String>> {
        Ok(None)
    }

    fn books_on(&self) -> Option<Date> {
        None
    }

    async fn plan(self, workspace_id: Uuid) -> laravel::Result<UndoPlan> {
        let receipt = receipts::with_id(workspace_id, self.receipt_id)
            .await?
            .ok_or_else(|| laravel::Error::msg("This receipt is not in this business."))?;
        let standing = match taken_back(&receipt)? {
            TakenBack::Cost => Standing::Cost(StandingCost::of(workspace_id, &receipt).await?),
            TakenBack::Start => Standing::Start(StandingStart::of(workspace_id, &receipt).await?),
            TakenBack::Day => Standing::Day(StandingDay::of(workspace_id, &receipt).await?),
            TakenBack::Fix => Standing::Fix(Box::new(Box::pin(StandingFix::of(workspace_id, &receipt)).await?)),
            TakenBack::Answer => Standing::Answer(StandingAnswer::of(workspace_id, &receipt).await?),
            TakenBack::Never(why) => return Err(laravel::Error::msg(why)),
        };
        let mut lines = Vec::new();
        for record in standing.records() {
            let parts = match &standing {
                Standing::Cost(_) | Standing::Start(_) | Standing::Day(_) | Standing::Answer(_) => Vec::new(),
                Standing::Fix(_) => books::parts_before(workspace_id, &record, receipt.id).await?,
            };
            lines.extend(books::planned_lines(workspace_id, &record, parts).await?);
        }
        let lines = with_accounts(workspace_id, lines).await?;
        if let Standing::Fix(fix) = &standing {
            fix.assert_drawer_may_move(workspace_id, &lines).await?;
        }
        Ok(UndoPlan {
            receipt_id: receipt.id,
            closed_through: PeriodCloseService::closed_through(workspace_id).await?,
            standing,
            lines,
        })
    }
}

pub(super) async fn with_accounts(
    workspace_id: Uuid,
    lines: Vec<PlannedLine>,
) -> laravel::Result<Vec<(PlannedLine, CostAccount)>> {
    let mut with_accounts = Vec::new();
    for line in lines {
        let account_id = line.account_id;
        let account: CostAccount = db::query!(
            "SELECT id, account_number, name FROM accounts WHERE workspace_id = {workspace_id} AND id = {account_id}"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("The account of this entry is gone"))?;
        with_accounts.push((line, account));
    }
    Ok(with_accounts)
}

pub(super) fn shown_line((line, account): &(PlannedLine, CostAccount)) -> Value {
    let is_debit = line.amount > Decimal::from(0);
    json!({
        "account_id": account.id,
        "account_number": account.account_number,
        "account": account.name,
        "side": if is_debit { "debit" } else { "credit" },
        "amount": line.amount.abs().normalized(),
        "day": line.entry_date,
        "tax_day": line.tax_day,
    })
}

/// What a receipt saved and what still stands of it.
enum Standing {
    Cost(StandingCost),
    Start(StandingStart),
    Day(StandingDay),
    Fix(Box<StandingFix>),
    Answer(StandingAnswer),
}

impl Standing {
    fn records(&self) -> Vec<Record<'_>> {
        match self {
            Self::Cost(cost) => vec![cost.record()],
            Self::Start(start) => vec![start.record()],
            Self::Day(day) => day.records(),
            Self::Fix(fix) => fix.records(),
            // It has no entry.
            Self::Answer(_) => Vec::new(),
        }
    }

    fn what_day_and_currency(&self) -> (&str, Date, &str) {
        match self {
            Self::Cost(cost) => (&cost.what, cost.day, &cost.currency),
            Self::Start(start) => (&start.what, start.first_day, &start.currency),
            Self::Day(day) => (&day.what, day.day, &day.currency),
            Self::Fix(fix) => fix.what_day_and_currency(),
            Self::Answer(answer) => (&answer.their_words, answer.starts_on, &answer.currency),
        }
    }
}

pub(crate) struct UndoPlan {
    receipt_id: Uuid,
    closed_through: Option<Date>,
    standing: Standing,
    lines: Vec<(PlannedLine, CostAccount)>,
}

impl Plan for UndoPlan {
    fn shown(&self) -> Value {
        let lines: Vec<Value> = self.lines.iter().map(shown_line).collect();
        let (what, day, currency) = self.standing.what_day_and_currency();
        json!({
            "what": what,
            "day": day,
            "currency": currency,
            "lines": lines,
        })
    }

    /// Decided: an Undo of a cost in a closed month is asked and not refused, because it repairs a mistake and the closed
    /// month stays as it is. The price is that the month of today shows the opposite. An old debt that an open day wrote
    /// into a closed month is asked about in the same way.
    fn closed_month(&self) -> Option<String> {
        let closed = self.closed_through?;
        let (moved, _) = self.lines.iter().find(|(line, _)| line.entry_date != line.own_date)?;
        Some(write_this_today(closed, moved.entry_date, moved.tax_day))
    }

    async fn write(self, save: &Save) -> laravel::Result<Written> {
        match self.standing {
            Standing::Cost(cost) => cost.take_back(save, self.receipt_id).await,
            Standing::Start(start) => start.take_back(save, self.receipt_id).await,
            Standing::Day(day) => day.take_back(save, self.receipt_id).await,
            Standing::Fix(fix) => Box::pin(fix.take_back(save, self.receipt_id)).await,
            Standing::Answer(answer) => answer.take_back(save, self.receipt_id).await,
        }
    }
}
