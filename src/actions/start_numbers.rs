//! What a shop has on its first day: the money in each place, who owes it, what it owes, and deposits.

use std::collections::BTreeSet;

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::time::civil::Date;
use serde::Deserialize;
use serde_json::{Value, json};

use super::books::{self, Part, PlannedLine, Record};
use super::door::{Plan, Save, Work, Written, closed_month};
use super::evening::{
    self, CUSTOMER_DEPOSITS, FIRST_DAY, LineAccount, People, Person, Without, assert_nobody_paid_too_much, saved_record,
};
use super::kinds::{Blanks, NeedsBlank, Who};
use super::receipts::Receipt;
use super::shop_save::open_shop;
use crate::accounting::PeriodCloseService;
use crate::accounting::journal::DoorLine;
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
        match standing(workspace_id, shop_id).await? {
            Some(LastSave { version, blanks, .. }) => Ok(Some(Self::read(version, blanks)?)),
            None => Ok(None),
        }
    }

    fn read(version: i32, blanks: Value) -> laravel::Result<Self> {
        #[derive(Deserialize)]
        struct Kept {
            first_day: Date,
            #[serde(default)]
            places: Vec<StartPlace>,
        }
        let Kept { first_day, places } = serde_json::from_value(blanks)?;
        Ok(Self {
            version,
            first_day,
            places,
        })
    }

    /// The first number of this place, or nothing when it is not known yet.
    pub fn amount_in(&self, place_id: Uuid) -> Option<Decimal> {
        let line = self.places.iter().find(|line| line.place == place_id)?;
        line.amount.clone()
    }
}

/// The last save or Undo of the first numbers of a shop.
#[derive(db::FromRow)]
pub(crate) struct LastSave {
    /// The receipt.
    pub id: Uuid,
    action: String,
    version: i32,
    pub blanks: Value,
}

/// The save of the first numbers of this shop that stands now.
pub(crate) async fn standing(workspace_id: Uuid, shop_id: Uuid) -> laravel::Result<Option<LastSave>> {
    let last = last_receipt(workspace_id, shop_id).await?;
    Ok(last.filter(|last| last.action == "start.numbers"))
}

