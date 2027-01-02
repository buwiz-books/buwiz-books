//! The app asks by itself how a day was: at closing time, and once more at 8 when the day is still open.

pub mod send;

use laravel::db;
use laravel::lang;
use laravel::str::{self, Uuid};
use laravel::time::civil::{Date, Time};
use laravel::time::{Timestamp, ToSpan};
use serde_json::json;

use crate::actions::Action;
use crate::actions::day_rest::missing_days;
use crate::actions::door::Save;
use crate::actions::evening::shop_day_at;
use crate::models::{Shop, WorkspaceRole};
use crate::tenancy::{with_admin_context, with_workspace_context};
use send::{SendMessageJob, phones_on_the_list};

const MORNING: Time = Time::constant(8, 0, 0, 0);

/// How long after its moment a knock is still of use. A server that was down for a while still asks.
const HOURS_OF_USE: i64 = 2;

/// What the clock of a shop needs to say whether it asks.
#[derive(Debug, Clone)]
pub struct ShopClock {
    pub closes_at: Time,
    pub day_ends_at: Time,
    pub timezone: String,
    /// The days of `missing_days`: the shop is open, and nobody saved them or wrote that it was closed.
    pub missing: Vec<Date>,
}

/// The two knocks for a day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Knock {
    /// At closing time: `ask_for_the_day`.
    Evening,
    /// At 8 on the next day: `day_missing`.
    Morning,
}

impl Knock {
    const ALL: [Self; 2] = [Self::Evening, Self::Morning];

    fn as_str(self) -> &'static str {
        match self {
            Self::Evening => "evening",
            Self::Morning => "morning",
        }
    }

    /// The knock whose message has this key.
    fn of(subject_key: &str) -> laravel::Result<Self> {
        let (_, name) = subject_key.rsplit_once(':').unwrap_or_default();
        let found = Self::ALL.into_iter().find(|knock| knock.as_str() == name);
        found.ok_or_else(|| laravel::Error::msg("This message is no knock"))
    }

    /// What it says, in the language of now. It names no amount and no customer, because a locked phone shows it.
    pub(crate) fn words(self) -> String {
        match self {
            Self::Evening => lang::get!("How was the day?"),
            Self::Morning => lang::get!("Yesterday: closed, or shall we type the total?"),
        }
    }
}

/// A knock that has its moment now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Due {
    pub knock: Knock,
    pub day: Date,
    /// From here on a phone does not ring for it.
    pub no_use_after: Timestamp,
    /// The first knock of the shop after that. Until then a mail still asks.
    pub next_knock: Timestamp,
}

/// Whether a shop asks at this moment, and for which day. The evening goes before the morning.
///
/// Decided: the clock and the missing days alone say it, and the unique key of the message says what was asked already, so
/// nothing is remembered here. The price is that a knock later than two hours is left out: the morning asks, or nobody.
///
/// Decided: a time zone that nobody knows never asks, because UTC would knock in the middle of the night. The price is a
/// shop without knocks until its zone is right.
pub fn due_knock(shop: &ShopClock, now: Timestamp) -> Option<Due> {
    now.in_tz(shop.timezone.trim()).ok()?;
    let days = shop.days_near(now);
    Knock::ALL
        .into_iter()
        .flat_map(|knock| days.iter().map(move |day| (knock, *day)))
        .filter(|(_, day)| shop.missing.contains(day))
        .find_map(|(knock, day)| {
            let from = shop.moment_of(knock, day)?;
            let no_use_after = from.checked_add(HOURS_OF_USE.hours()).ok()?;
            (from..no_use_after).contains(&now).then(|| Due {
                knock,
                day,
                no_use_after,
                next_knock: shop.next_knock(no_use_after),
            })
        })
}

impl ShopClock {
    /// The days whose knocks can have their moment now, the newest first. A knock that comes near the end of a day is still
    /// of use in the next one.
    fn days_near(&self, now: Timestamp) -> Vec<Date> {
        let today = shop_day_at(now, &self.timezone, self.day_ends_at);
        (0..3).filter_map(|days| today.checked_sub(days.days()).ok()).collect()
    }

