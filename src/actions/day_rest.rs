//! "We were closed": a day without a closing that nobody misses.

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use super::Action;
use super::day_close::assert_day_of_shop;
use super::door::{Answer, Plan, Save, Work, Written};
use super::evening;
use super::kinds::{Blanks, NeedsBlank};
use super::shop_save::open_shop;
use super::start_numbers::Start;
use crate::knock::close_question;
use crate::models::Shop;

pub(crate) struct DayRest {
    shop_id: Uuid,
    day: Date,
    is_every_week: bool,
}

impl Work for DayRest {
    type Plan = RestPlan;

    fn read(blanks: &Blanks) -> Result<Self, Vec<NeedsBlank>> {
        Ok(Self {
            shop_id: blanks.id("shop").expect("a needed blank"),
            day: blanks.day("day").expect("a needed blank"),
            is_every_week: blanks.words("how_often").expect("a needed blank") == "every_week",
        })
    }

    /// Decided: the open days of a shop have one right, the one of `shop.save`, wherever they change. The price is that an
    /// admin who finds a weekday closed asks the owner.
    fn also_does(&self) -> Option<Action> {
        self.is_every_week.then_some(Action::ShopSave)
    }

    fn own_key(&self) -> Option<String> {
        None
    }

    async fn hold(&self, workspace_id: Uuid) -> laravel::Result<()> {
        evening::hold_day(workspace_id, self.shop_id, self.day).await?;
        evening::hold_shop(workspace_id, self.shop_id).await
    }

    async fn still_open(&self, workspace_id: Uuid) -> laravel::Result<()> {
        let day = self.day;
        if let Some(saved) = evening::saved_day(workspace_id, self.shop_id, day).await? {
            return Err(Answer::Refused {
                why: format!("{day} is saved, so it is not a rest day."),
                receipt: evening::receipt_of(workspace_id, &saved).await?,
                fix_day: None,
            }
            .into());
        }
        let money = money_on(workspace_id, self.shop_id, day).await?;
        if money.is_empty() {
            return Ok(());
        }
        Err(laravel::Error::msg(format!(
            "{} is saved for {day}, so it is not a rest day.",
            money.join(", ")
        )))
    }

    async fn same_again(&self, _workspace_id: Uuid) -> laravel::Result<Option<String>> {
        Ok(None)
    }

    /// It writes nothing in the books, so a closed month does not matter.
    fn books_on(&self) -> Option<Date> {
        None
    }

    async fn plan(self, workspace_id: Uuid) -> laravel::Result<RestPlan> {
        let (_, timezone) = evening::business(workspace_id).await?;
        let shop = open_shop(workspace_id, self.shop_id).await?;
        let start = Start::of(workspace_id, shop.id).await?;
        let day = self.day;
        assert_day_of_shop(day, &timezone, &shop, start.as_ref())?;

        let weekday = day.weekday().to_monday_one_offset().to_string();
        let open_days = if self.is_every_week {
            shop.open_days.replace(&weekday, "")
        } else {
            shop.open_days.clone()
        };
        if open_days.is_empty() {
            return Err(laravel::Error::msg("A shop is open on at least one day of the week."));
        }
        let shop_id = shop.id;
        let row: Option<(String, i32)> = db::query!(
            "SELECT state, rev FROM shop_days
             WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND day = {day}"
        )
        .select_one_as()
        .await?;
        let (state, rev) = row.unwrap_or_else(|| ("open".into(), 0));
        if state == "rest" && open_days == shop.open_days {
            return Err(laravel::Error::msg(format!("{day} is a rest day already.")));
        }
        Ok(RestPlan {
            shop,
            day,
            open_days,
            state,
            rev,
        })
    }
}

/// The money of the shop on this day, in words. First numbers are a count at the start of a day, and not money of it.
async fn money_on(workspace_id: Uuid, shop_id: Uuid, day: Date) -> laravel::Result<Vec<String>> {
    let money: Vec<(String, Decimal)> = db::query!(
        "SELECT COALESCE(c.what, 'Money'), m.amount FROM money_lines m
         LEFT JOIN costs c ON c.workspace_id = m.workspace_id AND c.id = m.cost_id
         WHERE m.workspace_id = {workspace_id} AND m.shop_id = {shop_id} AND m.day = {day} AND m.state = 'counted'
           AND m.why <> 'start'
         ORDER BY m.created_at, m.id"
    )
    .select_as()
    .await?;
    Ok(money
        .into_iter()
        .map(|(what, amount)| format!("{what} {}", amount.normalized()))
        .collect())
}

pub(crate) struct RestPlan {
    shop: Shop,
    day: Date,
    /// The days of the week on which the shop is open from now on.
    open_days: String,
    state: String,
    rev: i32,
}

impl Plan for RestPlan {
    fn shown(&self) -> Value {
        json!({
            "day": self.day,
            "open_days": self.open_days,
            "lines": [],
        })
    }

    fn closed_month(&self) -> Option<String> {
        None
    }

    /// Decided: "every week" takes the weekday out of the open days of the shop, so that there is one list of them, and
    /// marks the day itself too. The price is that earlier days of that weekday are not missing any more either.
    async fn write(self, save: &Save) -> laravel::Result<Written> {
        let (workspace_id, shop_id, day) = (save.workspace_id, self.shop.id, self.day);
        let (version, open_days) = (self.rev + 1, &self.open_days);
        let day_id: Uuid = db::query!(
            "UPDATE shop_days SET state = 'rest', rev = {version}, updated_at = now()
             WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND day = {day}
             RETURNING id"
        )
        .update_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("The row of this day is gone"))?;
        db::query!(
            "UPDATE shops SET open_days = {open_days}, updated_at = now()
             WHERE workspace_id = {workspace_id} AND id = {shop_id} AND open_days <> {open_days}"
        )
        .update()
        .await?;
        close_question(save, shop_id, day).await?;
        Ok(Written {
            before: Some(json!({ "state": self.state, "version": self.rev, "open_days": self.shop.open_days })),
            records: json!([{ "type": "shop_day", "id": day_id, "version": version, "entries": 0 }]),
            undoes: None,
        })
    }
}

/// The days from `from` to `to` on which the shop is open and that are neither saved nor a rest day. The first day of a
/// shop is the one of its first numbers, or its first saved day when that is earlier. Without one nothing is missing.
pub(crate) async fn missing_days(workspace_id: Uuid, shop: &Shop, from: Date, to: Date) -> laravel::Result<Vec<Date>> {
    let start = Start::of(workspace_id, shop.id).await?;
    let (shop_id, open_days, first_day) = (shop.id, &shop.open_days, start.map(|start| start.first_day));
    db::query!(
        "WITH first AS (
             SELECT LEAST({first_day}::date, (
                 SELECT MIN(day) FROM shop_days
                 WHERE workspace_id = {workspace_id} AND shop_id = {shop_id} AND state = 'saved'
             )) AS day
         )
         SELECT open.day::date
         FROM first
         CROSS JOIN LATERAL generate_series(
             GREATEST(first.day, {from}::date)::timestamp, {to}::date::timestamp, INTERVAL '1 day'
         ) open(day)
         WHERE first.day IS NOT NULL
           AND position(EXTRACT(ISODOW FROM open.day)::text IN {open_days}::text) > 0
           AND NOT EXISTS (
               SELECT 1 FROM shop_days d
               WHERE d.workspace_id = {workspace_id} AND d.shop_id = {shop_id} AND d.day = open.day::date
                 AND d.state IN ('saved', 'rest')
           )
         ORDER BY open.day"
    )
    .select_as()
    .await
}
