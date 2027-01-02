//! Sends what waits in `messages_out`, once it has looked again whether it is still needed.

use laravel::db;
use laravel::lang;
use laravel::mail;
use laravel::queue::{Queueable, job};
use laravel::str::{self, Uuid};
use laravel::task;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

use super::{Knock, Message, ShopClock, Way, shops_that_ask};
use crate::actions::day_rest::missing_days;
use crate::mail::KnockMailable;
use crate::models::WorkspaceRole;
use crate::push::{self, Heard, Knocking, MOST_PHONES, PhoneKeys};
use crate::tenancy::{with_admin_context, with_workspace_context};

/// The minutes after each try until the next one. After the last try there is none.
const WAITS: [i64; 3] = [1, 5, 30];
const TRIES: i16 = WAITS.len() as i16 + 1;

/// Less than the shortest wait, so that no second worker starts while one still sends.
const LONGEST_SECONDS: i64 = 40;

/// How many phones are called at the same time.
const AT_ONCE: usize = 4;

/// The longest wait for one phone, so that the last one on a full list still has its turn in time.
const SECONDS_FOR_A_PHONE: i64 = LONGEST_SECONDS / MOST_PHONES.div_ceil(AT_ONCE) as i64;

/// Gives every message whose time has come to a worker, also the ones that a stopped worker left. Runs each minute.
pub async fn send_messages() -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let waiting: Vec<(Uuid, i64, Uuid)> = with_admin_context(async || {
        db::query!(
            "SELECT workspace_id, to_user_id, id FROM messages_out
             WHERE state = 'waiting' AND next_try_at <= {now}
             ORDER BY next_try_at, id"
        )
        .select_as()
        .await
    })
    .await?;
    for (workspace_id, user_id, message_id) in waiting {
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

/// One try of one message.
#[derive(Debug, Clone, Queueable)]
pub struct SendMessageJob {
    pub workspace_id: Uuid,
    pub user_id: i64,
    pub message_id: Uuid,
}

#[derive(db::FromRow)]
struct Claimed {
    question_id: Uuid,
    way: String,
    subject_key: String,
    tries: i16,
    no_use_after: Timestamp,
    shop_id: Uuid,
    day: Date,
    slug: String,
    timezone: String,
    /// Empty while the person has not picked a language.
    locale: Option<String>,
    email: String,
}

#[derive(Clone, db::FromRow)]
pub(crate) struct Phone {
    pub(crate) id: Uuid,
    pub(crate) phone_name: String,
    pub(crate) address: String,
    /// Locked with the app key.
    keys: String,
}

/// The phones of a person that a knock goes to: their address is not gone, and they were added with the key that this
/// server has now. Without a key there are none.
pub(crate) async fn phones_on_the_list(user_id: i64) -> laravel::Result<Vec<Phone>> {
    let server_key = push::public_key();
    db::query!(
        "SELECT id, phone_name, address, keys FROM phones
         WHERE user_id = {user_id} AND gone_at IS NULL AND server_key = {server_key}
         ORDER BY created_at, id"
    )
    .select_as()
    .await
}

/// A message that one worker sends now.
struct Taken {
    claimed: Claimed,
    shop_name: String,
    phones: Vec<Phone>,
    next_try_at: Timestamp,
    /// Until then a mail asks, when no phone could be reached.
    next_knock: Timestamp,
}

/// What became of a message after one try.
enum Outcome {
    Sent,
    /// No phone of the person is left.
    NoPhone,
    /// Nobody knows whether it arrived.
    NoAnswer(String),
}

// The row counts the tries, so that they go on when a worker stops.
#[job(tries = 1)]
impl SendMessageJob {
    /// Decided: a try is counted before it is sent, in a transaction of its own, because nothing may wait for another
    /// server while rows are locked. The price: when the server stops between the sending and the word `sent`, the same
    /// knock goes out again. Two are harmless, and none would leave the day open.
    ///
    /// Decided: a push that reached no phone by its last try or by the end of its two hours leaves a mail, which has until
    /// the next knock of the shop. The price is that a mail can ask late in the evening, and that a phone which rang
    /// without an answer of its service and a mail can ask the same.
    pub async fn handle(self) -> laravel::Result<()> {
        let Some(taken) = self.take().await? else {
            return Ok(());
        };
        let (outcome, heard) = match Way::find(&taken.claimed.way)? {
            Way::Push => Self::knock(&taken).await?,
            Way::Mail => (Self::mail(&taken).await?, Vec::new()),
        };
        self.write(taken, outcome, heard).await
    }

    /// Takes the message for one try, when its time has come and it is still needed.
    async fn take(&self) -> laravel::Result<Option<Taken>> {
        let (workspace_id, user_id, id) = (self.workspace_id, self.user_id, self.message_id);
        let now = laravel::now().timestamp();
        with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
            let claimed: Option<Claimed> = db::query!(
                "SELECT m.question_id, m.way, m.subject_key, m.tries, m.no_use_after,
                        (q.blanks->>'shop')::uuid AS shop_id, (q.blanks->>'day')::date AS day,
                        w.slug, w.timezone, u.locale, u.email
                 FROM messages_out m
                 JOIN questions q ON q.workspace_id = m.workspace_id AND q.id = m.question_id
                 JOIN workspaces w ON w.id = m.workspace_id
                 JOIN users u ON u.id = m.to_user_id
                 WHERE m.workspace_id = {workspace_id} AND m.id = {id} AND m.to_user_id = {user_id}
                   AND m.state = 'waiting' AND m.next_try_at <= {now}
                 FOR UPDATE OF m"
            )
            .select_one_as()
            .await?;
            let Some(claimed) = claimed else {
                return Ok(None);
            };
            let asking = shops_that_ask(workspace_id, user_id).await?;
            let needed = match asking.into_iter().find(|shop| shop.id == claimed.shop_id) {
                Some(shop) => {
                    let clock = ShopClock {
                        closes_at: shop.closes_at,
                        day_ends_at: shop.day_ends_at,
                        timezone: claimed.timezone.clone(),
                        missing: missing_days(workspace_id, &shop, claimed.day, claimed.day).await?,
                    };
                    let is_missing = !clock.missing.is_empty();
                    is_missing.then(|| (shop.name, clock.next_knock(claimed.no_use_after)))
                }
                None => None,
            };
            let ends_as = match needed {
                None => Some("not_needed"),
                // Also when nobody finished the last try, or nobody was there to begin one.
                Some(_) if claimed.tries >= TRIES || now >= claimed.no_use_after => Some("failed"),
                Some(_) => None,
            };
            let next_try_at = now.checked_add(wait_after(claimed.tries + 1).minutes())?;
            db::query!(
                "UPDATE messages_out
                 SET state = COALESCE({ends_as}::text, state),
                     tries = tries + CASE WHEN {ends_as}::text IS NULL THEN 1 ELSE 0 END,
                     next_try_at = {next_try_at}, updated_at = now()
                 WHERE workspace_id = {workspace_id} AND id = {id}"
            )
            .update()
            .await?;
            let Some((shop_name, next_knock)) = needed else {
                return Ok(None);
            };
            if ends_as.is_some() {
                self.ask_by_mail(&claimed, next_knock, now).await?;
                return Ok(None);
            }
            Ok(Some(Taken {
                claimed: Claimed {
                    tries: claimed.tries + 1,
                    ..claimed
                },
                shop_name,
                phones: phones_on_the_list(user_id).await?,
                next_try_at,
                next_knock,
            }))
        })
        .await
    }

    /// Knocks on all phones of the person.
    async fn knock(taken: &Taken) -> laravel::Result<(Outcome, Vec<(Phone, Heard)>)> {
        let Taken {
            claimed,
            shop_name,
            phones,
            next_try_at: _,
            next_knock: _,
        } = taken;
        if phones.is_empty() {
            return Ok((Outcome::NoPhone, Vec::new()));
        }
        lang::set_locale(claimed.language());
        let shown = json!({
            "title": shop_name,
            "body": Knock::of(&claimed.subject_key)?.words(),
            "url": claimed.path(),
            "tag": claimed.subject_key,
        });
        let seconds = claimed.no_use_after.as_second() - laravel::now().timestamp().as_second();
        let (shown, tag) = (&shown, &claimed.subject_key);
        let heard = call_all(phones.clone(), |phone| async move {
            let heard = knock_on(&phone, shown, tag, seconds).await;
            (phone, heard)
        })
        .await?;
        let outcome = if heard.iter().any(|(_, heard)| *heard == Heard::Rang) {
            Outcome::Sent
        } else {
            let why = heard.iter().find_map(|(_, heard)| match heard {
                Heard::Nothing(why) => Some(why.clone()),
                Heard::Rang | Heard::Gone => None,
            });
            why.map_or(Outcome::NoPhone, Outcome::NoAnswer)
        };
        Ok((outcome, heard))
    }

    async fn mail(taken: &Taken) -> laravel::Result<Outcome> {
        let Taken {
            claimed,
            shop_name,
            phones,
            next_try_at: _,
            next_knock: _,
        } = taken;
        let mail = KnockMailable {
            shop_name: shop_name.clone(),
            knock: Knock::of(&claimed.subject_key)?,
            url: format!("{}{}", laravel::config().app.url.trim_end_matches('/'), claimed.path()),
            can_add_phone: push::is_on() && phones.is_empty(),
        };
        let sending = mail::to(&claimed.email).locale(claimed.language()).send(mail);
        Ok(match task::timeout(LONGEST_SECONDS.seconds(), sending).await {
            Ok(Ok(_)) => Outcome::Sent,
            Ok(Err(error)) => {
                laravel::report(error);
                Outcome::NoAnswer("The mail was not taken".into())
            }
            Err(_) => Outcome::NoAnswer("The mail server did not answer".into()),
        })
    }

    /// Writes what became of the try, and what is known of each phone.
    async fn write(self, taken: Taken, outcome: Outcome, heard: Vec<(Phone, Heard)>) -> laravel::Result<()> {
        let (workspace_id, user_id, id) = (self.workspace_id, self.user_id, self.message_id);
        let claimed = taken.claimed;
        let is_last = claimed.tries >= TRIES || taken.next_try_at >= claimed.no_use_after;
        let now = laravel::now().timestamp();
        with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
            for (phone, heard) in heard {
                remember(&phone, &heard, now).await?;
            }
            let (state, why) = match &outcome {
                Outcome::Sent => ("sent", None),
                Outcome::NoPhone => ("failed", Some("No phone answers")),
                Outcome::NoAnswer(why) if is_last => ("failed", Some(why.as_str())),
                Outcome::NoAnswer(why) => ("waiting", Some(why.as_str())),
            };
            let tries = claimed.tries;
            // A phone that rang is asked, also when its person was removed meanwhile. Any other end counts only for the
            // try that it belongs to.
            let written = db::query!(
                "UPDATE messages_out
                 SET state = {state}, last_error = {why},
                     sent_at = CASE WHEN {state} = 'sent' THEN {now}::timestamptz END, updated_at = now()
                 WHERE workspace_id = {workspace_id} AND id = {id}
                   AND ({state} = 'sent' OR (state = 'waiting' AND tries = {tries}))"
            )
            .update()
            .await?;
            if state == "failed" && written > 0 {
                self.ask_by_mail(&claimed, taken.next_knock, now).await?;
            }
            Ok(())
        })
        .await
    }

    /// The other way for a message that failed for good. After a mail there is none, and from the next knock on that one asks.
    async fn ask_by_mail(&self, failed: &Claimed, next_knock: Timestamp, now: Timestamp) -> laravel::Result<()> {
        match Way::find(&failed.way)? {
            Way::Push if now < next_knock => {
                Message {
                    workspace_id: self.workspace_id,
                    question_id: failed.question_id,
                    user_id: self.user_id,
                    way: Way::Mail,
                    subject_key: failed.subject_key.clone(),
                    no_use_after: next_knock,
                }
                .write(now)
                .await
            }
            Way::Push | Way::Mail => Ok(()),
        }
    }
}