    /// A shop that closes at or before the end of its day closes after midnight. Its morning is the first 8:00 at which the
    /// day is over.
    fn moment_of(&self, knock: Knock, day: Date) -> Option<Timestamp> {
        let (date, time) = match knock {
            Knock::Evening if self.closes_at <= self.day_ends_at => (day.tomorrow().ok()?, self.closes_at),
            Knock::Evening => (day, self.closes_at),
            Knock::Morning if self.day_ends_at > MORNING => (day.tomorrow().ok()?.tomorrow().ok()?, MORNING),
            Knock::Morning => (day.tomorrow().ok()?, MORNING),
        };
        let moment = date.to_datetime(time).in_tz(self.timezone.trim()).ok()?;
        Some(moment.timestamp())
    }

    /// The first moment after `after` at which this shop has a knock, for any day, missing or not.
    ///
    /// Decided: it goes forward day by day from one whose knocks are over, so that it needs no list of cases. The price is
    /// an end far beyond every clock: after two weeks without a knock it is one day after `after`.
    pub fn next_knock(&self, after: Timestamp) -> Timestamp {
        let today = shop_day_at(after, &self.timezone, self.day_ends_at);
        let first_of = |knock| {
            (-3..14)
                .filter_map(|days: i64| self.moment_of(knock, today.checked_add(days.days()).ok()?))
                .find(|moment| *moment > after)
        };
        let next = Knock::ALL.into_iter().filter_map(first_of).min();
        next.unwrap_or_else(|| after.checked_add(24.hours()).unwrap_or(after))
    }

    /// The same shop with each of its last days missing. When it does not ask either, no day has to be looked up.
    fn at_most(mut self, now: Timestamp) -> Self {
        self.missing = self.days_near(now);
        self
    }
}

/// The key of the question of a day.
fn question_key(shop_id: Uuid, day: Date) -> String {
    format!("day.close:{shop_id}:{day}")
}

/// Asks for every shop whose knock has its moment: `ask_for_the_day` in the evening and `day_missing` in the morning.
/// Runs each minute.
///
/// Decided: a shop that can not be asked is reported and the others go on. The price is one line in the log each minute
/// while its moment lasts.
pub async fn ask_for_the_day() -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let shops: Vec<(Uuid, Uuid, i64, Time, Time, String)> = with_admin_context(async || {
        db::query!(
            "SELECT s.workspace_id, s.id, s.asks_user_id, s.closes_at, s.day_ends_at, w.timezone
             FROM shops s
             JOIN workspaces w ON w.id = s.workspace_id
             WHERE s.closed_on IS NULL AND s.asks_user_id IS NOT NULL
             ORDER BY s.workspace_id, s.id"
        )
        .select_as()
        .await
    })
    .await?;
    for (workspace_id, shop_id, user_id, closes_at, day_ends_at, timezone) in shops {
        let clock = ShopClock {
            closes_at,
            day_ends_at,
            timezone,
            missing: Vec::new(),
        };
        if due_knock(&clock.clone().at_most(now), now).is_some()
            && let Err(error) = ask(workspace_id, shop_id, user_id, clock.timezone, now).await
        {
            laravel::report(error);
        }
    }
    Ok(())
}

/// Leaves the question of the day and one message for it, in one transaction.
async fn ask(workspace_id: Uuid, shop_id: Uuid, user_id: i64, timezone: String, now: Timestamp) -> laravel::Result<()> {
    // The phones are rows of the person, so the transaction is theirs.
    with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        // A save of this day and the removal of this person wait for each other here.
        db::query!("SELECT id FROM shops WHERE workspace_id = {workspace_id} AND id = {shop_id} FOR SHARE")
            .statement()
            .await?;
        let asking = shops_that_ask(workspace_id, user_id).await?;
        let Some(shop) = asking.into_iter().find(|shop| shop.id == shop_id) else {
            return Ok(());
        };
        let mut clock = ShopClock {
            closes_at: shop.closes_at,
            day_ends_at: shop.day_ends_at,
            timezone,
            missing: Vec::new(),
        };
        if let [newest, .., oldest] = clock.days_near(now)[..] {
            clock.missing = missing_days(workspace_id, &shop, oldest, newest).await?;
        }
        let Some(due) = due_knock(&clock, now) else {
            return Ok(());
        };
        let question_id = open_question(workspace_id, &shop, user_id, due.day).await?;
        // Decided: who is named to close a shop gets a mail while no phone of theirs is on the list, because naming them
        // is the wish to be asked. The price is a mail for a day until a phone is added or nobody is named.
        let (way, no_use_after) = if phones_on_the_list(user_id).await?.is_empty() {
            (Way::Mail, due.next_knock)
        } else {
            (Way::Push, due.no_use_after)
        };
        let message = Message {
            workspace_id,
            question_id,
            user_id,
            way,
            subject_key: format!("{}:{}", question_key(shop_id, due.day), due.knock.as_str()),
            no_use_after,
        };
        message.leave(now).await
    })
    .await
}

