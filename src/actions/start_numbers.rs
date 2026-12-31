//! What a shop has on its first day: the money in each place, who owes it, what it owes, and deposits.

use std::collections::BTreeSet;

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::time::civil::Date;
use serde::Deserialize;
use serde_json::{Value, json};

use super::books::{self, Part, Record, TakeBackLine};
use super::door::{Plan, Save, Work, Written, closed_month};
use super::evening::{
    self, CUSTOMER_DEPOSITS, FIRST_DAY, LineAccount, People, Person, Without, assert_nobody_paid_too_much, saved_record,
};
use super::kinds::{Blanks, NeedsBlank, Who};
use super::receipts::Receipt;
use super::shop_save::open_shop;
use crate::accounting::journal::DoorLine;
use crate::accounting::{PeriodCloseService, date_in_timezone};
use crate::models::{Shop, ShopPlace};

/// Decided: an amount that is left empty is not known yet. It is kept in the receipt, makes no row and no line, and is
/// never read as 0. The price is that the books miss it until somebody fills it in.
pub(crate) struct StartNumbers {
    shop_id: Uuid,
    first_day: Date,
    places: Vec<(Uuid, Option<Decimal>)>,
    owed_to_us: Vec<(Who, Option<Decimal>)>,
    we_owe: Vec<(Who, String, Option<Decimal>)>,
    deposits: Vec<(Who, Option<Decimal>)>,
}

/// The first numbers of a shop that stand now, as their receipt keeps them.
pub(super) struct Start {
    pub version: i32,
    pub first_day: Date,
    places: Vec<StartPlace>,
}

#[derive(Deserialize)]
struct StartPlace {
    place: Uuid,
    amount: Option<Decimal>,
}

impl Start {
    /// Decided: the receipts are the only place that holds the first day and the lines that are not known yet, so no
    /// table repeats them. The price is that they are read from the blanks of the last receipt.
    pub async fn of(workspace_id: Uuid, shop_id: Uuid) -> laravel::Result<Option<Self>> {
        #[derive(Deserialize)]
        struct Kept {
            first_day: Date,
            #[serde(default)]
            places: Vec<StartPlace>,
        }
        let Some((action, version, blanks)) = last_receipt(workspace_id, shop_id).await? else {
            return Ok(None);
        };
        if action == "undo" {
            return Ok(None);
        }
        let Kept { first_day, places } = serde_json::from_value(blanks)?;
        Ok(Some(Self {
            version,
            first_day,
            places,
        }))
    }

    /// The first number of this place, or nothing when it is not known yet.
    pub fn amount_in(&self, place_id: Uuid) -> Option<Decimal> {
        let line = self.places.iter().find(|line| line.place == place_id)?;
        line.amount.clone()
    }
}

/// The action, the version and the blanks of the last save or Undo of the first numbers of this shop.
async fn last_receipt(workspace_id: Uuid, shop_id: Uuid) -> laravel::Result<Option<(String, i32, Value)>> {
    db::query!(
        "SELECT r.action, (saved.record->>'version')::integer, r.blanks
         FROM action_receipts r
         CROSS JOIN LATERAL jsonb_array_elements(r.records) saved(record)
         WHERE r.workspace_id = {workspace_id} AND r.action IN ('start.numbers', 'undo')
           AND saved.record->>'type' = 'start' AND saved.record->>'id' = {shop_id}::uuid::text
         ORDER BY 2 DESC
         LIMIT 1"
    )
    .select_one_as()
    .await
}

impl Work for StartNumbers {
    type Plan = StartPlan;

