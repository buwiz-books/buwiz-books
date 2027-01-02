//! Saves one cost, the money that left for it, and its entry.

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::time::civil::Date;
use serde::Deserialize;
use serde_json::{Value, json};

use super::answers::{UnknownWord, ask_about, cost_account};
use super::books::{self, Part, Record};
use super::cost_words::CostAccount;
use super::day_close::{OfTheDay, words_of};
use super::door::{Plan, Save, Work, Written};
use super::evening;
use super::kinds::{Blanks, NeedsBlank, name_key};
use super::receipts::Receipt;
use super::shop_save::open_shop;
use super::start_numbers::{InPlace, assert_fits_the_first_day};
use crate::accounting::journal::DoorLine;
use crate::lock_order::lock_financial_account_scope;
use crate::models::{Shop, ShopPlace};

const FIRST_DAY: Date = Date::constant(2000, 1, 1);

pub(crate) struct CostSave {
    shop_id: Uuid,
    day: Date,
    what: String,
    amount: Decimal,
    place_id: Uuid,
    person_id: Option<Uuid>,
}

impl Work for CostSave {
    type Plan = CostPlan;

    fn read(blanks: &Blanks) -> Result<Self, Vec<NeedsBlank>> {
        let amount = blanks.money("amount").expect("a needed blank");
        if amount.is_zero() {
            return Err(vec![NeedsBlank::new("amount", "Write an amount above zero.")]);
        }
        Ok(Self {
            shop_id: blanks.id("shop").expect("a needed blank"),
            day: blanks.day("day").expect("a needed blank"),
            what: blanks.words("what").expect("a needed blank"),
            amount,
            place_id: blanks.id("paid_from").expect("a needed blank"),
            person_id: blanks.id("who_got_it"),
        })
    }

    fn own_key(&self) -> Option<String> {
        None
    }

    async fn hold(&self, workspace_id: Uuid) -> laravel::Result<()> {
        let shop_id = self.shop_id;
        evening::hold_day(workspace_id, shop_id, self.day).await?;
        evening::hold_shop(workspace_id, shop_id).await?;
        lock_financial_account_scope(workspace_id, self.place_id).await
    }

    async fn still_open(&self, workspace_id: Uuid) -> laravel::Result<()> {
        if !evening::is_drawer_of(workspace_id, self.place_id, self.shop_id).await? {
            return Ok(());
        }
        let day_is_saved = "This day is saved. Fix the day to add this cost.";
        evening::assert_drawer_is_open(workspace_id, self.shop_id, self.day, day_is_saved).await
    }

    /// Decided: the same shop, day, words and amount make the same cost, whatever place or person it names, because a
    /// second person may remember those differently. The price is one question too many for two equal costs.
    async fn same_again(&self, workspace_id: Uuid) -> laravel::Result<Option<String>> {
        let Self {
            shop_id,
            day,
            what,
            amount,
            ..
        } = self;
        let others: Vec<String> = db::query!(
            "SELECT what FROM costs
             WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND day = {day} AND state = 'counted'
               AND total = {amount} AND came_from <> 'start'"
        )
        .select_as()
        .await?;
        let is_same = others.iter().any(|other| name_key(other) == name_key(what));
        Ok(is_same.then(|| format!("{what} {amount} is saved for {day} already. Is this another one?")))
    }

    fn books_on(&self) -> Option<Date> {
        Some(self.day)
    }