/// The open shops of a business that ask this person at closing time. A practice business sends nothing out, and a shop
/// whose time zone nobody knows never asks.
///
/// Decided: the knock, its sending and the page that offers it ask this one rule, so a page offers a knock exactly to who
/// gets one. The price is that a shop can ask nobody until the owner names somebody else.
pub(crate) async fn shops_that_ask(workspace_id: Uuid, user_id: i64) -> laravel::Result<Vec<Shop>> {
    let member: Option<(String, bool, String)> = db::query!(
        "SELECT wm.role, w.is_practice, w.timezone
         FROM workspace_members wm
         JOIN workspaces w ON w.id = wm.workspace_id
         WHERE wm.workspace_id = {workspace_id} AND wm.user_id = {user_id}"
    )
    .select_one_as()
    .await?;
    let Some((role, is_practice, timezone)) = member else {
        return Ok(Vec::new());
    };
    let role: WorkspaceRole = role.parse().map_err(laravel::Error::msg)?;
    let has_clock = laravel::now().timestamp().in_tz(timezone.trim()).is_ok();
    if is_practice || !has_clock || !Action::DayClose.listed().who.includes(role) {
        return Ok(Vec::new());
    }
    Shop::query()
        .filter(Shop::workspace_id.eq(workspace_id))
        .filter(Shop::closed_on.is_null())
        .filter(Shop::asks_user_id.eq(user_id))
        .get()
        .await
}

/// The shops that ask this person, in all their businesses, for a page that belongs to none.
pub(crate) async fn every_shop_that_asks(user_id: i64) -> laravel::Result<Vec<Uuid>> {
    with_admin_context(async move || {
        let businesses: Vec<Uuid> =
            db::query!("SELECT DISTINCT workspace_id FROM shops WHERE asks_user_id = {user_id} ORDER BY workspace_id")
                .select_as()
                .await?;
        let mut asking = Vec::new();
        for workspace_id in businesses {
            asking.extend(
                shops_that_ask(workspace_id, user_id)
                    .await?
                    .into_iter()
                    .map(|shop| shop.id),
            );
        }
        Ok(asking)
    })
    .await
}

/// Decided: the question is open while its day is missing and a knock has its moment, so an Undo opens it again. The price
/// is that the question of a day that is taken back later stays closed.
async fn open_question(workspace_id: Uuid, shop: &Shop, user_id: i64, day: Date) -> laravel::Result<Uuid> {
    let (id, same_key, action) = (str::uuid(), question_key(shop.id, day), Action::DayClose.listed().name);
    let blanks = json!({ "shop": shop.id, "day": day });
    db::query!(
        "INSERT INTO questions (id, workspace_id, kind, action, blanks, words, same_key, for_user_id, for_right)
         VALUES (
             {id}, {workspace_id}, 'day_close', {action}, {blanks}, 'How was the day?', {same_key}, {user_id}, 'may_book'
         )
         ON CONFLICT (workspace_id, same_key) DO UPDATE
         SET state = 'open', later_until = NULL, answer = NULL, answered_by = NULL, receipt_id = NULL,
             for_user_id = EXCLUDED.for_user_id, updated_at = now()
         WHERE questions.state <> 'open' OR questions.for_user_id IS DISTINCT FROM EXCLUDED.for_user_id"
    )
    .insert()
    .await?;
    let id: Option<Uuid> =
        db::query!("SELECT id FROM questions WHERE workspace_id = {workspace_id} AND same_key = {same_key}")
            .scalar()
            .await?;
    id.ok_or_else(|| laravel::Error::msg("The question of this day is gone"))
}

