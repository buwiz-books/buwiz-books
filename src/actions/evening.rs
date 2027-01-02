//! What the first numbers and the closing of a day look up and hold in the same way: the row of a day, the places of a
//! shop, its people, what they owe, and the accounts of the lines.

use std::collections::{BTreeMap, BTreeSet};

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::time::Timestamp;
use laravel::time::civil::{Date, Time};
use serde::Deserialize;
use serde_json::{Value, json};

use super::books::PlannedLine;
use super::cost_words::CostAccount;
use super::day_close::assert_day_of_shop;
use super::door::{Answer, DayToFix};
use super::kinds::{Who, name_key};
use super::receipts::{self, Receipt};
use super::start_numbers::Start;
use crate::accounting::CategoryMappingService;
use crate::accounting::PeriodCloseService;
use crate::accounting::accounts_service::MappedAccount;
use crate::accounting::date_in_timezone;
use crate::lock_order::{lock_financial_account_scopes, lock_party_reference_creation, lock_workspace_no_key_update};
use crate::models::{PlaceKind, Shop, ShopDay, ShopPlace};

/// The first day that a card takes. An earlier one is a typing mistake in the year.
pub(super) const FIRST_DAY: Date = Date::constant(2000, 1, 1);

pub(super) const CUSTOMER_DEPOSITS: MappedAccount = MappedAccount {
    source_key: "customer_deposits",
    name: "Customer Deposits",
    account_type: "liability",
    subtype: "customer_deposits",
    first_number: 20200,
};

/// IDs as one value for `string_to_array`.
pub(super) fn in_one(ids: &[Uuid]) -> String {
    let ids: Vec<String> = ids.iter().map(Uuid::to_string).collect();
    ids.join(",")
}

pub(super) async fn hold_shop(workspace_id: Uuid, shop_id: Uuid) -> laravel::Result<()> {
    db::query!("SELECT id FROM shops WHERE workspace_id = {workspace_id} AND id = {shop_id} FOR NO KEY UPDATE")
        .statement()
        .await?;
    Ok(())
}

/// The day of a shop at this moment. Until `day_ends_at` it is still the day before.
///
/// Decided: every card of a shop takes "today" from here, so that a cost, the first numbers and the closing agree on it
/// after midnight. The price is that the calendar is a day ahead until the day of the shop ends.
pub(super) fn shop_today(timezone: &str, shop: &Shop) -> Date {
    shop_day_at(laravel::now().timestamp(), timezone, shop.day_ends_at)
}

/// The day that `shop_today` is at this moment.
pub(crate) fn shop_day_at(now: Timestamp, timezone: &str, day_ends_at: Time) -> Date {
    let calendar_day = date_in_timezone(now, timezone);
    // The same time zone as for the calendar day: UTC when the one of the business is unknown.
    let local = now.in_tz(timezone.trim()).or_else(|_| now.in_tz("UTC"));
    if local.is_ok_and(|local| local.time() < day_ends_at) {
        calendar_day.yesterday().unwrap_or(calendar_day)
    } else {
        calendar_day
    }
}

/// Whether the cards of an evening take this day of the shop.
pub(crate) async fn takes_day(workspace_id: Uuid, timezone: &str, shop: &Shop, day: Date) -> laravel::Result<bool> {
    let start = Start::of(workspace_id, shop.id).await?;
    Ok(assert_day_of_shop(day, timezone, shop, start.as_ref()).is_ok())
}

/// What `shop_today` is now, and the seconds until it changes, rounded up.
pub(crate) fn shop_today_and_its_end(timezone: &str, shop: &Shop) -> (Date, u64) {
    let today = shop_today(timezone, shop);
    let tomorrow = today.tomorrow().expect("a day follows the day of a clock");
    let end = start_of_day(tomorrow, shop.day_ends_at, timezone);
    let left = end.as_millisecond() - laravel::now().timestamp().as_millisecond();
    (today, left.max(0).unsigned_abs().div_ceil(1000))
}

