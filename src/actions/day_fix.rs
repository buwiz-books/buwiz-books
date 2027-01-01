//! "Fix the day": changes something in a saved day, and runs the whole evening again.

use std::collections::{BTreeMap, BTreeSet};

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::time::civil::Date;
use serde::Deserialize;
use serde_json::{Value, json};

use super::books::{self, Part, PlannedLine, Record};
use super::cost_save;
use super::cost_words::{CostAccount, account_for};
use super::day_close::{
    Again, DayClose, DayPlan, DayRow, DebtDay, DebtLine, MoneyInLine, NAME_THE_PERSON, NotPaidLine, PaidLine, WhyIn,
    as_it_was, day_record, debt_record, saved_again, words_of,
};
use super::day_show::{DayNumbers, EarlierCost, SavedDebt, SavedEvening, own_drawer, stays_in};
use super::door::{Answer, Answers, Plan, Save, Work, Written, write_this_today};
use super::evening::{self, People, Without, assert_nobody_paid_too_much, saved_record, version_that_counts};
use super::kinds::{Blanks, NeedsBlank, Who, name_key};
use super::receipts::Receipt;
use super::start_numbers::{InPlace, assert_fits_the_first_day};
use super::undo::{shown_line, with_accounts};
use crate::accounting::PeriodCloseService;

pub(crate) struct DayFix {
    shop_id: Uuid,
    day: Date,
    drawer_now: Option<Decimal>,
    /// A sale for the drawer after the count that the total does not have yet.
    sale_after: Option<Decimal>,
    paid_out: Vec<FixedLine>,
    wallet_in: Vec<(Uuid, Decimal)>,
    not_paid: Vec<FixedLine>,
    old_debts_paid: Vec<FixedLine>,
    i_took: Option<Decimal>,
    money_in_no_sale: Vec<FixedLine>,
    said_total: Option<Decimal>,
    stays_for_tomorrow: Option<Decimal>,
    gap_answer: Option<String>,
    owed_before: BTreeMap<String, bool>,
}

/// What a fix says about one line. Without `line` it is a new one.
struct FixedLine {
    line: Option<Uuid>,
    what: Option<String>,
    amount: Option<Decimal>,
    who: Option<Who>,
    place: Option<Uuid>,
    why: Option<String>,
}

impl FixedLine {
    fn is_out(&self) -> bool {
        self.amount.as_ref().is_some_and(Decimal::is_zero)
    }
}

/// The lists of lines, each with its blank for the place and the blanks that a new line needs.
const LISTS: [(&str, &str, &[&str]); 4] = [
    ("paid_out", "from", &["what", "amount"]),
    ("not_paid", "place", &["person", "amount"]),
    ("old_debts_paid", "place", &["person", "amount"]),
    ("money_in_no_sale", "place", &["why", "amount"]),
];

fn fixed_lines(blanks: &Blanks, name: &str, place: &str) -> Vec<FixedLine> {
    let lines = blanks.lines(name).iter().map(|line| FixedLine {
        line: line.id("line"),
        what: line.words("what"),
        amount: line.money("amount"),
        who: line.who("person"),
        place: line.id(place),
        why: line.words("why"),
    });
    lines.collect()
}

fn wrong_line(name: &'static str, lines: &[FixedLine], needed: &[&str]) -> Option<NeedsBlank> {
    let mut seen = BTreeSet::new();
    for line in lines {
        let why = match line.line {
            Some(id) => (!seen.insert(id)).then_some("Write each line once."),
            None if line.is_out() => Some("Write an amount above zero, or leave the line out."),
            None => {
                let is_missing = |blank: &str| match blank {
                    "what" => line.what.is_none(),
                    "person" => line.who.is_none(),
                    "why" => line.why.is_none(),
                    _ => line.amount.is_none(),
                };
                needed
                    .iter()
                    .any(|blank| is_missing(blank))
                    .then_some("A new line needs all its blanks.")
            }
        };
        if let Some(why) = why {
            return Some(NeedsBlank::new(name, why));
        }
    }
    None
}

impl Work for DayFix {
    type Plan = FixPlan;

    fn read(blanks: &Blanks) -> Result<Self, Vec<NeedsBlank>> {
        let mut needs = Vec::new();
        let [paid_out, not_paid, old_debts_paid, money_in_no_sale] = LISTS.map(|(name, place, needed)| {
            let lines = fixed_lines(blanks, name, place);
            needs.extend(wrong_line(name, &lines, needed));
            lines
        });
        let wallet_in: Vec<(Uuid, Decimal)> = blanks
            .lines("wallet_in")
            .iter()
            .map(|line| {
                let amount = line.money("amount").expect("a needed blank");
                (line.id("place").expect("a needed blank"), amount)
            })
            .collect();
        if wallet_in
            .iter()
            .map(|(place_id, _)| place_id)
            .collect::<BTreeSet<_>>()
            .len()
            < wallet_in.len()
        {
            needs.push(NeedsBlank::new("wallet_in", "Write each place once."));
        }
        let (sale_after, is_inside) = (blanks.money("sale_after"), blanks.yes("is_inside"));
        let has_new_numbers = ["drawer_now", "stays_for_tomorrow", "said_total"]
            .iter()
            .any(|name| blanks.money(name).is_some());
        if sale_after.is_some() && is_inside.is_none() {
            needs.push(NeedsBlank::new("is_inside", "Is this sale in the total already?"));
        }
        if sale_after.is_some() && has_new_numbers {
            needs.push(NeedsBlank::new(
                "sale_after",
                "Write the sale or the new numbers, not both.",
            ));
        }
        if !needs.is_empty() {
            return Err(needs);
        }
        Ok(Self {
            shop_id: blanks.id("shop").expect("a needed blank"),
            day: blanks.day("day").expect("a needed blank"),
            drawer_now: blanks.money("drawer_now"),
            sale_after: sale_after.filter(|_| is_inside == Some(false)),
            paid_out,
            wallet_in,
            not_paid,
            old_debts_paid,
            i_took: blanks.money("i_took"),
            money_in_no_sale,
            said_total: blanks.money("said_total"),
            stays_for_tomorrow: blanks.money("stays_for_tomorrow"),
            gap_answer: None,
            owed_before: BTreeMap::new(),
        })
    }