    async fn plan(self, workspace_id: Uuid) -> laravel::Result<CostPlan> {
        let business: Option<(String, String)> =
            db::query!("SELECT functional_currency, timezone FROM workspaces WHERE id = {workspace_id}")
                .select_one_as()
                .await?;
        let (currency, timezone) = business.ok_or_else(|| laravel::Error::msg("Workspace not found"))?;
        let shop = open_shop(workspace_id, self.shop_id).await?;
        // Decided: a cost is on a day of the shop that has come, because a day ahead is a typing mistake that no closed
        // month catches. The price is that a cost paid ahead is saved on the day it was paid.
        if self.day > evening::shop_today(&timezone, &shop) {
            return Err(laravel::Error::msg("This day is after today."));
        }
        // Decided: a day before the year 2000 is a typing mistake in the year. The price is that a cost from before then is
        // not saved here.
        if self.day < FIRST_DAY {
            return Err(laravel::Error::msg("This day is too long ago. Check the year."));
        }
        let place_id = self.place_id;
        let place: ShopPlace = db::query!(
            "SELECT p.id, p.account_id, p.name, p.account_kind, p.shop_id
             FROM financial_accounts p
             JOIN workspaces w ON w.id = p.workspace_id
             WHERE p.workspace_id = {workspace_id} AND p.id = {place_id} AND p.is_active
               AND p.currency_code = w.functional_currency"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| {
            laravel::Error::msg("This place of money is not in this business, is closed, or holds another currency.")
        })?;
        // Decided: a cost is never paid from the drawer of another shop, because that shop counts its drawer in the
        // evening and would miss the money. The price is that such a cost is saved in the shop whose drawer paid it.
        if place.shop_id.is_some_and(|shop_id| shop_id != shop.id) {
            return Err(laravel::Error::msg(format!(
                "{} is the drawer of another shop.",
                place.name
            )));
        }
        // Decided: a drawer pays only while it is the drawer of its shop, because nobody counts a drawer that was given
        // up. The price is that the shop takes its drawer back first when money is still in it.
        if place.shop_id.is_some() && shop.drawer_place_id != Some(place.id) {
            return Err(laravel::Error::msg(format!(
                "{} is not the drawer of this shop now.",
                place.name
            )));
        }
        assert_fits_the_first_day(workspace_id, &place, InPlace::Line(self.day)).await?;
        if let Some(person_id) = self.person_id {
            let exists: Option<i64> = db::query!(
                "SELECT 1::BIGINT FROM parties WHERE workspace_id = {workspace_id} AND id = {person_id} AND is_active"
            )
            .scalar()
            .await?;
            if exists.is_none() {
                return Err(laravel::Error::msg("The person who got it is not in this business."));
            }
        }
        let account_id = place.account_id;
        let place_account: CostAccount = db::query!(
            "SELECT id, account_number, name FROM accounts WHERE workspace_id = {workspace_id} AND id = {account_id}"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("The account of this place of money is gone"))?;
        let (account, unknown) = cost_account(workspace_id, &self.what).await?;
        Ok(CostPlan {
            account,
            unknown,
            cost: self,
            shop,
            place,
            place_account,
            currency,
        })
    }
}

pub(crate) struct CostPlan {
    cost: CostSave,
    shop: Shop,
    place: ShopPlace,
    account: CostAccount,
    unknown: Option<UnknownWord>,
    place_account: CostAccount,
    currency: String,
}

impl Plan for CostPlan {
    fn shown(&self) -> Value {
        let amount = &self.cost.amount;
        let line = |account: &CostAccount, side: &str| {
            json!({
                "account_id": account.id,
                "account_number": account.account_number,
                "account": account.name,
                "side": side,
                "amount": amount,
            })
        };
        json!({
            "currency": self.currency,
            "lines": [line(&self.account, "debit"), line(&self.place_account, "credit")],
        })
    }

    fn closed_month(&self) -> Option<String> {
        None
    }

    async fn write(self, save: &Save) -> laravel::Result<Written> {
        let &Save {
            workspace_id,
            actor_user_id,
            receipt_id,
        } = save;
        let CostSave {
            day,
            what,
            amount,
            person_id,
            ..
        } = self.cost;
        let (cost_id, line_id) = (str::uuid(), str::uuid());
        let (shop_id, place_id, account_id, currency) = (self.shop.id, self.place.id, self.account.id, self.currency);
        db::query!(
            "INSERT INTO costs (
                 id, workspace_id, shop_id, day, person_id, what, account_id, total, currency, created_by
             )
             VALUES (
                 {cost_id}, {workspace_id}, {shop_id}, {day}, {person_id}, {what}, {account_id}, {amount}, {currency},
                 {actor_user_id}
             )"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO money_lines (
                 id, workspace_id, group_id, day, shop_id, place_id, direction, amount, why, person_id, cost_id,
                 created_by
             )
             VALUES (
                 {line_id}, {workspace_id}, {receipt_id}, {day}, {shop_id}, {place_id}, 'out', {amount}, 'cost',
                 {person_id}, {cost_id}, {actor_user_id}
             )"
        )
        .insert()
        .await?;

        // A day with money is no rest day any more.
        db::query!(
            "UPDATE shop_days SET state = 'open', updated_at = now()
             WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND day = {day} AND state = 'rest'"
        )
        .update()
        .await?;

        let part = part(
            account_id,
            self.place.account_id,
            person_id,
            self.shop.dimension_id,
            &amount,
        );
        let record = record(cost_id, day, &what);
        let version = 1;
        let entries = books::show(workspace_id, actor_user_id, receipt_id, &record, version, vec![part]).await?;
        ask_about(workspace_id, &self.unknown).await?;
        Ok(Written {
            before: None,
            records: json!([{ "type": "cost", "id": cost_id, "version": version, "entries": entries.len() }]),
            undoes: None,
        })
    }
}

/// The entry of a cost: what it was for, against the place that paid it.
pub(super) fn part(
    account_id: Uuid,
    place_account_id: Uuid,
    person_id: Option<Uuid>,
    location_id: Uuid,
    amount: &Decimal,
) -> Part {
    let line = |account_id, amount| DoorLine {
        account_id,
        party_id: person_id,
        tax_code_id: None,
        location_id: Some(location_id),
        amount,
    };
    Part {
        name: "cost".into(),
        lines: vec![line(account_id, amount.clone()), line(place_account_id, -amount)],
        entry_day: None,
    }
}

