//! What a shop has on its first day: the money in each place, who owes it, what it owes, and deposits.

use std::collections::BTreeSet;

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::books::{self, Part, Record, TakeBackLine};
use super::door::{Plan, Save, Work, Written, closed_month};
use super::evening::{
    self, CUSTOMER_DEPOSITS, FIRST_DAY, LineAccount, People, Person, Without, assert_nobody_paid_too_much, saved_record,
};
use super::kinds::{Blanks, NeedsBlank, Who, name_key};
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
    owed_to_us: Vec<SentLine>,
    we_owe: Vec<SentLine>,
    deposits: Vec<SentLine>,
}

/// A line of a person. Only what the shop owes says what it was for.
struct SentLine {
    who: Who,
    what: String,
    amount: Option<Decimal>,
}

/// The first numbers of a shop that stand now, as the record of their receipt keeps them.
#[derive(Deserialize)]
pub(super) struct Start {
    pub version: i32,
    pub first_day: Date,
    places: Vec<StartPlace>,
    owed_to_us: Vec<StartLine>,
    we_owe: Vec<StartLine>,
    deposits: Vec<StartLine>,
}

#[derive(Serialize, Deserialize)]
struct StartPlace {
    place: Uuid,
    amount: Option<Decimal>,
}

#[derive(Serialize, Deserialize)]
struct StartLine {
    /// The ID, or the name of a person who is not added while the amount is not known.
    person: String,
    what: String,
    amount: Option<Decimal>,
}

impl Start {
    /// Decided: the record of the receipt holds all numbers that stand, also those that were left out of a change or are
    /// not known yet, so no table repeats them. The price is that they are read from the last receipt.
    pub async fn of(workspace_id: Uuid, shop_id: Uuid) -> laravel::Result<Option<Self>> {
        match last_receipt(workspace_id, shop_id).await? {
            Some((action, _, record)) if action == "start.numbers" => Ok(Some(serde_json::from_value(record)?)),
            Some(_) | None => Ok(None),
        }
    }

    /// The first number of this place, or nothing when it is not known yet.
    pub fn amount_in(&self, place_id: Uuid) -> Option<Decimal> {
        let line = self.places.iter().find(|line| line.place == place_id)?;
        line.amount.clone()
    }
}

/// The action, the version and the record of the last save or Undo of the first numbers of this shop.
async fn last_receipt(workspace_id: Uuid, shop_id: Uuid) -> laravel::Result<Option<(String, i32, Value)>> {
    db::query!(
        "SELECT r.action, (saved.record->>'version')::integer, saved.record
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
        let of_people = |lines: &[Blanks]| {
            let lines = lines.iter().map(|line| SentLine {
                who: line.who("person").expect("a needed blank"),
                what: line.words("what").unwrap_or_default(),
                amount: line.money("amount"),
            });
            lines.collect()
        };
        let owed_to_us = of_people(above_zero("owed_to_us"));
        let deposits = of_people(above_zero("deposits"));
        let we_owe = of_people(above_zero("we_owe"));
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
        let shop = open_shop(workspace_id, self.shop_id).await?;
        if self.first_day > evening::shop_today(&timezone, &shop) {
            return Err(laravel::Error::msg("This day is after today."));
        }
        if self.first_day < FIRST_DAY {
            return Err(laravel::Error::msg("This day is too long ago. Check the year."));
        }
        let old = Start::of(workspace_id, shop.id).await?;
        let closed_month = self.closed_month(workspace_id, old.as_ref()).await?;
        let mut people = People::of(workspace_id).await?;
        let numbers = match (SavedDays::of(workspace_id, shop.id).await?, &old) {
            (Some(_), Some(old)) => self.under_saved_days(workspace_id, &shop, old, &mut people).await?,
            (Some(saved), None) => {
                let numbers = self.as_sent(workspace_id, &shop, &mut people).await?;
                saved.assert_first_numbers_fit(self.first_day, &numbers)?;
                assert_nothing_before(workspace_id, self.first_day, &numbers).await?;
                numbers
            }
            (None, _) => {
                let numbers = self.as_sent(workspace_id, &shop, &mut people).await?;
                assert_nothing_before(workspace_id, self.first_day, &numbers).await?;
                self.assert_debts_cover_payments(workspace_id, shop.id, &numbers)
                    .await?;
                numbers
            }
        };
        for (place, amount) in &numbers.places {
            if amount.is_some() {
                assert_no_other_start(workspace_id, shop.id, place).await?;
            }
        }
        let not_known_yet = numbers.not_known_yet();

        let mut lines = Vec::new();
        for (place, amount) in numbers.known_places() {
            let account = LineAccount::of_place(workspace_id, place).await?;
            lines.push((account, None, amount.clone()));
        }
        for (person, _, amount) in known(&numbers.owed_to_us) {
            let account = LineAccount::mapped(workspace_id, "accounts_receivable").await?;
            lines.push((account, Some(person.clone()), amount.clone()));
        }
        for (person, _, amount) in known(&numbers.we_owe) {
            let account = LineAccount::mapped(workspace_id, "accounts_payable").await?;
            lines.push((account, Some(person.clone()), -amount));
        }
        for (person, _, amount) in known(&numbers.deposits) {
            let account = LineAccount::when_needed(workspace_id, &CUSTOMER_DEPOSITS).await?;
            lines.push((account, Some(person.clone()), -amount));
        }
        // What is left when everything that is owed is taken off belongs to the owner.
        let capital: Decimal = lines.iter().map(|(.., amount)| amount).sum();
        lines.push((LineAccount::mapped(workspace_id, "owner_equity").await?, None, -capital));
        lines.retain(|(.., amount)| !amount.is_zero());

        Ok(StartPlan {
            first_day: self.first_day,
            takes_back: books::take_back_lines(workspace_id, &record(shop.id, self.first_day, "")).await?,
            next_version: last_receipt(workspace_id, shop.id)
                .await?
                .map_or(1, |(_, version, _)| version + 1),
            closed_month,
            shop,
            currency,
            not_known_yet,
            numbers,
            people,
            lines,
        })
    }
}