    fn read(blanks: &Blanks) -> Result<Self, Vec<NeedsBlank>> {
        let mut needs = Vec::new();
        let mut above_zero = |name: &'static str| {
            let lines = blanks.lines(name);
            if lines
                .iter()
                .any(|line| line.money("amount").is_some_and(|amount| amount.is_zero()))
            {
                needs.push(NeedsBlank::new(
                    name,
                    "Write an amount above zero, or leave it empty when it is not known yet.",
                ));
            }
            lines
        };
        let who = |line: &Blanks| line.who("person").expect("a needed blank");
        let of_people = |lines: &[Blanks]| lines.iter().map(|line| (who(line), line.money("amount"))).collect();
        let owed_to_us = of_people(above_zero("owed_to_us"));
        let deposits = of_people(above_zero("deposits"));
        let we_owe = above_zero("we_owe")
            .iter()
            .map(|line| {
                (
                    who(line),
                    line.words("what").expect("a needed blank"),
                    line.money("amount"),
                )
            })
            .collect();
        let places: Vec<(Uuid, Option<Decimal>)> = blanks
            .lines("places")
            .iter()
            .map(|line| (line.id("place").expect("a needed blank"), line.money("amount")))
            .collect();
        if places
            .iter()
            .map(|(place_id, _)| place_id)
            .collect::<BTreeSet<_>>()
            .len()
            < places.len()
        {
            needs.push(NeedsBlank::new("places", "Write each place once."));
        }
        if !needs.is_empty() {
            return Err(needs);
        }
        Ok(Self {
            shop_id: blanks.id("shop").expect("a needed blank"),
            first_day: blanks.day("first_day").expect("a needed blank"),
            places,
            owed_to_us,
            we_owe,
            deposits,
        })
    }

    fn own_key(&self) -> Option<String> {
        None
    }

    async fn hold(&self, workspace_id: Uuid) -> laravel::Result<()> {
        evening::hold_shop(workspace_id, self.shop_id).await?;
        evening::hold_books(workspace_id, self.places.iter().map(|(place_id, _)| *place_id)).await
    }

    /// The first numbers of a shop exist once, so another save of them is a change.
    async fn same_again(&self, _workspace_id: Uuid) -> laravel::Result<Option<String>> {
        Ok(None)
    }

    /// A closed month refuses only the first save. A change is asked, so the plan looks at the month.
    fn books_on(&self) -> Option<Date> {
        None
    }

    async fn plan(self, workspace_id: Uuid) -> laravel::Result<StartPlan> {
        let (currency, timezone) = evening::business(workspace_id).await?;
        if self.first_day > date_in_timezone(laravel::now().timestamp(), &timezone) {
            return Err(laravel::Error::msg("This day is after today."));
        }
        if self.first_day < FIRST_DAY {
            return Err(laravel::Error::msg("This day is too long ago. Check the year."));
        }
        let shop = open_shop(workspace_id, self.shop_id).await?;
        let old = Start::of(workspace_id, shop.id).await?;
        let closed_month = self.closed_month(workspace_id, old.as_ref()).await?;

        let mut not_known_yet = Vec::new();
        let mut places = Vec::new();
        for (place_id, amount) in &self.places {
            let place = evening::place_of(workspace_id, &shop, *place_id).await?;
            let Some(amount) = amount else {
                not_known_yet.push(place.name);
                continue;
            };
            assert_no_other_start(workspace_id, shop.id, &place).await?;
            places.push((place, amount.clone()));
        }
        let mut people = People::of(workspace_id).await?;
        let mut known = |who: &Who, amount: &Option<Decimal>| -> laravel::Result<Option<(Person, Decimal)>> {
            let person = people.find(who)?;
            if amount.is_none() {
                not_known_yet.push(person.name.clone());
            }
            Ok(amount.clone().map(|amount| (person, amount)))
        };
        let mut owed_to_us = Vec::new();
        for (who, amount) in &self.owed_to_us {
            owed_to_us.extend(known(who, amount)?);
        }
        let mut we_owe = Vec::new();
        for (who, what, amount) in &self.we_owe {
            we_owe.extend(known(who, amount)?.map(|(person, amount)| (person, what.clone(), amount)));
        }
        let mut deposits = Vec::new();
        for (who, amount) in &self.deposits {
            deposits.extend(known(who, amount)?);
        }

        let mut lines = Vec::new();
        for (place, amount) in &places {
            let account = LineAccount::of_place(workspace_id, place).await?;
            lines.push((account, None, amount.clone()));
        }
        for (person, amount) in &owed_to_us {
            let account = LineAccount::mapped(workspace_id, "accounts_receivable").await?;
            lines.push((account, Some(person.clone()), amount.clone()));
        }
        for (person, _, amount) in &we_owe {
            let account = LineAccount::mapped(workspace_id, "accounts_payable").await?;
            lines.push((account, Some(person.clone()), -amount));
        }
        for (person, amount) in &deposits {
            let account = LineAccount::when_needed(workspace_id, &CUSTOMER_DEPOSITS).await?;
            lines.push((account, Some(person.clone()), -amount));
        }
        // What is left when everything that is owed is taken off belongs to the owner.
        let capital: Decimal = lines.iter().map(|(.., amount)| amount).sum();
        lines.push((LineAccount::mapped(workspace_id, "owner_equity").await?, None, -capital));
        lines.retain(|(.., amount)| !amount.is_zero());

        let plan = StartPlan {
            first_day: self.first_day,
            takes_back: books::take_back_lines(workspace_id, &record(shop.id, self.first_day, "")).await?,
            next_version: last_receipt(workspace_id, shop.id)
                .await?
                .map_or(1, |(_, version, _)| version + 1),
            closed_month,
            drawer: self
                .places
                .into_iter()
                .find(|(id, _)| Some(*id) == shop.drawer_place_id),
            shop,
            currency,
            not_known_yet,
            places,
            owed_to_us,
            we_owe,
            people,
            lines,
        };
        plan.assert_saved_days_still_fit(workspace_id, old.as_ref()).await?;
        Ok(plan)
    }
}