async fn last_receipt(workspace_id: Uuid, shop_id: Uuid) -> laravel::Result<Option<LastSave>> {
    db::query!(
        "SELECT r.id, r.action, (saved.record->>'version')::integer AS version, r.blanks
         FROM action_receipts r
         CROSS JOIN LATERAL jsonb_array_elements(r.records) saved(record)
         WHERE r.workspace_id = {workspace_id} AND r.action IN ('start.numbers', 'undo')
           AND saved.record->>'type' = 'start' AND saved.record->>'id' = {shop_id}::uuid::text
         ORDER BY version DESC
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

    async fn still_open(&self, workspace_id: Uuid) -> laravel::Result<()> {
        assert_no_day_is_saved(workspace_id, self.shop_id).await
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
        let shop = open_shop(workspace_id, self.shop_id).await?;
        if self.first_day > evening::shop_today(&timezone, &shop) {
            return Err(laravel::Error::msg("This day is after today."));
        }
        if self.first_day < FIRST_DAY {
            return Err(laravel::Error::msg("This day is too long ago. Check the year."));
        }
        let old = Start::of(workspace_id, shop.id).await?;
        if old.is_none() {
            self.closed_month(workspace_id, None).await?;
        }

        let mut not_known_yet = Vec::new();
        let mut places = Vec::new();
        for (place_id, amount) in &self.places {
            let place = evening::place_of(workspace_id, shop.id, shop.drawer_place_id, *place_id).await?;
            evening::assert_holds_money(&place)?;
            let Some(amount) = amount else {
                not_known_yet.push(place.name);
                continue;
            };
            assert_can_be_the_first_number(workspace_id, shop.id, &place, self.first_day).await?;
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
        lines.retain(|(.., amount)| !amount.is_zero());
        let record = record(shop.id, self.first_day, "");
        let location_id = Some(shop.dimension_id);
        let for_the_books = |(account, person, amount): &(LineAccount, Option<Person>, Decimal)| {
            Some(DoorLine {
                account_id: account.id()?,
                party_id: person.as_ref().map(|person| person.id),
                tax_code_id: None,
                location_id,
                amount: amount.clone(),
            })
        };
        let known_lines = lines.iter().filter_map(for_the_books).collect();
        let changed = books::changed_lines(workspace_id, &record, known_lines).await?;
        for (account, person, _) in &lines {
            let person_id = person.as_ref().map(|person| person.id);
            if changed
                .iter()
                .any(|line| Some(line.account_id) == account.id() && line.party_id == person_id)
            {
                assert_not_in_the_books(workspace_id, account, self.first_day).await?;
            }
        }
        // What is left when everything that is owed is taken off belongs to the owner.
        let capital: Decimal = lines.iter().map(|(.., amount)| amount).sum();
        lines.push((LineAccount::mapped(workspace_id, "owner_equity").await?, None, -capital));
        lines.retain(|(.., amount)| !amount.is_zero());

        let owed: Vec<(Uuid, Date, Decimal)> = owed_to_us
            .iter()
            .map(|(person, amount)| (person.id, self.first_day, amount.clone()))
            .collect();
        let owed_by = owed_at_the_start(workspace_id, shop.id).await?;
        assert_nobody_paid_too_much(workspace_id, &owed_by, Without::StartOf(shop.id), &owed).await?;

        let is_written = match &old {
            Some(old) if old.first_day == self.first_day => match lines.iter().map(for_the_books).collect() {
                Some(wanted) => books::shows_already(workspace_id, &record, wanted).await?,
                None => false,
            },
            Some(_) | None => false,
        };
        let (closed_month, takes_back) = if is_written {
            (None, Vec::new())
        } else {
            (
                self.closed_month(workspace_id, old.as_ref()).await?,
                books::planned_lines(workspace_id, &record, Vec::new()).await?,
            )
        };

        let last = last_receipt(workspace_id, shop.id).await?;
        Ok(StartPlan {
            first_day: self.first_day,
            is_written,
            takes_back,
            next_version: last.as_ref().map_or(1, |last| last.version + 1),
            standing: last.filter(|last| last.action == "start.numbers"),
            closed_month,
            shop,
            currency,
            not_known_yet,
            places,
            owed_to_us,
            we_owe,
            people,
            lines,
        })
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

/// Decided: the first numbers are open only while no day of the shop is saved, because every saved day stands on them. The
/// price: a wrong first number that is found after days are saved is corrected by taking the days back, or by a journal
/// entry of the bookkeeper.
async fn assert_no_day_is_saved(workspace_id: Uuid, shop_id: Uuid) -> laravel::Result<()> {
    let saved: Option<i64> = db::query!(
        "SELECT 1::BIGINT FROM shop_days
         WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND state = 'saved' LIMIT 1"
    )
    .scalar()
    .await?;
    match saved {
        Some(_) => Err(laravel::Error::msg(
            "Days are saved with these numbers. Take the days back first, last one first.",
        )),
        None => Ok(()),
    }
}

/// Decided: the first numbers are for accounts that the books have not used yet, because a balance that is there already
/// would count twice. Only a new or a changed line is asked. The price is that such a line is left out, and the books keep
/// the number that they have.
async fn assert_not_in_the_books(workspace_id: Uuid, account: &LineAccount, first_day: Date) -> laravel::Result<()> {
    match account.in_the_books_before(workspace_id, first_day).await? {
        Some(balance) => Err(laravel::Error::msg(format!(
            "{} has {balance} in the books already before {first_day}. Leave it out of the first numbers.",
            account.name()
        ))),
        None => Ok(()),
    }
}

/// The people who owe something by the first numbers of this shop.
async fn owed_at_the_start(workspace_id: Uuid, shop_id: Uuid) -> laravel::Result<BTreeSet<Uuid>> {
    let people: Vec<Uuid> = db::query!(
        "SELECT DISTINCT person_id FROM sales
         WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND came_from = 'start' AND state = 'counted'"
    )
    .select_as()
    .await?;
    Ok(people.into_iter().collect())
}

/// A shop that holds a place: it has a money line there, or a first number that stands, also when that is 0.
pub(super) struct Holder {
    shop_id: Uuid,
    shop: String,
    /// The day of the first number of the place, when it has it there.
    first_day: Option<Date>,
}

/// Decided: a money line counts also when it was taken back, because its entries stay in the history of the account. The
/// first numbers are read from the receipts and the first saved day, because a 0 has no line. The price is that every shop
/// of the business is read.
pub(super) async fn holders_of(workspace_id: Uuid, place_id: Uuid) -> laravel::Result<Vec<Holder>> {
    #[derive(db::FromRow)]
    struct ShopRow {
        id: Uuid,
        name: String,
        has_lines: bool,
        /// The first saved day of its drawer. A morning that was typed there is the first number of the drawer.
        first_counted: Option<Date>,
        version: Option<i32>,
        blanks: Option<Value>,
    }
    let shops: Vec<ShopRow> = db::query!(
        "SELECT s.id, s.name,
                EXISTS (
                    SELECT 1 FROM money_lines m
                    WHERE m.workspace_id = s.workspace_id AND m.shop_id = s.id AND m.place_id = {place_id}
                ) AS has_lines,
                (
                    SELECT MIN(d.day) FROM shop_days d
                    JOIN financial_accounts p ON p.workspace_id = d.workspace_id AND p.shop_id = d.shop_id
                    WHERE d.workspace_id = s.workspace_id AND d.shop_id = s.id AND p.id = {place_id}
                      AND d.state = 'saved' AND d.start_amount IS NOT NULL
                ) AS first_counted,
                last.version, last.blanks
         FROM shops s
         LEFT JOIN LATERAL (
             SELECT r.action, r.blanks, (saved.record->>'version')::integer AS version
             FROM action_receipts r
             CROSS JOIN LATERAL jsonb_array_elements(r.records) saved(record)
             WHERE r.workspace_id = s.workspace_id AND r.action IN ('start.numbers', 'undo')
               AND saved.record->>'type' = 'start' AND saved.record->>'id' = s.id::text
             ORDER BY version DESC
             LIMIT 1
         ) last ON last.action = 'start.numbers'
         WHERE s.workspace_id = {workspace_id}"
    )
    .select_as()
    .await?;
    let mut holders = Vec::new();
    for row in shops {
        let start = row
            .version
            .zip(row.blanks)
            .map(|(version, blanks)| Start::read(version, blanks))
            .transpose()?;
        let first_day = start
            .filter(|start| start.amount_in(place_id).is_some())
            .map(|start| start.first_day)
            .or(row.first_counted);
        if row.has_lines || first_day.is_some() {
            holders.push(Holder {
                shop_id: row.id,
                shop: row.name,
                first_day,
            });
        }
    }
    Ok(holders)
}

/// Decided: a place that shops share has one first number in the business, also when it is 0, so that its money is not
/// counted twice. The price is that the second shop leaves the box, GCash and the bank out.
async fn assert_no_other_start(workspace_id: Uuid, shop_id: Uuid, place: &ShopPlace) -> laravel::Result<()> {
    let holders = holders_of(workspace_id, place.id).await?;
    let mut others = holders.iter().filter(|holder| holder.shop_id != shop_id);
    match others.find(|holder| holder.first_day.is_some()) {
        Some(holder) => Err(laravel::Error::msg(format!(
            "{} has its first number already, with {}. Leave it out here.",
            place.name, holder.shop
        ))),
        None => Ok(()),
    }
}

/// Refuses a first number for this place on this day: when it has one in another shop, or when something moved there earlier.
pub(super) async fn assert_can_be_the_first_number(
    workspace_id: Uuid,
    shop_id: Uuid,
    place: &ShopPlace,
    day: Date,
) -> laravel::Result<()> {
    assert_no_other_start(workspace_id, shop_id, place).await?;
    assert_fits_the_first_day(workspace_id, place, InPlace::FirstNumber(day)).await
}

/// Why an earlier line of `day` stands before a first number, and what a person can do about it.
fn before_this_first_day(line: &str, day: Date, closed: Option<Date>) -> String {
    match closed {
        Some(closed) if day <= closed => format!(
            "{line} is before this first day, and the books are closed until {closed}. Open the books first, or take that back if it is a cost of its own."
        ),
        Some(_) | None => {
            format!("{line} is before this first day. Pick an earlier first day, or take that back first.")
        }
    }
}

/// What a save would write in a place.
pub(super) enum InPlace {
    /// A money line on this day.
    Line(Date),
    /// A money line on this day that an Undo of a fix brings back.
    LineThatComesBack(Date),
    /// The first number of the place, on this first day.
    FirstNumber(Date),
}

/// Decided: the money of a place begins with its first number, so no shop writes a line there before that day, or it would
/// count twice. The price is that an older line needs an earlier first day. A place without a first number takes any day.
pub(super) async fn assert_fits_the_first_day(
    workspace_id: Uuid,
    place: &ShopPlace,
    writes: InPlace,
) -> laravel::Result<()> {
    let place_id = place.id;
    match writes {
        InPlace::Line(day) | InPlace::LineThatComesBack(day) => {
            let holders = holders_of(workspace_id, place_id).await?;
            match holders.iter().find_map(|holder| holder.first_day) {
                Some(first_day) if day < first_day => {
                    let name = &place.name;
                    let refusal = format!("This is before the first day of {name}, {first_day}.");
                    Err(laravel::Error::msg(match writes {
                        InPlace::LineThatComesBack(_) => format!(
                            "{refusal} Fix the day instead, or change the first numbers of {name} to {day} or earlier."
                        ),
                        InPlace::Line(_) | InPlace::FirstNumber(_) => refusal,
                    }))
                }
                Some(_) | None => Ok(()),
            }
        }
        InPlace::FirstNumber(first_day) => {
            let earliest: Option<(Date, String, Decimal)> = db::query!(
                "SELECT m.day, COALESCE(c.what, 'Money'), m.amount FROM money_lines m
                 LEFT JOIN costs c ON c.workspace_id = m.workspace_id AND c.id = m.cost_id
                 WHERE m.workspace_id = {workspace_id} AND m.place_id = {place_id} AND m.state = 'counted'
                   AND m.why <> 'start' AND m.day < {first_day}
                 ORDER BY m.day, m.created_at, m.id
                 LIMIT 1"
            )
            .select_one_as()
            .await?;
            match earliest {
                Some((day, what, amount)) => {
                    let closed = PeriodCloseService::closed_through(workspace_id).await?;
                    let line = format!("{what} {} on {day} in {}", amount.normalized(), place.name);
                    Err(laravel::Error::msg(before_this_first_day(&line, day, closed)))
                }
                None => Ok(()),
            }
        }
    }
}

fn record(shop_id: Uuid, first_day: Date, words: &str) -> Record<'static> {
    Record {
        kind: "start",
        id: shop_id,
        day: first_day,
        entry_day: None,
        words: words.into(),
        keeps: &[],
    }
}

pub(crate) struct StartPlan {
    shop: Shop,
    first_day: Date,
    currency: String,
    closed_month: Option<String>,
    next_version: i32,
    /// The books show these first numbers already, so the save posts nothing.
    is_written: bool,
    /// The save that this change replaces.
    standing: Option<LastSave>,
    takes_back: Vec<PlannedLine>,
    not_known_yet: Vec<String>,
    places: Vec<(ShopPlace, Decimal)>,
    owed_to_us: Vec<(Person, Decimal)>,
    we_owe: Vec<(Person, String, Decimal)>,
    people: People,
    lines: Vec<(LineAccount, Option<Person>, Decimal)>,
}

impl StartPlan {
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
        let new_lines = if self.is_written { &[][..] } else { &self.lines };
        let lines: Vec<Value> = new_lines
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
            "start_now": self.standing.as_ref().map(|standing| json!({ "receipt": standing.id })),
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
                entry_day: None,
            }],
        )
        .await?;
        let before = self.standing.map(|LastSave { version, blanks, .. }| {
            json!({ "version": version, "first_day": blanks["first_day"], "blanks": blanks })
        });
        Ok(Written {
            before,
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
    /// holds all of them. The price is that an older version is typed again.
    pub async fn of(workspace_id: Uuid, receipt: &Receipt) -> laravel::Result<Self> {
        let saved = saved_record(receipt)?;
        let shop_id = saved.id;
        assert_no_day_is_saved(workspace_id, shop_id).await?;
        let start = Start::of(workspace_id, shop_id)
            .await?
            .filter(|start| start.version == saved.version)
            .ok_or_else(|| laravel::Error::msg("Something newer changed the first numbers. Take that back first."))?;
        evening::assert_can_be_written_again(workspace_id, start.first_day, "the first numbers").await?;
        let people = owed_at_the_start(workspace_id, shop_id).await?;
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