    fn hear(&mut self, answers: &Answers) {
        self.gap_answer.clone_from(&answers.gap);
        self.owed_before.clone_from(&answers.owed_before);
    }

    fn own_key(&self) -> Option<String> {
        None
    }

    /// The same order as a closing. An Undo of the day, or of a fix, waits at the row of the day.
    async fn hold(&self, workspace_id: Uuid) -> laravel::Result<()> {
        let (shop_id, day) = (self.shop_id, self.day);
        evening::hold_day(workspace_id, shop_id, day).await?;
        evening::hold_shop(workspace_id, shop_id).await?;
        let of_the_day: Vec<Uuid> = db::query!(
            "SELECT place_id FROM money_lines
             WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND day = {day} AND state = 'counted'
             UNION
             SELECT box_place_id FROM shops
             WHERE workspace_id = {workspace_id} AND id = {shop_id} AND box_place_id IS NOT NULL"
        )
        .select_as()
        .await?;
        let lines = [
            &self.paid_out,
            &self.not_paid,
            &self.old_debts_paid,
            &self.money_in_no_sale,
        ];
        let named = lines.into_iter().flatten().filter_map(|line| line.place);
        let named = named.chain(self.wallet_in.iter().map(|(place_id, _)| *place_id));
        let drawer = own_drawer(workspace_id, shop_id).await?;
        evening::hold_books(workspace_id, of_the_day.into_iter().chain(named).chain(drawer)).await
    }

    async fn still_open(&self, workspace_id: Uuid) -> laravel::Result<()> {
        match evening::saved_day(workspace_id, self.shop_id, self.day).await? {
            Some(_) => Ok(()),
            None => Err(laravel::Error::msg(
                "This day is not saved yet, so there is nothing to fix.",
            )),
        }
    }

    /// Only a new line can be the same cost again.
    async fn same_again(&self, workspace_id: Uuid) -> laravel::Result<Option<String>> {
        let new_lines = self.paid_out.iter().filter(|line| line.line.is_none());
        let new_lines = new_lines.filter_map(|line| line.what.clone().zip(line.amount.clone()));
        saved_again(workspace_id, self.shop_id, self.day, new_lines.collect()).await
    }

    /// The plan asks about closed books, because a fix can also leave everything in the books as it is.
    fn books_on(&self) -> Option<Date> {
        None
    }

    async fn plan(self, workspace_id: Uuid) -> laravel::Result<FixPlan> {
        let row = evening::saved_day(workspace_id, self.shop_id, self.day)
            .await?
            .ok_or_else(|| laravel::Error::msg("The row of this day is gone"))?;
        let saved = SavedEvening::of(workspace_id, row).await?;
        let mut people = People::of(workspace_id).await?;
        people.know(&saved.people_of_the_day());
        let Fixed { told, earlier, changes } = self.applied_to(workspace_id, &saved, &mut people).await?;
        told.assert_nobody_is_in_both_lists(&mut people)?;
        let again = Again {
            saved: &saved,
            earlier: &earlier,
        };
        let evening = told.plan_evening(workspace_id, people, Some(again)).await?;

        let (was, will_be) = (saved.numbers(), evening.numbers(&earlier)?);
        if was == will_be {
            return Err(Answer::Refused {
                why: "Nothing is different. The day stays as it is saved.".into(),
                receipt: Some(saved.receipt),
                fix_day: None,
            }
            .into());
        }
        assert_drawer_may_move(workspace_id, self.shop_id, self.day, saved.stays(), evening.stays()).await?;

        let removed_debts: Vec<SavedDebt> = saved
            .debts
            .iter()
            .filter(|debt| evening.kept_debts.iter().all(|kept| kept.id != debt.id))
            .cloned()
            .collect();
        let mut moves = evening.debt_moves();
        let kept = evening.kept_debts.iter();
        moves.extend(kept.map(|debt| (debt.person_id, debt.day, debt.amount.clone())));
        let mut owing: BTreeSet<Uuid> = moves.iter().map(|(person_id, ..)| *person_id).collect();
        owing.extend(saved.owing());
        assert_nobody_paid_too_much(workspace_id, &owing, Without::Day(saved.row.id), &moves).await?;

        let drawer_account_id = match saved.shop.drawer_place_id {
            Some(drawer_id) => Some(evening::place_as_saved(workspace_id, drawer_id).await?.account_id),
            None => None,
        };
        let mut plan = FixPlan {
            closed_through: PeriodCloseService::closed_through(workspace_id).await?,
            saved,
            evening,
            was,
            will_be,
            changes,
            removed_debts,
            drawer_account_id,
            lines: Vec::new(),
        };
        plan.lines = plan.planned_lines(workspace_id).await?;
        Ok(plan)
    }
}