impl StartNumbers {
    /// Refuses a first save in a closed month, and gives the question for a change. It counts the new and the old first
    /// day, because a change takes the old entry back.
    async fn closed_month(&self, workspace_id: Uuid, old: Option<&Start>) -> laravel::Result<Option<String>> {
        let Some(closed) = PeriodCloseService::closed_through(workspace_id).await? else {
            return Ok(None);
        };
        let first_days = [Some(self.first_day), old.map(|old| old.first_day)];
        let Some(day) = first_days.into_iter().flatten().find(|day| *day <= closed) else {
            return Ok(None);
        };
        if old.is_none() {
            return Err(laravel::Error::msg(closed_month(closed)));
        }
        let (today, _) = books::written_on(workspace_id, day).await?;
        Ok(Some(format!(
            "The books are closed until {closed}. Write this change today, {today}?"
        )))
    }
}

/// Decided: a place that shops share has one first number in the business, so that its money is not counted twice. The
/// price is that the second shop leaves the box, GCash and the bank out.
async fn assert_no_other_start(workspace_id: Uuid, shop_id: Uuid, place: &ShopPlace) -> laravel::Result<()> {
    let place_id = place.id;
    let other: Option<String> = db::query!(
        "SELECT s.name FROM money_lines m
         JOIN shops s ON s.workspace_id = m.workspace_id AND s.id = m.shop_id
         WHERE m.workspace_id = {workspace_id} AND m.place_id = {place_id} AND m.why = 'start' AND m.state = 'counted'
           AND m.shop_id <> {shop_id}
         LIMIT 1"
    )
    .scalar()
    .await?;
    match other {
        Some(shop) => Err(laravel::Error::msg(format!(
            "{} has its first number already, with {shop}. Leave it out here.",
            place.name
        ))),
        None => Ok(()),
    }
}

fn record<'a>(shop_id: Uuid, first_day: Date, words: &'a str) -> Record<'a> {
    Record {
        kind: "start",
        id: shop_id,
        day: first_day,
        words,
    }
}