/// All first numbers of a shop, with those that are not known yet.
struct Numbers {
    places: Vec<(ShopPlace, Option<Decimal>)>,
    owed_to_us: Vec<PersonLine>,
    we_owe: Vec<PersonLine>,
    deposits: Vec<PersonLine>,
}

#[derive(Clone)]
struct PersonLine {
    person: Person,
    what: String,
    amount: Option<Decimal>,
}

impl PersonLine {
    fn is_same_as(&self, other: &Self) -> bool {
        self.person.id == other.person.id
            && name_key(&self.what) == name_key(&other.what)
            && self.amount == other.amount
    }
}

/// The lines with an amount: the person, what it was for, and the amount.
fn known(lines: &[PersonLine]) -> impl Iterator<Item = (&Person, &str, &Decimal)> {
    let known = |line: &PersonLine| line.amount.is_some();
    lines.iter().filter(move |line| known(line)).map(|line| {
        (
            &line.person,
            line.what.as_str(),
            line.amount.as_ref().expect("a known amount"),
        )
    })
}

impl Numbers {
    fn known_places(&self) -> impl Iterator<Item = (&ShopPlace, &Decimal)> {
        self.places
            .iter()
            .filter_map(|(place, amount)| Some((place, amount.as_ref()?)))
    }

    fn not_known_yet(&self) -> Vec<String> {
        let places = self.places.iter().filter(|(_, amount)| amount.is_none());
        let people = self.owed_to_us.iter().chain(&self.we_owe).chain(&self.deposits);
        let people = people.filter(|line| line.amount.is_none());
        places
            .map(|(place, _)| place.name.clone())
            .chain(people.map(|line| line.person.name.clone()))
            .collect()
    }

    /// For the record of the receipt.
    fn kept(&self) -> Value {
        let people = |lines: &[PersonLine]| -> Vec<StartLine> {
            let kept = lines.iter().map(|PersonLine { person, what, amount }| StartLine {
                person: if person.is_new && amount.is_none() {
                    person.name.clone()
                } else {
                    person.id.to_string()
                },
                what: what.clone(),
                amount: amount.clone(),
            });
            kept.collect()
        };
        let places = self.places.iter().map(|(place, amount)| StartPlace {
            place: place.id,
            amount: amount.clone(),
        });
        json!({
            "places": places.collect::<Vec<_>>(),
            "owed_to_us": people(&self.owed_to_us),
            "we_owe": people(&self.we_owe),
            "deposits": people(&self.deposits),
        })
    }
}