/// A saved evening with the changes of a fix.
struct Fixed {
    told: DayClose,
    earlier: Vec<EarlierCost>,
    changes: Vec<ChangedCost>,
}

/// A cost with a receipt of its own, and what the fix makes of it. Nothing when the fix takes it out.
struct ChangedCost {
    old: EarlierCost,
    new: Option<EarlierCost>,
}

fn line_is_gone() -> laravel::Error {
    laravel::Error::msg("This line is not in the saved day any more. Look at the day again.")
}

/// Changes the lines that are named, takes out the ones with 0, and adds the new ones.
fn fix_list<T>(
    saved: &mut Vec<T>,
    fixes: &[FixedLine],
    id: impl Fn(&T) -> Option<Uuid>,
    change: impl Fn(&mut T, &FixedLine) -> laravel::Result<()>,
    new: impl Fn(&FixedLine) -> laravel::Result<T>,
) -> laravel::Result<()> {
    for fix in fixes {
        let Some(line) = fix.line else {
            saved.push(new(fix)?);
            continue;
        };
        let position = saved
            .iter()
            .position(|saved| id(saved) == Some(line))
            .ok_or_else(line_is_gone)?;
        if fix.is_out() {
            saved.remove(position);
        } else {
            change(&mut saved[position], fix)?;
        }
    }
    Ok(())
}

fn change<T: Clone>(saved: &mut T, new: Option<&T>) {
    if let Some(new) = new {
        saved.clone_from(new);
    }
}

impl DayFix {
    async fn applied_to(
        &self,
        workspace_id: Uuid,
        saved: &SavedEvening,
        people: &mut People,
    ) -> laravel::Result<Fixed> {
        let amount = |fix: &FixedLine| fix.amount.clone().expect("a needed blank");
        let person = |fix: &FixedLine| fix.who.clone().expect("a needed blank");
        let mut told = saved.told.clone();

        let is_earlier = |fix: &&FixedLine| saved.earlier.iter().any(|cost| Some(cost.id) == fix.line);
        let (of_earlier, of_the_closing): (Vec<&FixedLine>, Vec<&FixedLine>) =
            self.paid_out.iter().partition(is_earlier);
        for fix in of_the_closing {
            fix_list(
                &mut told.paid_out,
                std::slice::from_ref(fix),
                |line| line.line,
                |line, fix| {
                    if fix
                        .what
                        .as_ref()
                        .is_some_and(|what| name_key(what) != name_key(&line.what))
                    {
                        line.account = None;
                    }
                    change(&mut line.what, fix.what.as_ref());
                    change(&mut line.amount, fix.amount.as_ref());
                    change(&mut line.person, fix.who.clone().map(Some).as_ref());
                    change(&mut line.from, fix.place.map(Some).as_ref());
                    Ok(())
                },
                |fix| {
                    Ok(PaidLine {
                        line: None,
                        what: fix.what.clone().expect("a needed blank"),
                        amount: amount(fix),
                        person: fix.who.clone(),
                        from: fix.place,
                        account: None,
                    })
                },
            )?;
        }
        fix_list(
            &mut told.not_paid,
            &self.not_paid,
            |line| line.line,
            |line, fix| {
                change(&mut line.person, fix.who.as_ref());
                change(&mut line.amount, fix.amount.as_ref());
                Ok(())
            },
            |fix| {
                Ok(NotPaidLine {
                    line: None,
                    person: person(fix),
                    amount: amount(fix),
                    account: None,
                })
            },
        )?;
        fix_list(
            &mut told.old_debts_paid,
            &self.old_debts_paid,
            |line| line.line,
            |line, fix| {
                change(&mut line.person, fix.who.as_ref());
                change(&mut line.amount, fix.amount.as_ref());
                change(&mut line.place, fix.place.map(Some).as_ref());
                Ok(())
            },
            |fix| {
                Ok(DebtLine {
                    line: None,
                    person: person(fix),
                    amount: amount(fix),
                    place: fix.place,
                    account: None,
                })
            },
        )?;
        let why_in = |why: &str, person| {
            WhyIn::of(why, person).ok_or_else(|| Answer::needs("money_in_no_sale", NAME_THE_PERSON))
        };
        fix_list(
            &mut told.money_in_no_sale,
            &self.money_in_no_sale,
            |line| line.line,
            |line, fix| {
                let why = fix.why.as_deref().unwrap_or(line.why.as_str());
                if why != line.why.as_str() {
                    line.account = None;
                }
                // Money of the owner has no person, so the one of the old line goes.
                let old_person = line.why.person().filter(|_| why != WhyIn::OwnerPut.as_str());
                line.why = why_in(why, fix.who.as_ref().or(old_person).cloned())?;
                change(&mut line.amount, fix.amount.as_ref());
                change(&mut line.place, fix.place.map(Some).as_ref());
                Ok(())
            },
            |fix| {
                Ok(MoneyInLine {
                    line: None,
                    why: why_in(fix.why.as_deref().expect("a needed blank"), fix.who.clone())?,
                    amount: amount(fix),
                    place: fix.place,
                    account: None,
                })
            },
        )?;
        for (place_id, amount) in &self.wallet_in {
            match told.wallet_in.iter_mut().find(|(said, _)| said == place_id) {
                Some((_, said)) => said.clone_from(amount),
                None => told.wallet_in.push((*place_id, amount.clone())),
            }
        }
        if self.i_took.is_some() {
            told.i_took.clone_from(&self.i_took);
        }
        if self.said_total.is_some() {
            told.said_total.clone_from(&self.said_total);
        }
        if self.stays_for_tomorrow.is_some() {
            told.stays_for_tomorrow.clone_from(&self.stays_for_tomorrow);
        }
        if self.drawer_now.is_some() {
            told.drawer_now.clone_from(&self.drawer_now);
        }
        if let Some(sale) = &self.sale_after {
            let now = told.drawer_now.as_mut().ok_or_else(|| {
                laravel::Error::msg("No drawer was counted on this day. Change the number of the place instead.")
            })?;
            *now += sale;
            for number in [&mut told.stays_for_tomorrow, &mut told.said_total]
                .into_iter()
                .flatten()
            {
                *number += sale;
            }
        }
        told.gap_answer.clone_from(&self.gap_answer);
        // The people with a debt from before were asked at the closing.
        told.owed_before.extend(self.owed_before.clone());

        let (earlier, changes) = earlier_costs(workspace_id, saved, &of_earlier, people).await?;
        Ok(Fixed { told, earlier, changes })
    }
}