/// The version of a cost that a receipt made, as the receipt names it.
#[derive(Deserialize)]
struct SavedVersion {
    id: Uuid,
    version: i32,
}

/// A cost that can be taken back.
#[derive(db::FromRow)]
pub(super) struct StandingCost {
    pub id: Uuid,
    pub day: Date,
    pub what: String,
    pub currency: String,
    state: String,
    rev: i32,
}

/// Makes every other save of the cost of this receipt wait until the transaction ends.
pub(super) async fn hold_saved(workspace_id: Uuid, receipt: &Receipt) -> laravel::Result<()> {
    let SavedVersion { id, .. } = saved_version(receipt)?;
    if let Some((shop_id, day)) = day_of_the_drawer(workspace_id, id).await? {
        evening::hold_day(workspace_id, shop_id, day).await?;
    }
    db::query!("SELECT id FROM costs WHERE workspace_id = {workspace_id} AND id = {id} FOR NO KEY UPDATE")
        .statement()
        .await?;
    Ok(())
}

/// The shop and the day whose count of the drawer has this cost in it, or nothing when another place paid it.
async fn day_of_the_drawer(workspace_id: Uuid, cost_id: Uuid) -> laravel::Result<Option<(Uuid, Date)>> {
    db::query!(
        "SELECT c.shop_id, c.day FROM costs c
         JOIN money_lines m ON m.workspace_id = c.workspace_id AND m.cost_id = c.id
         JOIN financial_accounts p ON p.workspace_id = m.workspace_id AND p.id = m.place_id AND p.shop_id = c.shop_id
         WHERE c.workspace_id = {workspace_id} AND c.id = {cost_id}
         LIMIT 1"
    )
    .select_one_as()
    .await
}

fn saved_version(receipt: &Receipt) -> laravel::Result<SavedVersion> {
    let [saved] = serde_json::from_value(receipt.records.clone())?;
    Ok(saved)
}

pub(super) fn record(id: Uuid, day: Date, what: &str) -> Record<'static> {
    Record {
        kind: "cost",
        id,
        day,
        entry_day: None,
        words: words_of(OfTheDay::Cost { what }),
        keeps: &[],
    }
}

impl StandingCost {
    /// Decided: an Undo takes back only the version that its receipt made, so that it never takes a newer change with it.
    /// The price is that the newer change is taken back first.
    pub async fn of(workspace_id: Uuid, receipt: &Receipt) -> laravel::Result<Self> {
        let SavedVersion { id, version } = saved_version(receipt)?;
        let cost: Self = db::query!(
            "SELECT id, day, what, currency, state, rev FROM costs WHERE workspace_id = {workspace_id} AND id = {id}"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("The cost of this receipt is gone"))?;
        let counts = evening::version_that_counts(workspace_id, "cost", cost.id, cost.rev).await?;
        if cost.state != "counted" || counts != version {
            return Err(laravel::Error::msg(
                "Something newer changed this cost. Take that back first.",
            ));
        }
        if let Some((shop_id, day)) = day_of_the_drawer(workspace_id, id).await? {
            let day_is_saved = "This cost is counted in a saved day. Fix the day to change it.";
            evening::assert_drawer_is_open(workspace_id, shop_id, day, day_is_saved).await?;
        }
        Ok(cost)
    }

    pub fn record(&self) -> Record<'_> {
        record(self.id, self.day, &self.what)
    }

    /// Marks the cost and its money, and takes its entries back. This is a new version of the cost.
    pub async fn take_back(self, save: &Save, undoes: Uuid) -> laravel::Result<Written> {
        let &Save {
            workspace_id,
            actor_user_id,
            receipt_id,
        } = save;
        let (cost_id, version) = (self.id, self.rev + 1);
        db::query!(
            "UPDATE costs SET state = 'taken_back', rev = {version}, updated_at = now()
             WHERE workspace_id = {workspace_id} AND id = {cost_id}"
        )
        .update()
        .await?;
        db::query!(
            "UPDATE money_lines SET state = 'taken_back', updated_at = now()
             WHERE workspace_id = {workspace_id} AND cost_id = {cost_id} AND state = 'counted'"
        )
        .update()
        .await?;
        let entries = books::show(
            workspace_id,
            actor_user_id,
            receipt_id,
            &self.record(),
            version,
            Vec::new(),
        )
        .await?;
        Ok(Written {
            before: Some(json!({ "state": self.state, "version": self.rev })),
            records: json!([{ "type": "cost", "id": cost_id, "version": version, "entries": entries.len() }]),
            undoes: Some(undoes),
        })
    }
}