/// The saved days of a shop, when there are any.
struct SavedDays {
    first: Date,
    counted_a_drawer: bool,
}

const DAYS_ARE_SAVED: &str = "Days are saved with these numbers. Take the days back first, last one first.";

impl SavedDays {
    async fn of(workspace_id: Uuid, shop_id: Uuid) -> laravel::Result<Option<Self>> {
        let days: Option<(Option<Date>, Option<bool>)> = db::query!(
            "SELECT MIN(day), bool_or(start_amount IS NOT NULL) FROM shop_days
             WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND state = 'saved'"
        )
        .select_one_as()
        .await?;
        Ok(days.and_then(|(first, counted)| {
            Some(Self {
                first: first?,
                counted_a_drawer: counted.unwrap_or(false),
            })
        }))
    }

    /// Decided: the first numbers may come after saved days, but not from a later day, and without a number for a drawer
    /// that was counted already. The price is that such a drawer is known only when the days are taken back.
    fn assert_first_numbers_fit(&self, first_day: Date, numbers: &Numbers) -> laravel::Result<()> {
        if first_day > self.first {
            return Err(laravel::Error::msg(format!(
                "{} is saved already. The first day can not be after it.",
                self.first
            )));
        }
        if self.counted_a_drawer && numbers.known_places().any(|(place, _)| place.shop_id.is_some()) {
            return Err(laravel::Error::msg(DAYS_ARE_SAVED));
        }
        Ok(())
    }
}

/// Decided: the money of a place begins on the first day, so nothing may stand there before it, or it would count twice.
/// The price is that such a line is taken back first, or the first day is earlier.
async fn assert_nothing_before(workspace_id: Uuid, first_day: Date, numbers: &Numbers) -> laravel::Result<()> {
    let mut earliest: Option<(Date, String, Decimal)> = None;
    for (place, _) in &numbers.places {
        let place_id = place.id;
        let line: Option<(Date, String, Decimal)> = db::query!(
            "SELECT m.day, COALESCE(c.what, 'Money'), m.amount FROM money_lines m
             LEFT JOIN costs c ON c.workspace_id = m.workspace_id AND c.id = m.cost_id
             WHERE m.workspace_id = {workspace_id} AND m.place_id = {place_id} AND m.state = 'counted'
               AND m.why <> 'start' AND m.day < {first_day}
             ORDER BY m.day, m.created_at, m.id
             LIMIT 1"
        )
        .select_one_as()
        .await?;
        if let Some(line) = line
            && earliest.as_ref().is_none_or(|(day, ..)| line.0 < *day)
        {
            earliest = Some(line);
        }
    }
    match earliest {
        Some((day, what, amount)) => Err(laravel::Error::msg(format!(
            "{what} {} on {day} is before this first day. Pick an earlier first day, or take that back first.",
            amount.normalized()
        ))),
        None => Ok(()),
    }
}

impl StartNumbers {
    async fn as_sent(&self, workspace_id: Uuid, shop: &Shop, people: &mut People) -> laravel::Result<Numbers> {
        let mut places = Vec::new();
        for (place_id, amount) in &self.places {
            places.push((evening::place_of(workspace_id, shop, *place_id).await?, amount.clone()));
        }
        Ok(Numbers {
            places,
            owed_to_us: found(&self.owed_to_us, people)?,
            we_owe: found(&self.we_owe, people)?,
            deposits: found(&self.deposits, people)?,
        })
    }