/// Decided: a cost with a receipt of its own stays one row, and the fix makes the next version of it. The price is that it
/// can not move to another place here, because then it is no cost of the drawer any more.
async fn earlier_costs(
    workspace_id: Uuid,
    saved: &SavedEvening,
    fixes: &[&FixedLine],
    people: &mut People,
) -> laravel::Result<(Vec<EarlierCost>, Vec<ChangedCost>)> {
    let (mut earlier, mut changes) = (Vec::new(), Vec::new());
    for old in &saved.earlier {
        let Some(fix) = fixes.iter().find(|fix| fix.line == Some(old.id)) else {
            earlier.push(old.clone());
            continue;
        };
        if fix.is_out() {
            changes.push(ChangedCost {
                old: old.clone(),
                new: None,
            });
            continue;
        }
        if fix.place.is_some() && fix.place != saved.shop.drawer_place_id {
            return Err(laravel::Error::msg(
                "The drawer paid this cost before the closing. Take it out here, and save it again from the other place.",
            ));
        }
        let mut new = old.clone();
        change(&mut new.what, fix.what.as_ref());
        change(&mut new.amount, fix.amount.as_ref());
        if let Some(who) = &fix.who {
            new.person = Some(people.find(who)?);
        }
        if name_key(&new.what) != name_key(&old.what) {
            new.account = account_for(workspace_id, &new.what).await?;
        }
        let person = |cost: &EarlierCost| cost.person.as_ref().map(|person| person.id);
        if new.what != old.what || new.amount != old.amount || person(&new) != person(old) {
            changes.push(ChangedCost {
                old: old.clone(),
                new: Some(new.clone()),
            });
        }
        earlier.push(new);
    }
    Ok((earlier, changes))
}

/// Decided: when a later day is saved, what stays in the drawer can not change, because the morning after stands on it. Any
/// other fix is free. The price is that such a fix takes the later days back first.
async fn assert_drawer_may_move(
    workspace_id: Uuid,
    shop_id: Uuid,
    day: Date,
    was: Option<&Decimal>,
    will_be: Option<&Decimal>,
) -> laravel::Result<()> {
    if was == will_be {
        return Ok(());
    }
    let later: Option<(Option<Date>, Option<Date>)> = db::query!(
        "SELECT MIN(day), MAX(day) FROM shop_days
         WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND state = 'saved' AND day > {day}
           AND counted_amount IS NOT NULL"
    )
    .select_one_as()
    .await?;
    let Some((Some(next), Some(last))) = later else {
        return Ok(());
    };
    let take_back = "This changes what stays in the drawer, and later days are saved.";
    Err(match PeriodCloseService::closed_through(workspace_id).await? {
        Some(closed) if next <= closed => laravel::Error::msg(format!(
            "{take_back} The books are closed until {closed}. Open them first, then take the later days back, the last \
             one first: {last}."
        )),
        Some(_) | None => laravel::Error::msg(format!(
            "{take_back} Take the later days back first, the last one first: {last}."
        )),
    })
}

pub(crate) struct FixPlan {
    saved: SavedEvening,
    evening: DayPlan,
    was: DayNumbers,
    will_be: DayNumbers,
    changes: Vec<ChangedCost>,
    removed_debts: Vec<SavedDebt>,
    drawer_account_id: Option<Uuid>,
    closed_through: Option<Date>,
    lines: Vec<(PlannedLine, CostAccount)>,
}

impl FixPlan {
    fn removed_debt_records(&self) -> impl Iterator<Item = (Record<'_>, i32)> {
        let debts = self.removed_debts.iter();
        debts.map(|debt| (debt_record(debt.id, debt.day, &debt.person), debt.rev + 1))
    }