pub(crate) struct StartPlan {
    shop: Shop,
    first_day: Date,
    currency: String,
    closed_month: Option<String>,
    next_version: i32,
    takes_back: Vec<TakeBackLine>,
    not_known_yet: Vec<String>,
    /// The line of the drawer, also when its amount is not known yet.
    drawer: Option<(Uuid, Option<Decimal>)>,
    places: Vec<(ShopPlace, Decimal)>,
    owed_to_us: Vec<(Person, Decimal)>,
    we_owe: Vec<(Person, String, Decimal)>,
    people: People,
    lines: Vec<(LineAccount, Option<Person>, Decimal)>,
}

impl StartPlan {
    /// Decided: after a saved day the first numbers can still change, but not what that day was counted with: the first
    /// day, the drawer, and debts that were paid. The price is that such a change takes the saved day back first.
    async fn assert_saved_days_still_fit(&self, workspace_id: Uuid, old: Option<&Start>) -> laravel::Result<()> {
        let shop_id = self.shop.id;
        let first_saved: Option<(Date, Option<Decimal>)> = db::query!(
            "SELECT day, start_amount FROM shop_days
             WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND state = 'saved'
             ORDER BY day
             LIMIT 1"
        )
        .select_one_as()
        .await?;
        if let Some((day, morning)) = first_saved {
            if self.first_day > day {
                return Err(laravel::Error::msg(format!(
                    "{day} is saved already. The first day can not be after it."
                )));
            }
            if let (Some(place_id), Some(morning)) = (self.shop.drawer_place_id, morning) {
                let was = old.and_then(|old| old.amount_in(place_id));
                let is = self.drawer.as_ref().and_then(|(_, amount)| amount.clone());
                let since = evening::moved_in_place(workspace_id, place_id, self.first_day, day).await?;
                let fits = match (&was, &is) {
                    (None, None) => true,
                    (Some(_), None) => false,
                    (_, Some(is)) => is + &since == morning,
                };
                if !fits {
                    return Err(laravel::Error::msg(format!(
                        "{day} is saved with {} in the drawer in the morning. Take that day back first.",
                        morning.normalized()
                    )));
                }
            }
        }

        let mut touched: BTreeSet<Uuid> = db::query!(
            "SELECT DISTINCT person_id FROM sales
             WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND came_from = 'start' AND state = 'counted'"
        )
        .select_as::<Uuid>()
        .await?
        .into_iter()
        .collect();
        touched.extend(self.owed_to_us.iter().map(|(person, _)| person.id));
        let owed: Vec<(Uuid, Date, Decimal)> = self
            .owed_to_us
            .iter()
            .map(|(person, amount)| (person.id, self.first_day, amount.clone()))
            .collect();
        assert_nobody_paid_too_much(workspace_id, &touched, Without::StartOf(shop_id), &owed).await?;
        for (person, _) in &self.owed_to_us {
            let person_id = person.id;
            let written: Option<Date> = db::query!(
                "SELECT d.day FROM sales s
                 JOIN shop_days d ON d.workspace_id = s.workspace_id AND d.id = s.shop_day_id
                 WHERE s.workspace_id = {workspace_id} AND s.person_id = {person_id} AND s.kind = 'old_debt'
                   AND s.state = 'counted'
                 LIMIT 1"
            )
            .scalar()
            .await?;
            if let Some(day) = written {
                return Err(laravel::Error::msg(format!(
                    "What {} owed from before is saved with {day} already. Leave {} out here, or take that day back first.",
                    person.name, person.name
                )));
            }
        }
        Ok(())
    }

