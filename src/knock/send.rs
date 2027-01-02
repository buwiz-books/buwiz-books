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

use super::{Knock, Message, Way, shop_that_asks};
use crate::actions::day_rest::missing_days;
use crate::mail::KnockMailable;
use crate::models::WorkspaceRole;
use crate::push::{self, Heard, Knocking, PhoneKeys};
use crate::tenancy::{with_admin_context, with_workspace_context};

/// The minutes after each try until the next one. After the last try there is none.
const WAITS: [i64; 3] = [1, 5, 30];
const TRIES: i16 = WAITS.len() as i16 + 1;

/// Less than the shortest wait, so that no second worker starts while one still sends.
const LONGEST_SECONDS: i64 = 40;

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
    /// Empty while the person has not picked a language.
    locale: Option<String>,
    email: String,
}

#[derive(Clone, db::FromRow)]
struct Phone {
    id: Uuid,
    address: String,
    /// Locked with the app key.
    keys: String,
}

/// A message that one worker sends now.
struct Taken {
    claimed: Claimed,
    shop_name: String,
    /// None when push is off.
    phones: Vec<Phone>,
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
    /// knock goes out again, and the phone shows both as one.
    ///
    /// Decided: a push that failed for good leaves a mail, whatever the reason was, so that everybody who is due is asked.
    /// The price is that a phone which rang without an answer of its service and a mail can ask the same.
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
                        w.slug, u.locale, u.email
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
            let shop = shop_that_asks(workspace_id, claimed.shop_id, user_id).await?;
            let needed = match shop {
                Some(shop) if now < claimed.no_use_after => {
                    let missing = missing_days(workspace_id, &shop, claimed.day, claimed.day).await?;
                    (!missing.is_empty()).then_some(shop.name)
                }
                Some(_) | None => None,
            };
            // A try that nobody finished was the last one.
            let ends_as = match needed {
                None => Some("not_needed"),
                Some(_) if claimed.tries >= TRIES => Some("failed"),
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
            if ends_as == Some("failed") {
                self.ask_by_mail(&claimed, now).await?;
            }
            let (Some(shop_name), None) = (needed, ends_as) else {
                return Ok(None);
            };
            let phones = if push::is_on() {
                db::query!(
                    "SELECT id, address, keys FROM phones
                     WHERE user_id = {user_id} AND gone_at IS NULL ORDER BY created_at, id"
                )
                .select_as()
                .await?
            } else {
                Vec::new()
            };
            Ok(Some(Taken {
                claimed: Claimed {
                    tries: claimed.tries + 1,
                    ..claimed
                },
                shop_name,
                phones,
            }))
        })
        .await
    }

    /// Knocks on all phones of the person at once.
    async fn knock(taken: &Taken) -> laravel::Result<(Outcome, Vec<(Phone, Heard)>)> {
        let Taken {
            claimed,
            shop_name,
            phones,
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
        let heard: Vec<(Phone, Heard)> = task::map(phones.clone(), phones.len(), async |phone| {
            let heard = knock_on(&phone, &shown, &claimed.subject_key, seconds).await;
            Ok::<_, laravel::Error>((phone, heard))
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
        let now = laravel::now().timestamp();
        with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
            for (phone, heard) in heard {
                remember(&phone, &heard, now).await?;
            }
            let (state, why) = match &outcome {
                Outcome::Sent => ("sent", None),
                Outcome::NoPhone => ("failed", Some("No phone answers")),
                Outcome::NoAnswer(why) if claimed.tries >= TRIES => ("failed", Some(why.as_str())),
                Outcome::NoAnswer(why) => ("waiting", Some(why.as_str())),
            };
            let written = db::query!(
                "UPDATE messages_out
                 SET state = {state}, last_error = {why},
                     sent_at = CASE WHEN {state} = 'sent' THEN {now}::timestamptz END, updated_at = now()
                 WHERE workspace_id = {workspace_id} AND id = {id} AND state = 'waiting'"
            )
            .update()
            .await?;
            // A person who was removed meanwhile gets no mail.
            if state == "failed" && written > 0 {
                self.ask_by_mail(&claimed, now).await?;
            }
            Ok(())
        })
        .await
    }

    /// The other way for a message that failed for good. After a mail there is none.
    async fn ask_by_mail(&self, failed: &Claimed, now: Timestamp) -> laravel::Result<()> {
        match Way::find(&failed.way)? {
            Way::Push => {
                Message {
                    workspace_id: self.workspace_id,
                    question_id: failed.question_id,
                    user_id: self.user_id,
                    way: Way::Mail,
                    subject_key: failed.subject_key.clone(),
                    no_use_after: failed.no_use_after,
                }
                .write(now)
                .await
            }
            Way::Mail => Ok(()),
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

/// What one phone answers. A phone whose stored keys can not be read must be added again, so it counts as gone.
async fn knock_on(phone: &Phone, shown: &Value, tag: &str, seconds: i64) -> Heard {
    let keys = laravel::crypt::decrypt_string(&phone.keys).ok();
    let Some(keys) = keys.and_then(|keys| serde_json::from_str::<PhoneKeys>(&keys).ok()) else {
        tracing::warn!(phone_id = %phone.id, "the stored keys of a phone cannot be read, check APP_KEY");
        return Heard::Gone;
    };
    let sending = push::send(Knocking {
        address: &phone.address,
        keys: &keys,
        shown,
        tag,
        seconds,
    });
    match task::timeout(LONGEST_SECONDS.seconds(), sending).await {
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
    let phone: Option<Phone> = with_admin_context(async move || {
        db::query!(
            "SELECT id, address, keys FROM phones
             WHERE id = {phone_id} AND user_id = {user_id} AND gone_at IS NULL"
        )
        .select_one_as()
        .await
    })
    .await?;
    let Some(phone) = phone else {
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