    /// The entries of each changed cost, as they will be.
    fn cost_parts(&self) -> impl Iterator<Item = (Record<'_>, i32, Vec<Part>)> {
        self.changes.iter().map(|ChangedCost { old, new }| {
            let cost = new.as_ref().unwrap_or(old);
            let parts = new.iter().zip(self.drawer_account_id).map(|(cost, drawer_account_id)| {
                cost_save::part(
                    cost.account.id,
                    drawer_account_id,
                    cost.person.as_ref().map(|person| person.id),
                    self.evening.shop.dimension_id,
                    &cost.amount,
                )
            });
            let record = cost_save::record(cost.id, self.saved.row.day, &cost.what);
            (record, old.rev + 1, parts.collect())
        })
    }

    async fn planned_lines(&self, workspace_id: Uuid) -> laravel::Result<Vec<(PlannedLine, CostAccount)>> {
        let words = words_of(&self.evening.shop.name);
        let record = day_record(self.saved.row.id, self.saved.row.day, &words);
        let mut lines = self.evening.planned_lines(workspace_id, &record).await?;
        let mut others = Vec::new();
        for (record, _) in self.removed_debt_records() {
            others.extend(books::planned_lines(workspace_id, &record, Vec::new()).await?);
        }
        for (record, _, parts) in self.cost_parts() {
            others.extend(books::planned_lines(workspace_id, &record, parts).await?);
        }
        lines.extend(with_accounts(workspace_id, others).await?);
        Ok(lines)
    }

    /// The costs with a receipt of their own, with their versions and values from before the fix.
    async fn write_changed_costs(&self, save: &Save) -> laravel::Result<(Vec<Value>, Vec<Uuid>)> {
        let workspace_id = save.workspace_id;
        let (mut before, mut replaced_money) = (Vec::new(), Vec::new());
        for ChangedCost { old, new } in &self.changes {
            let (id, version) = (old.id, old.rev + 1);
            before.push(json!({
                "id": id,
                "version": version_that_counts(workspace_id, "cost", id, old.rev).await?,
                "what": old.what,
                "total": old.amount.normalized(),
                "person_id": old.person.as_ref().map(|person| person.id),
                "account_id": old.account.id,
            }));
            let state = if new.is_some() { "replaced" } else { "taken_back" };
            let money_id: Uuid = db::query!(
                "UPDATE money_lines SET state = {state}, updated_at = now()
                 WHERE workspace_id = {workspace_id} AND cost_id = {id} AND state = 'counted'
                 RETURNING id"
            )
            .update_returning_as()
            .await?
            .ok_or_else(line_is_gone)?;
            replaced_money.push(money_id);
            let Some(new) = new else {
                db::query!(
                    "UPDATE costs SET state = 'taken_back', rev = {version}, updated_at = now()
                     WHERE workspace_id = {workspace_id} AND id = {id}"
                )
                .update()
                .await?;
                continue;
            };
            let (what, total, account_id) = (&new.what, &new.amount, new.account.id);
            let person_id = new.person.as_ref().map(|person| person.id);
            db::query!(
                "UPDATE costs
                 SET what = {what}, total = {total}, account_id = {account_id}, person_id = {person_id},
                     rev = {version}, updated_at = now()
                 WHERE workspace_id = {workspace_id} AND id = {id}"
            )
            .update()
            .await?;
            let (new_id, receipt_id, actor_user_id) = (str::uuid(), save.receipt_id, save.actor_user_id);
            db::query!(
                "INSERT INTO money_lines (
                     id, workspace_id, group_id, day, shop_id, place_id, direction, amount, why, person_id, cost_id,
                     came_from, created_by
                 )
                 SELECT {new_id}::uuid, workspace_id, {receipt_id}::uuid, day, shop_id, place_id, direction,
                        {total}::numeric, why, {person_id}::uuid, cost_id, came_from, {actor_user_id}::bigint
                 FROM money_lines
                 WHERE workspace_id = {workspace_id} AND id = {money_id}"
            )
            .insert()
            .await?;
        }
        Ok((before, replaced_money))
    }

    /// Marks the evening as it was saved, except a debt from before that stays. Gives the IDs of its rows.
    async fn replace_rows(&self, workspace_id: Uuid) -> laravel::Result<(Vec<Uuid>, Vec<Uuid>, Vec<Uuid>)> {
        let day_id = self.saved.row.id;
        let kept: Vec<String> = self.evening.kept_debts.iter().map(|debt| debt.id.to_string()).collect();
        let kept = kept.join(",");
        // A debt has entries of its own, and taking them back is its next version.
        let sales = db::query!(
            "UPDATE sales
             SET state = 'replaced', rev = rev + CASE kind WHEN 'old_debt' THEN 1 ELSE 0 END, updated_at = now()
             WHERE workspace_id = {workspace_id} AND shop_day_id = {day_id} AND state = 'counted'
               AND id <> ALL(string_to_array({kept}, ',')::uuid[])
             RETURNING id"
        )
        .update_returning_all_as()
        .await?;
        let costs = db::query!(
            "UPDATE costs SET state = 'replaced', updated_at = now()
             WHERE workspace_id = {workspace_id} AND shop_day_id = {day_id} AND state = 'counted'
             RETURNING id"
        )
        .update_returning_all_as()
        .await?;
        let money_lines = db::query!(
            "UPDATE money_lines SET state = 'replaced', updated_at = now()
             WHERE workspace_id = {workspace_id} AND shop_day_id = {day_id} AND state = 'counted'
             RETURNING id"
        )
        .update_returning_all_as()
        .await?;
        Ok((sales, costs, money_lines))
    }
}