/// Closes the question of a day that is saved or a rest day now. It is the last row that the save takes.
pub(crate) async fn close_question(save: &Save, shop_id: Uuid, day: Date) -> laravel::Result<()> {
    let &Save {
        workspace_id,
        actor_user_id,
        receipt_id,
    } = save;
    let same_key = question_key(shop_id, day);
    db::query!(
        "UPDATE questions
         SET state = 'done', answered_by = {actor_user_id}, receipt_id = {receipt_id}, later_until = NULL,
             updated_at = now()
         WHERE workspace_id = {workspace_id} AND same_key = {same_key} AND state IN ('open', 'later')"
    )
    .update()
    .await?;
    Ok(())
}

/// How a message goes to a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Push,
    Mail,
}

impl Way {
    const ALL: [Self; 2] = [Self::Push, Self::Mail];

    fn as_str(self) -> &'static str {
        match self {
            Self::Push => "push",
            Self::Mail => "mail",
        }
    }

    fn find(name: &str) -> laravel::Result<Self> {
        let found = Self::ALL.into_iter().find(|way| way.as_str() == name);
        found.ok_or_else(|| laravel::Error::msg("No message goes this way"))
    }
}

/// A message that waits. Its key, person and way are unique, so it is there once however often it is left.
struct Message {
    workspace_id: Uuid,
    question_id: Uuid,
    user_id: i64,
    way: Way,
    subject_key: String,
    no_use_after: Timestamp,
}

impl Message {
    /// Decided: a person was asked for a knock when a message of it is sent, and is being asked while one waits. Nothing
    /// else counts, so a knock that is due asks whatever became of earlier tries. The price is that a mail server which
    /// takes nothing is asked again until the knock is over.
    async fn leave(self, now: Timestamp) -> laravel::Result<()> {
        let (workspace_id, user_id, subject_key) = (self.workspace_id, self.user_id, &self.subject_key);
        let is_asked: Option<bool> = db::query!(
            "SELECT EXISTS (
                 SELECT 1 FROM messages_out
                 WHERE workspace_id = {workspace_id} AND subject_key = {subject_key} AND to_user_id = {user_id}
                   AND state IN ('waiting', 'sent')
             )"
        )
        .scalar()
        .await?;
        if is_asked == Some(true) {
            return Ok(());
        }
        self.write(now).await
    }

    async fn write(self, now: Timestamp) -> laravel::Result<()> {
        let Self {
            workspace_id,
            question_id,
            user_id,
            way,
            subject_key,
            no_use_after,
        } = self;
        let (id, way) = (str::uuid(), way.as_str());
        let id: Option<Uuid> = db::query!(
            "INSERT INTO messages_out (
                 id, workspace_id, question_id, to_user_id, way, subject_key, next_try_at, no_use_after
             )
             VALUES ({id}, {workspace_id}, {question_id}, {user_id}, {way}, {subject_key}, {now}, {no_use_after})
             ON CONFLICT (workspace_id, subject_key, to_user_id, way) DO UPDATE
             SET state = 'waiting', tries = 0, last_error = NULL, next_try_at = EXCLUDED.next_try_at,
                 no_use_after = EXCLUDED.no_use_after, updated_at = now()
             WHERE messages_out.state IN ('not_needed', 'failed')
             RETURNING id"
        )
        .scalar()
        .await?;
        if let Some(message_id) = id {
            // It starts when this transaction is saved.
            SendMessageJob {
                workspace_id,
                user_id,
                message_id,
            }
            .dispatch()
            .await?;
        }
        Ok(())
    }
}

/// The messages that wait for a person who is removed are not needed. The removal calls it last.
pub(crate) async fn forget_messages_to(workspace_id: Uuid, user_id: i64) -> laravel::Result<()> {
    db::query!(
        "UPDATE messages_out SET state = 'not_needed', updated_at = now()
         WHERE workspace_id = {workspace_id} AND to_user_id = {user_id} AND state = 'waiting'"
    )
    .update()
    .await?;
    Ok(())
}