    async fn replace_rows(&self, save: &Save, owner_equity: Uuid) -> laravel::Result<()> {
        let &Save {
            workspace_id,
            actor_user_id,
            receipt_id,
        } = save;
        let (shop_id, first_day, version, currency) = (self.shop.id, self.first_day, self.next_version, &self.currency);
        set_state(workspace_id, shop_id, "replaced").await?;
        for (place, amount) in self.places.iter().filter(|(_, amount)| !amount.is_zero()) {
            let (id, place_id) = (str::uuid(), place.id);
            db::query!(
                "INSERT INTO money_lines (
                     id, workspace_id, group_id, day, shop_id, place_id, direction, amount, why, came_from, created_by
                 )
                 VALUES (
                     {id}, {workspace_id}, {receipt_id}, {first_day}, {shop_id}, {place_id}, 'in', {amount}, 'start',
                     'start', {actor_user_id}
                 )"
            )
            .insert()
            .await?;
        }
        for (person, amount) in &self.owed_to_us {
            let (id, person_id) = (str::uuid(), person.id);
            db::query!(
                "INSERT INTO sales (
                     id, workspace_id, shop_id, kind, day, total, currency, person_id, came_from, rev, created_by
                 )
                 VALUES (
                     {id}, {workspace_id}, {shop_id}, 'old_debt', {first_day}, {amount}, {currency}, {person_id},
                     'start', {version}, {actor_user_id}
                 )"
            )
            .insert()
            .await?;
        }
        // Decided: an old bill stands against Owner's Capital and not against an account for costs, because it was a cost
        // before the books began. The price is that no report of costs shows it.
        for (person, what, amount) in &self.we_owe {
            let (id, person_id) = (str::uuid(), person.id);
            db::query!(
                "INSERT INTO costs (
                     id, workspace_id, shop_id, day, person_id, what, account_id, total, currency, came_from, rev,
                     created_by
                 )
                 VALUES (
                     {id}, {workspace_id}, {shop_id}, {first_day}, {person_id}, {what}, {owner_equity}, {amount},
                     {currency}, 'start', {version}, {actor_user_id}
                 )"
            )
            .insert()
            .await?;
        }
        Ok(())
    }
}

/// Marks the rows of the first numbers that count now.
async fn set_state(workspace_id: Uuid, shop_id: Uuid, state: &str) -> laravel::Result<()> {
    db::query!(
        "UPDATE money_lines SET state = {state}, updated_at = now()
         WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND came_from = 'start' AND state = 'counted'"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE sales SET state = {state}, updated_at = now()
         WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND came_from = 'start' AND state = 'counted'"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE costs SET state = {state}, updated_at = now()
         WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND came_from = 'start' AND state = 'counted'"
    )
    .update()
    .await?;
    Ok(())
}

impl Plan for StartPlan {
    fn shown(&self) -> Value {
        let lines: Vec<Value> = self
            .lines
            .iter()
            .map(|(account, person, amount)| account.shown("start", person.as_ref(), amount))
            .collect();
        let takes_back: Vec<Value> = self
            .takes_back
            .iter()
            .map(|line| {
                json!({
                    "account_id": line.account_id,
                    "amount": line.amount.normalized(),
                    "day": line.entry_date,
                })
            })
            .collect();
        json!({
            "currency": self.currency,
            "first_day": self.first_day,
            "lines": lines,
            "takes_back": takes_back,
            "not_known_yet": self.not_known_yet,
        })
    }

    fn closed_month(&self) -> Option<String> {
        self.closed_month.clone()
    }