impl Plan for FixPlan {
    fn shown(&self) -> Value {
        let (takes_back, lines): (Vec<_>, Vec<_>) = self.lines.iter().partition(|(line, _)| line.takes_back);
        let shown = |lines: Vec<&(PlannedLine, CostAccount)>| -> Vec<Value> {
            lines
                .into_iter()
                .map(|line| {
                    let mut shown = shown_line(line);
                    shown["part"] = json!(line.0.part);
                    if line.1.id.is_nil() {
                        shown["account_id"] = Value::Null;
                        shown["account_number"] = Value::Null;
                    }
                    shown
                })
                .collect()
        };
        json!({
            "day": self.saved.row.day,
            "currency": self.evening.currency,
            "was": self.was,
            "will_be": self.will_be,
            "takes_back": shown(takes_back),
            "lines": shown(lines),
        })
    }

    fn closed_month(&self) -> Option<String> {
        let closed = self.closed_through?;
        let (moved, _) = self.lines.iter().find(|(line, _)| line.entry_date != line.own_date)?;
        Some(write_this_today(closed, moved.entry_date, moved.tax_day))
    }

    async fn write(self, save: &Save) -> laravel::Result<Written> {
        let &Save {
            workspace_id,
            actor_user_id,
            receipt_id,
        } = save;
        let saved_row = &self.saved.row;
        let words = words_of(&self.evening.shop.name);
        let record = day_record(saved_row.id, saved_row.day, &words);
        let day = DayRow {
            id: saved_row.id,
            version: saved_row.rev + 1,
        };
        let mut standing = vec![record];
        standing.extend(self.removed_debt_records().map(|(record, _)| record));
        standing.extend(self.cost_parts().map(|(record, ..)| record));
        books::hold_entries(workspace_id, &standing).await?;

        let (sales, costs, mut money_lines) = self.replace_rows(workspace_id).await?;
        let debts = self.evening.write_rows(save, &day).await?;
        let new_people = self
            .changes
            .iter()
            .filter_map(|change| change.new.as_ref()?.person.as_ref());
        self.evening
            .people
            .add(workspace_id, &new_people.map(|person| person.id).collect())
            .await?;
        let (earlier_costs, earlier_money) = self.write_changed_costs(save).await?;
        money_lines.extend(earlier_money);

        let record = day_record(day.id, saved_row.day, &words);
        let parts = self.evening.parts(workspace_id).await?;
        let entries = books::show(workspace_id, actor_user_id, receipt_id, &record, day.version, parts).await?;
        let mut records = vec![json!({
            "type": "shop_day", "id": day.id, "version": day.version, "entries": entries.len(),
            "wallet_in": self.evening.wallet_in()?,
            "accounts": self.evening.accounts_of_rows(workspace_id, &day).await?,
        })];
        records.extend(self.evening.post_debts(save, &debts).await?);
        let removed = self
            .removed_debt_records()
            .map(|(record, version)| (record, version, Vec::new()));
        for (record, version, parts) in removed.chain(self.cost_parts()) {
            let entries = books::show(workspace_id, actor_user_id, receipt_id, &record, version, parts).await?;
            records.push(json!({
                "type": record.kind, "id": record.id, "version": version, "entries": entries.len(),
            }));
        }
        let version = version_that_counts(workspace_id, "shop_day", day.id, saved_row.rev).await?;
        let mut before = as_it_was(saved_row, version);
        before["replaced"] = json!({ "sales": sales, "costs": costs, "money_lines": money_lines });
        before["earlier_costs"] = json!(earlier_costs);
        Ok(Written {
            before: Some(before),
            records: json!(records),
            undoes: None,
        })
    }
}

/// What the receipt of a fix keeps of the day before it.
#[derive(Deserialize)]
struct Before {
    /// The version whose content the day had.
    version: i32,
    counted_amount: Option<Decimal>,
    stays_for_tomorrow: Option<Decimal>,
    replaced: Replaced,
    earlier_costs: Vec<CostBefore>,
}

#[derive(Deserialize)]
struct Replaced {
    sales: Vec<Uuid>,
    costs: Vec<Uuid>,
    money_lines: Vec<Uuid>,
}

#[derive(Deserialize)]
struct CostBefore {
    id: Uuid,
    version: i32,
    what: String,
}

/// A debt from before that a fix wrote or took out.
#[derive(db::FromRow)]
struct ChangedDebt {
    id: Uuid,
    day: Date,
    person: String,
    rev: i32,
}

/// A fix that is the newest change of its day.
pub(super) struct StandingFix {
    what: String,
    day: Date,
    currency: String,
    id: Uuid,
    shop_id: Uuid,
    rev: i32,
    fix_receipt_id: Uuid,
    before: Before,
    debts: Vec<ChangedDebt>,
    /// The date for the entry of a debt from before that comes back.
    debt_entry_day: Option<Date>,
}

fn in_one(ids: &[Uuid]) -> String {
    let ids: Vec<String> = ids.iter().map(Uuid::to_string).collect();
    ids.join(",")
}