impl Claimed {
    fn language(&self) -> String {
        self.locale
            .clone()
            .unwrap_or_else(|| laravel::config().app.locale.clone())
    }

    /// The page of the day that the message asks for.
    fn path(&self) -> String {
        format!("/w/{}/today?shop={}&day={}", self.slug, self.shop_id, self.day)
    }
}

/// The minutes until the try after this one. After the last one the row only waits for its end.
fn wait_after(tries: i16) -> i64 {
    let at = usize::try_from(tries - 1).unwrap_or(0).min(WAITS.len() - 1);
    WAITS[at]
}

/// Calls every phone, 4 at a time, and keeps what each one answers.
async fn call_all<Called>(phones: Vec<Phone>, call: impl Fn(Phone) -> Called) -> laravel::Result<Vec<(Phone, Heard)>>
where
    Called: Future<Output = (Phone, Heard)>,
{
    task::map(phones, AT_ONCE, async |phone| Ok(call(phone).await)).await
}

/// What one phone answers. Keys that can not be read are an error of this server and say nothing of the phone.
async fn knock_on(phone: &Phone, shown: &Value, tag: &str, seconds: i64) -> Heard {
    let keys = laravel::crypt::decrypt_string(&phone.keys).ok();
    let Some(keys) = keys.and_then(|keys| serde_json::from_str::<PhoneKeys>(&keys).ok()) else {
        tracing::warn!(phone_id = %phone.id, "the stored keys of a phone cannot be read, check APP_KEY");
        return Heard::Nothing("The stored keys cannot be read".into());
    };
    let sending = push::send(Knocking {
        address: &phone.address,
        keys: &keys,
        shown,
        tag,
        seconds,
    });
    match task::timeout(SECONDS_FOR_A_PHONE.seconds(), sending).await {
        Ok(heard) => heard,
        Err(_) => Heard::Nothing("The push service did not answer".into()),
    }
}