    /// Decided: under a saved day only the amounts of the box, GCash and the bank can change. Everything else has to be
    /// sent as it stands or left out, because the saved days stand on it. The price is that the days are taken back first.
    async fn under_saved_days(
        &self,
        workspace_id: Uuid,
        shop: &Shop,
        old: &Start,
        people: &mut People,
    ) -> laravel::Result<Numbers> {
        let refusal = || laravel::Error::msg(DAYS_ARE_SAVED);
        if self.first_day != old.first_day {
            return Err(refusal());
        }
        let mut places = Vec::new();
        for StartPlace { place, amount } in &old.places {
            places.push((evening::standing_place(workspace_id, *place).await?, amount.clone()));
        }
        for (place_id, amount) in &self.places {
            let standing = places.iter().position(|(place, _)| place.id == *place_id);
            let stands = standing.and_then(|position| places[position].1.clone());
            if standing.is_some() && stands == *amount {
                continue;
            }
            let place = evening::place_of(workspace_id, shop, *place_id).await?;
            if place.shop_id.is_some() && stands != *amount {
                return Err(refusal());
            }
            match standing {
                Some(position) => places[position].1.clone_from(amount),
                None => places.push((place, amount.clone())),
            }
        }
        let mut stands = |sent: &[SentLine], old: &[StartLine]| -> laravel::Result<Vec<PersonLine>> {
            let mut standing = Vec::new();
            for StartLine { person, what, amount } in old {
                let who = person.parse().map_or_else(|_| Who::Named(person.clone()), Who::Known);
                standing.push(PersonLine {
                    person: people.standing(&who)?,
                    what: what.clone(),
                    amount: amount.clone(),
                });
            }
            let mut not_sent = standing.clone();
            for SentLine { who, what, amount } in sent {
                let line = PersonLine {
                    person: people.standing(who)?,
                    what: what.clone(),
                    amount: amount.clone(),
                };
                let same = not_sent.iter().position(|other| other.is_same_as(&line));
                not_sent.swap_remove(same.ok_or_else(refusal)?);
            }
            Ok(standing)
        };
        Ok(Numbers {
            places,
            owed_to_us: stands(&self.owed_to_us, &old.owed_to_us)?,
            we_owe: stands(&self.we_owe, &old.we_owe)?,
            deposits: stands(&self.deposits, &old.deposits)?,
        })
    }

    /// A debt of these first numbers can be paid in another shop.
    async fn assert_debts_cover_payments(
        &self,
        workspace_id: Uuid,
        shop_id: Uuid,
        numbers: &Numbers,
    ) -> laravel::Result<()> {
        let owed: Vec<(Uuid, Date, Decimal)> = known(&numbers.owed_to_us)
            .map(|(person, _, amount)| (person.id, self.first_day, amount.clone()))
            .collect();
        let people = owed_at_the_start(workspace_id, shop_id).await?;
        assert_nobody_paid_too_much(workspace_id, &people, Without::StartOf(shop_id), &owed).await
    }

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

fn found(lines: &[SentLine], people: &mut People) -> laravel::Result<Vec<PersonLine>> {
    let lines = lines.iter().map(|SentLine { who, what, amount }| {
        Ok(PersonLine {
            person: people.find(who)?,
            what: what.clone(),
            amount: amount.clone(),
        })
    });
    lines.collect()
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

/// Decided: a place that shops share has one first number in the business, also when it is 0, so that its money is not
/// counted twice. The price is that the second shop leaves the box, GCash and the bank out.
async fn assert_no_other_start(workspace_id: Uuid, shop_id: Uuid, place: &ShopPlace) -> laravel::Result<()> {
    let others: Vec<(Uuid, String)> = db::query!(
        "SELECT id, name FROM shops WHERE workspace_id = {workspace_id} AND id <> {shop_id} ORDER BY name, id"
    )
    .select_as()
    .await?;
    for (other_id, name) in others {
        let start = Start::of(workspace_id, other_id).await?;
        if start.is_some_and(|start| start.amount_in(place.id).is_some()) {
            return Err(laravel::Error::msg(format!(
                "{} has its first number already, with {name}. Leave it out here.",
                place.name
            )));
        }
    }
    Ok(())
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
    numbers: Numbers,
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
        for (place, amount) in self.numbers.known_places().filter(|(_, amount)| !amount.is_zero()) {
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
        for (person, _, amount) in known(&self.numbers.owed_to_us) {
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
        for (person, what, amount) in known(&self.numbers.we_owe) {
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
        let mut kept = self.numbers.kept();
        kept["type"] = json!("start");
        kept["id"] = json!(self.shop.id);
        kept["version"] = json!(self.next_version);
        kept["entries"] = json!(entries.len());
        kept["first_day"] = json!(self.first_day);
        Ok(Written {
            before: None,
            records: json!([kept]),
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