impl StandingFix {
    /// Decided: an Undo of a fix is allowed in closed books, other than the one of a closing, because the day stays saved.
    /// The price is the question whether to write it today.
    pub async fn of(workspace_id: Uuid, receipt: &Receipt) -> laravel::Result<Self> {
        let saved = saved_record(receipt)?;
        let (id, fix_receipt_id) = (saved.id, receipt.id);
        let found: Option<(Uuid, Date, String)> = db::query!(
            "SELECT s.id, d.day, s.name FROM shop_days d
             JOIN shops s ON s.workspace_id = d.workspace_id AND s.id = d.shop_id
             WHERE d.workspace_id = {workspace_id} AND d.id = {id}"
        )
        .select_one_as()
        .await?;
        let (shop_id, day, shop) = found.ok_or_else(|| laravel::Error::msg("The day of this receipt is gone"))?;
        let newer = || laravel::Error::msg("Something newer changed this day. Take that back first.");
        let row = evening::saved_day(workspace_id, shop_id, day)
            .await?
            .ok_or_else(newer)?;
        if version_that_counts(workspace_id, "shop_day", id, row.rev).await? != saved.version {
            return Err(newer());
        }
        let before: Value = db::query!(
            "SELECT before FROM action_receipts WHERE workspace_id = {workspace_id} AND id = {fix_receipt_id}"
        )
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("This receipt is not in this business."))?;
        let before: Before = serde_json::from_value(before)?;
        let stays_before = before.stays_for_tomorrow.as_ref().or(before.counted_amount.as_ref());
        assert_drawer_may_move(workspace_id, shop_id, day, stays_in(&row), stays_before).await?;

        let of_receipt: Vec<Uuid> = receipt
            .records
            .as_array()
            .into_iter()
            .flatten()
            .filter(|record| record["type"] == "sale")
            .filter_map(|record| record["id"].as_str()?.parse().ok())
            .collect();
        let of_receipt = in_one(&of_receipt);
        let debts: Vec<ChangedDebt> = db::query!(
            "SELECT s.id, s.day, p.name AS person, s.rev FROM sales s
             JOIN parties p ON p.workspace_id = s.workspace_id AND p.id = s.person_id
             WHERE s.workspace_id = {workspace_id} AND s.id = ANY(string_to_array({of_receipt}, ',')::uuid[])
             ORDER BY s.id"
        )
        .select_as()
        .await?;

        let (sales, money_lines) = (in_one(&before.replaced.sales), in_one(&before.replaced.money_lines));
        // What the day says about debts after the Undo: the rows that come back, and the debts that the fix left.
        let moves: Vec<(Uuid, Date, Decimal)> = db::query!(
            "SELECT person_id, day, total FROM sales
             WHERE workspace_id = {workspace_id} AND kind IN ('unpaid', 'old_debt')
               AND (
                   id = ANY(string_to_array({sales}, ',')::uuid[])
                   OR (
                       shop_day_id = {id} AND state = 'counted' AND kind = 'old_debt'
                       AND id <> ALL(string_to_array({of_receipt}, ',')::uuid[])
                   )
               )
             UNION ALL
             SELECT person_id, day, -amount FROM money_lines
             WHERE workspace_id = {workspace_id} AND why = 'old_debt'
               AND id = ANY(string_to_array({money_lines}, ',')::uuid[])"
        )
        .select_as()
        .await?;
        let now: Vec<Uuid> = db::query!(
            "SELECT DISTINCT person_id FROM sales
             WHERE workspace_id = {workspace_id} AND shop_day_id = {id} AND state = 'counted'
               AND person_id IS NOT NULL"
        )
        .select_as()
        .await?;
        let people = moves.iter().map(|(person_id, ..)| *person_id).chain(now).collect();
        assert_nobody_paid_too_much(workspace_id, &people, Without::Day(id), &moves).await?;

        let places: Vec<Uuid> = db::query!(
            "SELECT DISTINCT place_id FROM money_lines
             WHERE workspace_id = {workspace_id} AND why <> 'start'
               AND id = ANY(string_to_array({money_lines}, ',')::uuid[])
             ORDER BY 1"
        )
        .select_as()
        .await?;
        for place_id in places {
            let place = evening::place_as_saved(workspace_id, place_id).await?;
            assert_fits_the_first_day(workspace_id, &place, InPlace::LineThatComesBack(day)).await?;
        }