/// Keeps what a phone answered. One that was added again meanwhile has other keys, so an old answer says nothing of it.
async fn remember(phone: &Phone, heard: &Heard, now: Timestamp) -> laravel::Result<()> {
    let (id, keys) = (phone.id, &phone.keys);
    let (ok_at, gone_at) = match heard {
        Heard::Rang => (Some(now), None),
        Heard::Gone => (None, Some(now)),
        Heard::Nothing(_) => return Ok(()),
    };
    db::query!(
        "UPDATE phones
         SET last_ok_at = COALESCE({ok_at}::timestamptz, last_ok_at), gone_at = {gone_at}::timestamptz, updated_at = now()
         WHERE id = {id} AND keys = {keys}"
    )
    .update()
    .await?;
    Ok(())
}

/// Knocks once on a phone of this person, to try it. Nothing when they have no such phone.
pub(crate) async fn try_phone(user_id: i64, phone_id: Uuid) -> laravel::Result<Option<Heard>> {
    let phones = with_admin_context(async move || phones_on_the_list(user_id).await).await?;
    let Some(phone) = phones.into_iter().find(|phone| phone.id == phone_id) else {
        return Ok(None);
    };
    // Each press rings, also while the knock of the press before is still on the phone.
    let tag = format!("try:{}", str::uuid());
    let shown = json!({
        "title": "Books",
        "body": lang::get!("This phone knocks at closing time."),
        "url": "/account#phones",
        "tag": tag,
    });
    let heard = knock_on(&phone, &shown, &tag, 60).await;
    let now = laravel::now().timestamp();
    with_admin_context(async || remember(&phone, &heard, now).await).await?;
    Ok(Some(heard))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[tokio::test]
    async fn a_full_list_is_called_four_at_a_time() -> laravel::Result<()> {
        let phone = |at: usize| Phone {
            id: str::uuid(),
            phone_name: format!("Android {at}"),
            address: format!("https://fcm.googleapis.com/fcm/send/{at}"),
            keys: String::new(),
        };
        let (on_the_line, most) = (Cell::new(0), Cell::new(0));
        let (line, longest) = (&on_the_line, &most);
        let heard = call_all((0..MOST_PHONES).map(phone).collect(), |phone| async move {
            line.set(line.get() + 1);
            longest.set(longest.get().max(line.get()));
            // A service of a phone maker takes its time, and not each the same.
            for _ in 0..=phone.address.len() % 3 {
                tokio::task::yield_now().await;
            }
            line.set(line.get() - 1);
            (phone, Heard::Rang)
        })
        .await?;
        assert_eq!((most.get(), on_the_line.get()), (AT_ONCE, 0));
        assert_eq!(heard.len(), MOST_PHONES);
        assert!(heard.iter().all(|(_, heard)| *heard == Heard::Rang));
        // The last call of a full list ends before the next try begins.
        assert!(SECONDS_FOR_A_PHONE * MOST_PHONES.div_ceil(AT_ONCE) as i64 <= LONGEST_SECONDS);
        Ok(())
    }
}