/// The moment when this day takes the place of the day before, which ends at `day_ends_at`.
pub(crate) fn start_of_day(day: Date, day_ends_at: Time, timezone: &str) -> Timestamp {
    let start = day.to_datetime(day_ends_at);
    // The same time zone as for `shop_today`.
    start
        .in_tz(timezone.trim())
        .or_else(|_| start.in_tz("UTC"))
        .expect("UTC is a time zone")
        .timestamp()
}

/// The first and the last saved day of this shop from `from` on that counted its drawer.
async fn days_that_counted(workspace_id: Uuid, shop_id: Uuid, from: Date) -> laravel::Result<Option<(Date, Date)>> {
    let days: Option<(Option<Date>, Option<Date>)> = db::query!(
        "SELECT MIN(day), MAX(day) FROM shop_days
         WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND state = 'saved' AND day >= {from}
           AND counted_amount IS NOT NULL"
    )
    .select_one_as()
    .await?;
    Ok(days.and_then(|(first, last)| first.zip(last)))
}

/// Decided: a fix of a day and its Undo change what is in the drawer only while no later saved day counted it, by the same
/// rule as for a cost. Any other fix is free. The price is that such a fix takes the later days back first.
pub(super) async fn assert_drawer_may_move(
    workspace_id: Uuid,
    shop_id: Uuid,
    day: Date,
    lines: &[(PlannedLine, CostAccount)],
) -> laravel::Result<()> {
    let drawer: Option<Uuid> = db::query!(
        "SELECT account_id FROM financial_accounts WHERE workspace_id = {workspace_id} AND shop_id = {shop_id}"
    )
    .scalar()
    .await?;
    let of_the_drawer = lines.iter().filter(|(line, _)| Some(line.account_id) == drawer);
    let moves_by: Decimal = of_the_drawer.map(|(line, _)| &line.amount).sum();
    let Ok(from) = day.tomorrow() else {
        return Ok(());
    };
    if moves_by.is_zero() {
        return Ok(());
    }
    let Some((next, last)) = days_that_counted(workspace_id, shop_id, from).await? else {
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

/// Decided: a drawer moves only after the last saved day that counted it, because each such day stands on what was in it
/// before. The price is that a forgotten cost goes through a fix of the day. Other places are not in that count.
pub(super) async fn assert_drawer_is_open(
    workspace_id: Uuid,
    shop_id: Uuid,
    day: Date,
    day_is_saved: &'static str,
) -> laravel::Result<()> {
    match days_that_counted(workspace_id, shop_id, day).await? {
        None => Ok(()),
        Some((saved, _)) if saved == day => Err(Answer::Refused {
            why: day_is_saved.into(),
            receipt: None,
            fix_day: Some(DayToFix { shop: shop_id, day }),
        }
        .into()),
        Some(_) => Err(laravel::Error::msg("A later day is saved. Take the days back first.")),
    }
}

/// Whether this place is a drawer of this shop, so that the evening counts it.
pub(super) async fn is_drawer_of(workspace_id: Uuid, place_id: Uuid, shop_id: Uuid) -> laravel::Result<bool> {
    let found: Option<i64> = db::query!(
        "SELECT 1::BIGINT FROM financial_accounts
         WHERE workspace_id = {workspace_id} AND id = {place_id} AND shop_id = {shop_id}"
    )
    .scalar()
    .await?;
    Ok(found.is_some())
}

/// Refuses to take back what was saved for a day in the closed books.
///
/// Decided: this is refused and not asked, because what is taken back must be written again for the same day, and nothing
/// new is written into closed books. The price: a wrong day there waits until the bookkeeper opens them.
pub(super) async fn assert_can_be_written_again(workspace_id: Uuid, day: Date, what: &str) -> laravel::Result<()> {
    match PeriodCloseService::closed_through(workspace_id).await? {
        Some(closed) if day <= closed => Err(laravel::Error::msg(format!(
            "The books are closed until {closed}. Open them first, then take {what} back."
        ))),
        _ => Ok(()),
    }
}

/// Makes the row of a day when it is not there yet, and holds it. An answer that is not done rolls the row back.
pub(super) async fn hold_day(workspace_id: Uuid, shop_id: Uuid, day: Date) -> laravel::Result<()> {
    let id = str::uuid();
    db::query!(
        "INSERT INTO shop_days (id, workspace_id, shop_id, day)
         SELECT {id}::uuid, workspace_id, id, {day}::date FROM shops
         WHERE workspace_id = {workspace_id} AND id = {shop_id}
         ON CONFLICT (workspace_id, shop_id, day) DO NOTHING"
    )
    .insert()
    .await?;
    db::query!(
        "SELECT id FROM shop_days
         WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND day = {day}
         FOR UPDATE"
    )
    .statement()
    .await?;
    Ok(())
}

pub(super) async fn saved_day(workspace_id: Uuid, shop_id: Uuid, day: Date) -> laravel::Result<Option<ShopDay>> {
    let row = row_of_day(workspace_id, shop_id, day).await?;
    Ok(row.filter(|row| row.state == "saved"))
}

/// The row of a day in any state. A day that nobody has touched has none.
pub(super) async fn row_of_day(workspace_id: Uuid, shop_id: Uuid, day: Date) -> laravel::Result<Option<ShopDay>> {
    db::query!(
        "SELECT id, workspace_id, shop_id, day, state, start_amount, counted_amount, should_be, said_total, gap,
                gap_answer, stays_for_tomorrow, sure, saved_by, saved_at, rev, created_at, updated_at
         FROM shop_days
         WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND day = {day}"
    )
    .select_one_as()
    .await
}

/// The version whose content a record has now. That is its last version, or the older one that an Undo brought back.
///
/// Decided: an Undo of a fix makes a new version that says which one it brought back, because a version of a part has one
/// new entry. The price is that the receipt of the last version is looked up before an older receipt is taken back.
pub(super) async fn version_that_counts(
    workspace_id: Uuid,
    record_type: &str,
    record_id: Uuid,
    rev: i32,
) -> laravel::Result<i32> {
    let brought_back: Option<Option<i32>> = db::query!(
        "SELECT (saved.record->>'brings_back')::integer FROM action_receipts r
         CROSS JOIN LATERAL jsonb_array_elements(r.records) saved(record)
         WHERE r.workspace_id = {workspace_id} AND r.action = 'undo' AND saved.record->>'type' = {record_type}
           AND saved.record->>'id' = {record_id}::uuid::text AND (saved.record->>'version')::integer = {rev}"
    )
    .scalar()
    .await?;
    Ok(brought_back.flatten().unwrap_or(rev))
}

/// The receipt of what a saved day holds now.
pub(super) async fn receipt_of(workspace_id: Uuid, day: &ShopDay) -> laravel::Result<Option<Receipt>> {
    match receipt_that_counts(workspace_id, "shop_day", day.id, day.rev).await? {
        Some(id) => receipts::with_id(workspace_id, id).await,
        None => Ok(None),
    }
}

/// The receipt that saved what a record has now.
async fn receipt_that_counts(
    workspace_id: Uuid,
    record_type: &str,
    record_id: Uuid,
    rev: i32,
) -> laravel::Result<Option<Uuid>> {
    let version = version_that_counts(workspace_id, record_type, record_id, rev).await?;
    db::query!(
        "SELECT r.id FROM action_receipts r
         CROSS JOIN LATERAL jsonb_array_elements(r.records) saved(record)
         WHERE r.workspace_id = {workspace_id} AND r.action <> 'undo' AND saved.record->>'type' = {record_type}
           AND saved.record->>'id' = {record_id}::uuid::text AND (saved.record->>'version')::integer = {version}"
    )
    .scalar()
    .await
}

/// The receipt that an Undo of this entry takes now. None for an entry that no card wrote, and for one that is taken back
/// or takes another one back.
///
/// Decided: a debt from before goes by the receipt of its day, because a day is taken back with its debts. The price is
/// that the button on its entry takes the whole closing or fix back. A cost that an older fix changed has none, until the
/// newer fix is taken back.
pub(crate) async fn receipt_for_undo(workspace_id: Uuid, journal_id: Uuid) -> laravel::Result<Option<Uuid>> {
    let record: Option<(String, Uuid)> = db::query!(
        "SELECT CASE WHEN s.shop_day_id IS NULL THEN source.record_type ELSE 'shop_day' END,
                COALESCE(s.shop_day_id, source.record_id)
         FROM entry_sources source
         JOIN journal_headers h ON h.workspace_id = source.workspace_id AND h.id = source.journal_id
         LEFT JOIN sales s
             ON s.workspace_id = source.workspace_id AND s.id = source.record_id AND source.record_type = 'sale'
         WHERE source.workspace_id = {workspace_id} AND source.journal_id = {journal_id} AND NOT source.takes_back
           AND h.reversed_by_journal_id IS NULL"
    )
    .select_one_as()
    .await?;
    let Some((record_type, record_id)) = record else {
        return Ok(None);
    };
    let Some(receipt_id) = newest_receipt_that_counts(workspace_id, &record_type, record_id).await? else {
        return Ok(None);
    };
    let fixed_day: Option<Uuid> = db::query!(
        "SELECT (saved.record->>'id')::uuid FROM action_receipts r
         CROSS JOIN LATERAL jsonb_array_elements(r.records) saved(record)
         WHERE r.workspace_id = {workspace_id} AND r.id = {receipt_id} AND r.action = 'day.fix'
           AND saved.record->>'type' = 'shop_day'"
    )
    .scalar()
    .await?;
    let stands = match fixed_day {
        Some(day_id) => newest_receipt_that_counts(workspace_id, "shop_day", day_id).await? == Some(receipt_id),
        None => true,
    };
    Ok(stands.then_some(receipt_id))
}

/// The receipt that saved what the newest version of a record has.
async fn newest_receipt_that_counts(
    workspace_id: Uuid,
    record_type: &str,
    record_id: Uuid,
) -> laravel::Result<Option<Uuid>> {
    let rev: Option<Option<i32>> = db::query!(
        "SELECT MAX((saved.record->>'version')::integer) FROM action_receipts r
         CROSS JOIN LATERAL jsonb_array_elements(r.records) saved(record)
         WHERE r.workspace_id = {workspace_id} AND saved.record->>'type' = {record_type}
           AND saved.record->>'id' = {record_id}::uuid::text"
    )
    .scalar()
    .await?;
    match rev.flatten() {
        Some(rev) => receipt_that_counts(workspace_id, record_type, record_id, rev).await,
        None => Ok(None),
    }
}

/// Takes the tokens of these places, the workspace row and the token for new people, in this order.
///
/// Decided: the workspace row is always taken as a mutex, because an evening can make an account and reads what a person
/// owes in every shop. The price is that other entries of the business wait while an evening is saved.
pub(super) async fn hold_books(workspace_id: Uuid, place_ids: impl IntoIterator<Item = Uuid>) -> laravel::Result<()> {
    lock_financial_account_scopes(workspace_id, place_ids).await?;
    lock_workspace_no_key_update(workspace_id).await?;
    lock_party_reference_creation(workspace_id).await
}

/// A record that a receipt saved, as the receipt names it.
#[derive(Deserialize)]
pub(super) struct SavedRecord {
    pub id: Uuid,
    pub version: i32,
}

/// The first record of a receipt, which is what its action is about.
pub(super) fn saved_record(receipt: &Receipt) -> laravel::Result<SavedRecord> {
    let records: Vec<SavedRecord> = serde_json::from_value(receipt.records.clone())?;
    records
        .into_iter()
        .next()
        .ok_or_else(|| laravel::Error::msg("This receipt has no records."))
}

/// The currency and the time zone of the business.
pub(super) async fn business(workspace_id: Uuid) -> laravel::Result<(String, String)> {
    db::query!("SELECT functional_currency, timezone FROM workspaces WHERE id = {workspace_id}")
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Workspace not found"))
}

/// A place of this business, as it is now.
#[derive(db::FromRow)]
struct FoundPlace {
    account_id: Uuid,
    name: String,
    account_kind: String,
    shop_id: Option<Uuid>,
    is_active: bool,
    has_the_currency: bool,
}

/// A place of this business in its currency, and whether it is active.
async fn find_place(workspace_id: Uuid, place_id: Uuid) -> laravel::Result<(ShopPlace, bool)> {
    let found: FoundPlace = db::query!(
        "SELECT p.account_id, p.name, p.account_kind, p.shop_id, p.is_active,
                p.currency_code = w.functional_currency AS has_the_currency
         FROM financial_accounts p
         JOIN workspaces w ON w.id = p.workspace_id
         WHERE p.workspace_id = {workspace_id} AND p.id = {place_id}"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("This place of money is not in this business."))?;
    if !found.has_the_currency {
        return Err(laravel::Error::msg(format!(
            "{} holds another currency than this business. Choose another place.",
            found.name
        )));
    }
    let place = ShopPlace {
        id: place_id,
        account_id: found.account_id,
        name: found.name,
        account_kind: found.account_kind,
        shop_id: found.shop_id,
    };
    Ok((place, found.is_active))
}

/// A place that a saved day has already. It stays valid when it is not active any more, or is no drawer of the shop now.
pub(super) async fn place_as_saved(workspace_id: Uuid, place_id: Uuid) -> laravel::Result<ShopPlace> {
    let (place, _) = find_place(workspace_id, place_id).await?;
    Ok(place)
}

/// A place that this shop can use, by the same rule as for a cost: open, in the currency of the business, and not a
/// drawer except the one that the shop has now.
pub(super) async fn place_of(
    workspace_id: Uuid,
    shop_id: Uuid,
    drawer_id: Option<Uuid>,
    place_id: Uuid,
) -> laravel::Result<ShopPlace> {
    let (place, is_active) = find_place(workspace_id, place_id).await?;
    if !is_active {
        return Err(laravel::Error::msg(format!(
            "{} is not active. Activate it first, or choose another place.",
            place.name
        )));
    }
    if place.shop_id.is_some_and(|of_shop| of_shop != shop_id) {
        return Err(laravel::Error::msg(format!(
            "{} is the drawer of another shop.",
            place.name
        )));
    }
    if place.shop_id.is_some() && drawer_id != Some(place.id) {
        return Err(laravel::Error::msg(format!(
            "{} is not the drawer of this shop now.",
            place.name
        )));
    }
    Ok(place)
}

/// Refuses a place where no money can come in. Money is cash, in a wallet or in a bank account.
pub(super) fn assert_holds_money(place: &ShopPlace) -> laravel::Result<()> {
    let name = &place.name;
    match place.account_kind.parse()? {
        PlaceKind::Bank | PlaceKind::Cash | PlaceKind::Ewallet => Ok(()),
        PlaceKind::CreditCard => Err(laravel::Error::msg(format!(
            "{name} is a debt, not a place of money. Leave it out."
        ))),
        PlaceKind::Other => Err(laravel::Error::msg(format!(
            "{name} is not cash, a wallet or a bank account. Leave it out."
        ))),
    }
}

#[derive(Debug, Clone)]
pub(super) struct Person {
    pub id: Uuid,
    pub name: String,
    pub is_new: bool,
}

impl Person {
    /// The name of this person in an answer to a question. A new person has no ID that a second call would find.
    pub fn key(&self) -> String {
        if self.is_new {
            name_key(&self.name)
        } else {
            self.id.to_string()
        }
    }

    /// For what a person sees and for the hash of it, so without the ID of a new person.
    pub fn shown(&self) -> Value {
        json!({ "id": (!self.is_new).then_some(self.id), "name": self.name, "is_new": self.is_new })
    }
}

/// The people of a business, and those that this save would add.
pub(super) struct People {
    all: Vec<Person>,
}

impl People {
    pub async fn of(workspace_id: Uuid) -> laravel::Result<Self> {
        let known: Vec<(Uuid, String)> =
            db::query!("SELECT id, name FROM parties WHERE workspace_id = {workspace_id} AND is_active")
                .select_as()
                .await?;
        let all = known.into_iter().map(|(id, name)| Person {
            id,
            name,
            is_new: false,
        });
        Ok(Self { all: all.collect() })
    }

    /// Adds people of a saved day who are not active any more, so that the rest of that day can be fixed.
    pub fn know(&mut self, people: &[(Uuid, String)]) {
        for (id, name) in people {
            if self.all.iter().all(|person| person.id != *id) {
                self.all.push(Person {
                    id: *id,
                    name: name.clone(),
                    is_new: false,
                });
            }
        }
    }

    /// Decided: a typed name is the person whose name looks the same, by the rule of the door for names, and else a new
    /// person. When two people have it, it is refused. The price is that a second Tess needs another name.
    pub fn find(&mut self, who: &Who) -> laravel::Result<Person> {
        let name = match who {
            Who::Known(id) => {
                let person = self.all.iter().find(|person| person.id == *id);
                return person
                    .cloned()
                    .ok_or_else(|| laravel::Error::msg("A person is not in this business."));
            }
            Who::Named(name) => name,
        };
        let same: Vec<&Person> = self
            .all
            .iter()
            .filter(|person| name_key(&person.name) == name_key(name))
            .collect();
        match same.as_slice() {
            [person] => Ok((*person).clone()),
            [] => {
                let person = Person {
                    id: str::uuid(),
                    name: name.clone(),
                    is_new: true,
                };
                self.all.push(person.clone());
                Ok(person)
            }
            _ => Err(laravel::Error::msg(format!(
                "More than one person is called {name}. Choose one from the list."
            ))),
        }
    }

    pub fn with_id(&self, id: &str) -> laravel::Result<Person> {
        let person = self.all.iter().find(|person| person.id.to_string() == id);
        person
            .cloned()
            .ok_or_else(|| laravel::Error::msg("A person is not in this business."))
    }

    /// Adds the new ones among these people.
    pub async fn add(&self, workspace_id: Uuid, used: &BTreeSet<Uuid>) -> laravel::Result<()> {
        for person in self
            .all
            .iter()
            .filter(|person| person.is_new && used.contains(&person.id))
        {
            let (id, name) = (person.id, &person.name);
            db::query!(
                "INSERT INTO parties (id, workspace_id, name, party_type)
                 VALUES ({id}, {workspace_id}, {name}, 'other')
                 ON CONFLICT (id) DO NOTHING"
            )
            .insert()
            .await?;
        }
        Ok(())
    }
}

/// What came into a place less what went out of it on each day, from one day to the day before another. First numbers do
/// not count.
pub(super) async fn moved_in_place(
    workspace_id: Uuid,
    place_id: Uuid,
    from: Date,
    before: Date,
) -> laravel::Result<Vec<(Date, Decimal)>> {
    db::query!(
        "SELECT day, SUM(CASE direction WHEN 'in' THEN amount ELSE -amount END) FROM money_lines
         WHERE workspace_id = {workspace_id} AND place_id = {place_id} AND state = 'counted' AND why <> 'start'
           AND day >= {from} AND day < {before}
         GROUP BY day
         ORDER BY day"
    )
    .select_as()
    .await
}

/// Rows that a save takes away, so they are left out of what a person owes.
#[derive(Clone, Copy)]
pub(super) enum Without {
    Nothing,
    /// What was saved with this day.
    Day(Uuid),
    /// The first numbers of this shop.
    StartOf(Uuid),
}

/// What a person owes changes on these days: more with a sale that is not paid, less with a payment.
///
/// Decided: a payment belongs to a person and not to one sale, because nobody says in the evening which plate was paid.
/// The price is that the open part of one sale is not known until step 2 asks for it.
pub(super) async fn debt_moves(
    workspace_id: Uuid,
    person_id: Uuid,
    without: Without,
) -> laravel::Result<Vec<(Date, Decimal)>> {
    let (day_id, start_of) = match without {
        Without::Nothing => (None, None),
        Without::Day(day_id) => (Some(day_id), None),
        Without::StartOf(shop_id) => (None, Some(shop_id)),
    };
    db::query!(
        "SELECT day, SUM(amount)
         FROM (
             SELECT day, total AS amount, shop_id, shop_day_id, came_from FROM sales
             WHERE workspace_id = {workspace_id} AND person_id = {person_id} AND state = 'counted'
               AND kind IN ('unpaid', 'old_debt')
             UNION ALL
             SELECT day, -amount, shop_id, shop_day_id, came_from FROM money_lines
             WHERE workspace_id = {workspace_id} AND person_id = {person_id} AND state = 'counted'
               AND why = 'old_debt'
         ) moved
         WHERE (shop_day_id = {day_id}::uuid) IS NOT TRUE
           AND (came_from = 'start' AND shop_id = {start_of}::uuid) IS NOT TRUE
         GROUP BY day
         ORDER BY day"
    )
    .select_as()
    .await
}

/// The least that is owed at the end of `day` and of every later day. So a payment on an earlier day never uses a debt
/// that a later payment needs.
pub(super) fn least_owed_from(day: Date, moves: &[(Date, Decimal)]) -> Decimal {
    let mut owed = Decimal::from(0);
    let mut later: BTreeMap<Date, Decimal> = BTreeMap::new();
    for (moved_on, amount) in moves {
        if *moved_on <= day {
            owed += amount;
        } else {
            *later.entry(*moved_on).or_default() += amount;
        }
    }
    let mut least = owed.clone();
    for amount in later.values() {
        owed += amount;
        least = least.min(owed.clone());
    }
    least.normalized()
}

/// The first person in `people` who would have paid more than they owed.
pub(super) async fn assert_nobody_paid_too_much(
    workspace_id: Uuid,
    people: &BTreeSet<Uuid>,
    without: Without,
    more: &[(Uuid, Date, Decimal)],
) -> laravel::Result<()> {
    for &person_id in people {
        let mut moves = debt_moves(workspace_id, person_id, without).await?;
        let of_person = more.iter().filter(|(id, ..)| *id == person_id);
        moves.extend(of_person.map(|(_, day, amount)| (*day, amount.clone())));
        if least_owed_from(FIRST_DAY, &moves) < Decimal::from(0) {
            let name: Option<String> =
                db::query!("SELECT name FROM parties WHERE workspace_id = {workspace_id} AND id = {person_id}")
                    .scalar()
                    .await?;
            return Err(laravel::Error::msg(format!(
                "{} paid this debt already. Take back the day of the payment first.",
                name.unwrap_or_default()
            )));
        }
    }
    Ok(())
}

/// The account of a place of money, and whether it is active.
async fn account_of_place(workspace_id: Uuid, place: &ShopPlace) -> laravel::Result<(CostAccount, bool)> {
    let account_id = place.account_id;
    let account: Option<(Uuid, String, String, bool)> = db::query!(
        "SELECT id, account_number, name, is_active FROM accounts
         WHERE workspace_id = {workspace_id} AND id = {account_id}"
    )
    .select_one_as()
    .await?;
    let (id, account_number, name, is_active) =
        account.ok_or_else(|| laravel::Error::msg("The account of this place of money is gone"))?;
    let account = CostAccount {
        id,
        account_number,
        name,
    };
    Ok((account, is_active))
}

/// The account of a line.
pub(super) enum LineAccount {
    Known(CostAccount),
    /// One that gets its mapping with the first save that needs it: the one that was found, or else a new one.
    WhenNeeded {
        wanted: &'static MappedAccount,
        found: Option<CostAccount>,
    },
}

impl LineAccount {
    /// An account that is made when it is first needed.
    pub async fn when_needed(workspace_id: Uuid, wanted: &'static MappedAccount) -> laravel::Result<Self> {
        let found = CategoryMappingService::find_account_to_use(workspace_id, wanted).await?;
        Ok(Self::WhenNeeded {
            wanted,
            found: found.map(Into::into),
        })
    }

    fn account(&self) -> Option<&CostAccount> {
        match self {
            Self::Known(account) => Some(account),
            Self::WhenNeeded { found, .. } => found.as_ref(),
        }
    }

    /// Nothing for an account that is not made yet.
    pub fn id(&self) -> Option<Uuid> {
        self.account().map(|account| account.id)
    }

    /// An account that every list of accounts or the shop has.
    pub async fn mapped(workspace_id: Uuid, source_key: &str) -> laravel::Result<Self> {
        let account = CategoryMappingService::find_account(workspace_id, source_key).await?;
        account.map(|account| Self::Known(account.into())).ok_or_else(|| {
            laravel::Error::msg(format!(
                "This business has no account for '{source_key}'. Choose a list of accounts first."
            ))
        })
    }

    pub async fn of_place(workspace_id: Uuid, place: &ShopPlace) -> laravel::Result<Self> {
        let (account, is_active) = account_of_place(workspace_id, place).await?;
        if !is_active {
            return Err(laravel::Error::msg(format!(
                "The account '{} {}' of {} is not active. Activate it first.",
                account.account_number, account.name, place.name
            )));
        }
        Ok(Self::Known(account))
    }

    /// The account of a place that a saved day has already, also when it is not active any more.
    pub async fn of_place_as_saved(workspace_id: Uuid, place: &ShopPlace) -> laravel::Result<Self> {
        let (account, _) = account_of_place(workspace_id, place).await?;
        Ok(Self::Known(account))
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Known(account) => &account.name,
            Self::WhenNeeded { wanted, found } => found.as_ref().map_or(wanted.name, |account| &account.name),
        }
    }

    /// What the books hold in this account before `day`: the balance of the entries that no card wrote, such as an import,
    /// a journal or the transactions page, in words on the side that the account grows on. Nothing when that is zero. An
    /// entry that was taken back does not count, and neither does the entry that takes it back, whatever their dates are.
    ///
    /// Decided: a first number and a typed morning are counts at the start of their day, so an entry of the day itself is
    /// not compared with them. The price: a balance that is imported with the date of that day counts beside them.
    pub async fn in_the_books_before(&self, workspace_id: Uuid, day: Date) -> laravel::Result<Option<String>> {
        let Some(CostAccount { id, .. }) = self.account() else {
            return Ok(None);
        };
        db::query!(
            "SELECT to_char(
                 SUM(l.debit - l.credit) * CASE a.normal_balance WHEN 'credit' THEN -1 ELSE 1 END,
                 'FM999,999,999,999,990.00'
             )
             FROM journal_lines l
             JOIN journal_headers h ON h.id = l.journal_header_id
             JOIN accounts a ON a.id = l.account_id
             WHERE l.workspace_id = {workspace_id} AND l.account_id = {id} AND h.status = 'posted'
               AND h.source <> 'system' AND h.entry_date < {day}
               AND h.reversed_by_journal_id IS NULL AND h.reverses_journal_id IS NULL
             GROUP BY a.normal_balance
             HAVING SUM(l.debit - l.credit) <> 0"
        )
        .scalar()
        .await
    }

    pub fn shown(&self, part: &str, person: Option<&Person>, amount: &Decimal) -> Value {
        let account = self.account();
        json!({
            "part": part,
            "account_id": account.map(|account| account.id),
            "account_number": account.map(|account| &account.account_number),
            "account": self.name(),
            "person": person.map(Person::shown),
            "side": if *amount > Decimal::from(0) { "debit" } else { "credit" },
            "amount": amount.abs().normalized(),
        })
    }

    /// The caller holds the workspace since it looked for the account.
    pub async fn find_or_make(&self, workspace_id: Uuid) -> laravel::Result<Uuid> {
        match self {
            Self::Known(account) => Ok(account.id),
            Self::WhenNeeded { wanted, found } => {
                let known_id = found.as_ref().map(|account| account.id);
                Ok(
                    CategoryMappingService::map_or_make_account(workspace_id, wanted, known_id)
                        .await?
                        .id,
                )
            }
        }
    }
}