        let debt_entry_day = match debts.first() {
            Some(debt) => Some(DebtDay::on(workspace_id, debt.day, day).await?.entry_day),
            None => None,
        };
        let (currency, _) = evening::business(workspace_id).await?;
        Ok(Self {
            what: format!("The fix of {}", words_of(&shop)),
            day,
            currency,
            id,
            shop_id,
            rev: row.rev,
            fix_receipt_id,
            before,
            debts,
            debt_entry_day,
        })
    }

    pub fn what_day_and_currency(&self) -> (&str, Date, &str) {
        (&self.what, self.day, &self.currency)
    }

    /// The day first, then each debt from before that the fix changed, and each cost.
    pub fn records(&self) -> Vec<Record<'_>> {
        let day = day_record(self.id, self.day, &self.what);
        let debts = self.debts.iter().map(|debt| Record {
            entry_day: self.debt_entry_day,
            ..debt_record(debt.id, debt.day, &debt.person)
        });
        let costs = self.before.earlier_costs.iter();
        let costs = costs.map(|cost| cost_save::record(cost.id, self.day, &cost.what));
        std::iter::once(day).chain(debts).chain(costs).collect()
    }

    /// Takes back the rows of the fix, and counts the ones from before it again.
    pub async fn take_back(self, save: &Save, undoes: Uuid) -> laravel::Result<Written> {
        let &Save {
            workspace_id,
            actor_user_id,
            receipt_id,
        } = save;
        let (id, version, fix_receipt_id) = (self.id, self.rev + 1, self.fix_receipt_id);
        let row = evening::saved_day(workspace_id, self.shop_id, self.day)
            .await?
            .ok_or_else(|| laravel::Error::msg("The day of this receipt is gone"))?;
        let standing = self.records();
        books::hold_entries(workspace_id, &standing).await?;

        let changed_debts: Vec<Uuid> = self.debts.iter().map(|debt| debt.id).collect();
        let changed_debts = in_one(&changed_debts);
        let changed_costs: Vec<Uuid> = self.before.earlier_costs.iter().map(|cost| cost.id).collect();
        let changed_costs = in_one(&changed_costs);
        let Replaced {
            sales,
            costs,
            money_lines,
        } = &self.before.replaced;
        let (sales, costs, money_lines) = (in_one(sales), in_one(costs), in_one(money_lines));
        db::query!(
            "UPDATE sales SET state = 'taken_back', rev = rev + 1, updated_at = now()
             WHERE workspace_id = {workspace_id} AND shop_day_id = {id} AND state = 'counted'
               AND (kind <> 'old_debt' OR id = ANY(string_to_array({changed_debts}, ',')::uuid[]))"
        )
        .update()
        .await?;
        db::query!(
            "UPDATE costs SET state = 'taken_back', rev = rev + 1, updated_at = now()
             WHERE workspace_id = {workspace_id} AND shop_day_id = {id} AND state = 'counted'"
        )
        .update()
        .await?;
        db::query!(
            "UPDATE money_lines SET state = 'taken_back', updated_at = now()
             WHERE workspace_id = {workspace_id} AND state = 'counted'
               AND (shop_day_id = {id} OR cost_id = ANY(string_to_array({changed_costs}, ',')::uuid[]))"
        )
        .update()
        .await?;
        db::query!(
            "UPDATE sales SET state = 'counted', rev = rev + 1, updated_at = now()
             WHERE workspace_id = {workspace_id} AND id = ANY(string_to_array({sales}, ',')::uuid[])"
        )
        .update()
        .await?;
        db::query!(
            "UPDATE costs SET state = 'counted', rev = rev + 1, updated_at = now()
             WHERE workspace_id = {workspace_id} AND id = ANY(string_to_array({costs}, ',')::uuid[])"
        )
        .update()
        .await?;
        db::query!(
            "UPDATE money_lines SET state = 'counted', updated_at = now()
             WHERE workspace_id = {workspace_id} AND id = ANY(string_to_array({money_lines}, ',')::uuid[])"
        )
        .update()
        .await?;
        let costs_now: Vec<(Uuid, i32)> = db::query!(
            "UPDATE costs c
             SET state = 'counted', what = old.what, total = old.total, person_id = old.person_id,
                 account_id = old.account_id, rev = c.rev + 1, updated_at = now()
             FROM action_receipts r
             CROSS JOIN LATERAL jsonb_to_recordset(r.before->'earlier_costs')
                 old(id uuid, what text, total numeric, person_id uuid, account_id uuid)
             WHERE r.workspace_id = {workspace_id} AND r.id = {fix_receipt_id}
               AND c.workspace_id = r.workspace_id AND c.id = old.id
             RETURNING c.id, c.rev"
        )
        .update_returning_all_as()
        .await?;
        db::query!(
            "UPDATE shop_days d
             SET start_amount = old.start_amount, counted_amount = old.counted_amount, should_be = old.should_be,
                 said_total = old.said_total, gap = old.gap, gap_answer = old.gap_answer,
                 stays_for_tomorrow = old.stays_for_tomorrow, saved_by = old.saved_by, saved_at = old.saved_at,
                 rev = {version}, updated_at = now()
             FROM action_receipts r
             CROSS JOIN LATERAL jsonb_to_record(r.before)
                 old(start_amount numeric, counted_amount numeric, should_be numeric, said_total numeric, gap numeric,
                     gap_answer text, stays_for_tomorrow numeric, saved_by bigint, saved_at timestamptz)
             WHERE r.workspace_id = {workspace_id} AND r.id = {fix_receipt_id}
               AND d.workspace_id = r.workspace_id AND d.id = {id}"
        )
        .update()
        .await?;

        let mut records = Vec::new();
        for record in &standing {
            let (version, brings_back) = if let Some(debt) = self.debts.iter().find(|debt| debt.id == record.id) {
                (debt.rev + 1, None)
            } else if let Some((_, rev)) = costs_now.iter().find(|(cost_id, _)| *cost_id == record.id) {
                let cost = self.before.earlier_costs.iter().find(|cost| cost.id == record.id);
                (*rev, cost.map(|cost| cost.version))
            } else {
                (version, Some(self.before.version))
            };
            let parts = books::parts_before(workspace_id, record, fix_receipt_id).await?;
            let entries = books::show(workspace_id, actor_user_id, receipt_id, record, version, parts).await?;
            records.push(json!({
                "type": record.kind, "id": record.id, "version": version, "entries": entries.len(),
                "brings_back": brings_back,
            }));
        }
        Ok(Written {
            before: Some(as_it_was(&row, row.rev)),
            records: json!(records),
            undoes: Some(undoes),
        })
    }
}