    async fn write(self, save: &Save) -> laravel::Result<Written> {
        let workspace_id = save.workspace_id;
        let used = self.lines.iter().filter_map(|(_, person, _)| person.as_ref());
        self.people
            .add(workspace_id, &used.map(|person| person.id).collect())
            .await?;
        let owner_equity = LineAccount::mapped(workspace_id, "owner_equity")
            .await?
            .find_or_make(workspace_id)
            .await?;
        self.replace_rows(save, owner_equity).await?;

        let mut lines = Vec::new();
        for (account, person, amount) in &self.lines {
            lines.push(DoorLine {
                account_id: account.find_or_make(workspace_id).await?,
                party_id: person.as_ref().map(|person| person.id),
                tax_code_id: None,
                location_id: Some(self.shop.dimension_id),
                amount: amount.clone(),
            });
        }
        let words = words_of(&self.shop.name);
        let entries = books::show(
            workspace_id,
            save.actor_user_id,
            save.receipt_id,
            &record(self.shop.id, self.first_day, &words),
            self.next_version,
            vec![Part {
                name: "start".into(),
                lines,
            }],
        )
        .await?;
        Ok(Written {
            before: None,
            records: json!([{
                "type": "start", "id": self.shop.id, "version": self.next_version, "entries": entries.len(),
            }]),
            undoes: None,
        })
    }
}

fn words_of(shop: &str) -> String {
    format!("First numbers of {shop}")
}

/// First numbers that can be taken back.
pub(super) struct StandingStart {
    pub what: String,
    pub first_day: Date,
    pub currency: String,
    shop_id: Uuid,
    version: i32,
}

/// Makes every closing of a day of this shop, and every change of its first numbers, wait until the transaction ends.
pub(super) async fn hold_saved(workspace_id: Uuid, receipt: &Receipt) -> laravel::Result<()> {
    let saved = saved_record(receipt)?;
    evening::hold_shop(workspace_id, saved.id).await?;
    evening::hold_books(workspace_id, []).await
}

impl StandingStart {
    /// Decided: an Undo takes the first numbers back in full, also when its receipt was a change, because every change
    /// holds all of them. It waits until no day of the shop is saved, because each day stands on them. The price is that a
    /// wrong first number under a saved day is changed and not taken back.
    pub async fn of(workspace_id: Uuid, receipt: &Receipt) -> laravel::Result<Self> {
        let saved = saved_record(receipt)?;
        let shop_id = saved.id;
        let start = Start::of(workspace_id, shop_id)
            .await?
            .filter(|start| start.version == saved.version)
            .ok_or_else(|| laravel::Error::msg("Something newer changed the first numbers. Take that back first."))?;
        let last_saved: Option<Option<Date>> = db::query!(
            "SELECT MAX(day) FROM shop_days
             WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND state = 'saved'"
        )
        .scalar()
        .await?;
        if let Some(day) = last_saved.flatten() {
            return Err(laravel::Error::msg(format!(
                "{day} is saved, and it stands on the first numbers. Take that day back first."
            )));
        }
        let people: Vec<Uuid> = db::query!(
            "SELECT DISTINCT person_id FROM sales
             WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND came_from = 'start' AND state = 'counted'"
        )
        .select_as()
        .await?;
        let people = people.into_iter().collect();
        assert_nobody_paid_too_much(workspace_id, &people, Without::StartOf(shop_id), &[]).await?;
        let name: Option<String> =
            db::query!("SELECT name FROM shops WHERE workspace_id = {workspace_id} AND id = {shop_id}")
                .scalar()
                .await?;
        let (currency, _) = evening::business(workspace_id).await?;
        Ok(Self {
            what: words_of(&name.unwrap_or_default()),
            first_day: start.first_day,
            currency,
            shop_id,
            version: start.version,
        })
    }

    pub fn record(&self) -> Record<'_> {
        record(self.shop_id, self.first_day, &self.what)
    }

    pub async fn take_back(self, save: &Save, undoes: Uuid) -> laravel::Result<Written> {
        let version = self.version + 1;
        set_state(save.workspace_id, self.shop_id, "taken_back").await?;
        let entries = books::show(
            save.workspace_id,
            save.actor_user_id,
            save.receipt_id,
            &self.record(),
            version,
            Vec::new(),
        )
        .await?;
        Ok(Written {
            before: Some(json!({ "state": "counted", "version": self.version })),
            records: json!([{ "type": "start", "id": self.shop_id, "version": version, "entries": entries.len() }]),
            undoes: Some(undoes),
        })
    }
}
