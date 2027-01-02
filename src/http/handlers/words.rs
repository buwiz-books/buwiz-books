//! One sentence about an evening. It fills a card, and books nothing: the card is saved through the door with a press.

use std::time::Duration;

use laravel::db;
use laravel::http::{IntoResponse, Json, Request, Response};
use laravel::str::{self, Uuid};
use laravel::task;
use laravel::time::civil::Date;
use serde::Deserialize;
use serde_json::{Value, json};

use super::today::{names_of_shop, open_shops};
use super::workspaces::current_workspace;
use crate::actions::Action;
use crate::actions::evening::takes_day;
use crate::assistant::limit_inference;
use crate::assistant::threads::{id_from, keep_words_of_an_evening};
use crate::http::json::parse_json;
use crate::models::WorkspaceRole;
use crate::tenancy::{CurrentWorkspace, with_workspace_context};
use crate::words::ask_ai;
use crate::words::card::{Card, Goes, Who, money_as_typed};
use crate::words::names::Names;
use crate::words::numbers::cut;

const LONGEST: usize = 1_000;

/// The kind of these rows in `questions`. No page lists them: nothing in them waits for somebody else.
const KIND: &str = "evening_words";

/// How long a row waits for its card. It is longer than the longest wait for the AI.
const READING_ENDS_AFTER: &str = "20 seconds";
const LOOK_AGAIN_AFTER: Duration = Duration::from_millis(250);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Said {
    text: String,
    /// The day on which the words were said.
    day: Date,
    shop: Uuid,
    /// The phone makes it once for each text, and sends it again with the same text.
    turn_id: Uuid,
}

/// What a card of the page starts with, or only `is_read: false` for the empty card.
pub async fn store(request: Request) -> laravel::Result<Response> {
    let current = current_workspace(&request)?;
    if !Action::DayClose.listed().who.includes(current.role) {
        laravel::abort!(403, "You can look at this, but not save it.");
    }
    let mut said: Said = parse_json(&request)?;
    said.text = said.text.trim().to_owned();
    if !(1..=LONGEST).contains(&said.text.chars().count()) {
        laravel::abort!(422, "Write between 1 and {LONGEST} letters.");
    }
    let turn = Turn {
        id: id_from(&format!(
            "words {} {} {}",
            current.workspace.id, current.member.user_id, said.turn_id
        )),
        said,
        current,
    };
    let card = match turn.keep().await? {
        // Somebody who loses the connection now finds the card with the same turn.
        Kept::New(names) => task::spawn(async move { turn.close(turn.read(&names).await).await }).await??,
        Kept::Before => turn.wait().await?,
    };
    Ok(Json(card).into_response())
}

/// Words on their way to a card. The ID belongs to the person and the turn of the phone.
struct Turn {
    id: Uuid,
    said: Said,
    current: CurrentWorkspace,
}

enum Kept {
    New(Names<Uuid>),
    /// Another request brought the same words, so this one only waits for the card.
    Before,
}

impl Turn {
    /// Changes with the words, the shop and the day, and says none of them.
    fn of(&self) -> String {
        let Said { text, day, shop, .. } = &self.said;
        id_from(&format!("{shop} {day} {text}")).to_string()
    }

    /// Keeps the words as a turn of their person and opens the one row for their card, both or none.
    ///
    /// Decided: the row stands before the AI is asked, so that the same words cost one call, also when they come twice at
    /// the same moment or when the server stops in between. The price is the empty card when it stops: nobody asks again.
    async fn keep(&self) -> laravel::Result<Kept> {
        let CurrentWorkspace {
            workspace,
            member,
            role,
        } = &self.current;
        let (ws_id, user_id, role) = (workspace.id, member.user_id, *role);
        with_workspace_context(ws_id, Some(user_id), role, async |_| {
            let (id, of, same_key) = (self.id, json!([self.of()]), self.same_key());
            let Said { text, day, shop, .. } = &self.said;
            let shops = open_shops(ws_id).await?;
            let Some(shop) = shops.iter().find(|open| open.id == *shop) else {
                laravel::abort!(422, "Choose an open shop.");
            };
            if !takes_day(ws_id, &workspace.timezone, shop, *day).await? {
                laravel::abort!(422, "The shop takes no words for this day.");
            }
            let words = "What one sentence puts on the card";
            let action = Action::DayClose.listed().name;
            let opened = db::query!(
                "INSERT INTO questions
                     (id, workspace_id, kind, action, words, same_key, proofs, for_user_id, state, later_until)
                 VALUES (
                     {id}, {ws_id}, {KIND}, {action}, {words}, {same_key}, {of}, {user_id}, 'later',
                     clock_timestamp() + {READING_ENDS_AFTER}::text::interval
                 )
                 ON CONFLICT (workspace_id, same_key) DO NOTHING"
            )
            .insert()
            .await?;
            if opened.rows_affected() == 0 {
                let before: Option<Value> =
                    db::query!("SELECT proofs FROM questions WHERE workspace_id = {ws_id} AND id = {id}")
                        .scalar()
                        .await?;
                if before != Some(of) {
                    laravel::abort!(409, "These are other words than before. Send them as new ones.");
                }
                return Ok(Kept::Before);
            }
            keep_words_of_an_evening(ws_id, user_id, (shop.id, *day), str::uuid(), text).await?;
            Ok(Kept::New(names_of_shop(ws_id, &workspace.timezone, shop.id).await?))
        })
        .await
    }

    fn same_key(&self) -> String {
        format!("{KIND}:{}", self.id)
    }

    /// The card for these words, or the empty one for every reason why they are not read.
    async fn read(&self, names: &Names<Uuid>) -> Value {
        let (ws_id, user_id) = (self.current.workspace.id, self.current.member.user_id);
        let found = names.find(&self.said.text);
        let Ok(cut) = cut(&self.said.text, &found.lists()) else {
            return empty();
        };
        if limit_inference(ws_id, user_id).await.is_err() {
            return empty();
        }
        match ask_ai::ask(ws_id, user_id, &cut, &found).await {
            Some(checked) => shown(&Card::of(&cut, names, &found, &checked)),
            None => empty(),
        }
    }

    /// Gives the row its card, and returns the card that it has. The first one stays.
    async fn close(&self, card: Value) -> laravel::Result<Value> {
        let (ws_id, user_id, role, id) = self.place_of_the_row();
        with_workspace_context(ws_id, Some(user_id), role, async |_| {
            let (action, card) = (card["action"].as_str().unwrap_or("day.close"), card.clone());
            db::query!(
                "UPDATE questions SET state = 'done', action = {action}, choices = {card}, later_until = NULL, updated_at = now()
                 WHERE workspace_id = {ws_id} AND id = {id} AND state = 'later'"
            )
            .update()
            .await?;
            let card: Option<Value> = db::query!("SELECT choices FROM questions WHERE workspace_id = {ws_id} AND id = {id}")
                .scalar()
                .await?;
            card.ok_or_else(|| laravel::Error::msg("The row of these words is gone"))
        })
        .await
    }

    /// The card that the first request with these words gets. Without one in time it is the empty card, for good.
    async fn wait(&self) -> laravel::Result<Value> {
        let (ws_id, user_id, role, id) = self.place_of_the_row();
        loop {
            let is_read: Option<bool> = with_workspace_context(ws_id, Some(user_id), role, async |_| {
                db::query!(
                    "SELECT state <> 'later' OR later_until <= clock_timestamp() FROM questions
                     WHERE workspace_id = {ws_id} AND id = {id}"
                )
                .scalar()
                .await
            })
            .await?;
            if is_read != Some(false) {
                return self.close(empty()).await;
            }
            tokio::time::sleep(LOOK_AGAIN_AFTER).await;
        }
    }

    fn place_of_the_row(&self) -> (Uuid, i64, WorkspaceRole, Uuid) {
        let CurrentWorkspace {
            workspace,
            member,
            role,
        } = &self.current;
        (workspace.id, member.user_id, *role, self.id)
    }
}

fn empty() -> Value {
    json!({ "is_read": false })
}

/// The card as the page takes it. `blanks` has the names and the forms that the door takes.
fn shown(card: &Card<Uuid>) -> Value {
    json!({
        "is_read": true,
        "action": if card.is_a_cost { Action::CostSave } else { Action::DayClose }.listed().name,
        "blanks": blanks(card),
        "new_people": card.new_people(),
        "open": card.open,
        "not_money": card.not_money,
        "taken_back": card.taken_back,
        "weak": card.weak,
    })
}

fn blanks(card: &Card<Uuid>) -> Value {
    let mut blanks = json!({});
    let mut add = |name: &str, line: Value| match &mut blanks[name] {
        Value::Array(lines) => lines.push(line),
        empty => *empty = json!([line]),
    };
    let mut alone = serde_json::Map::new();
    for (amount, goes) in &card.filled {
        let amount = money_as_typed(amount);
        match goes {
            Goes::DrawerNow => alone.insert("drawer_now".into(), json!(amount)),
            Goes::ITook => alone.insert("i_took".into(), json!(amount)),
            Goes::StaysForTomorrow => alone.insert("stays_for_tomorrow".into(), json!(amount)),
            Goes::SaidTotal => alone.insert("said_total".into(), json!(amount)),
            Goes::CostTotal { what, person, from } => {
                alone.insert("what".into(), json!(what));
                alone.insert("paid_from".into(), json!(from));
                alone.insert("who_got_it".into(), json!(person));
                alone.insert("amount".into(), json!(amount))
            }
            Goes::PaidOut { what, person, from } => {
                let person = person.as_ref().map(written);
                add(
                    "paid_out",
                    json!({ "what": what, "amount": amount, "person": person, "from": from }),
                );
                None
            }
            Goes::WalletIn { place } => {
                add("wallet_in", json!({ "place": place, "amount": amount }));
                None
            }
            Goes::NotPaid { person } => {
                add("not_paid", json!({ "person": written(person), "amount": amount }));
                None
            }
            Goes::OldDebtPaid { person, place } => {
                add(
                    "old_debts_paid",
                    json!({ "person": written(person), "amount": amount, "place": place }),
                );
                None
            }
        };
    }
    blanks.as_object_mut().expect("an object").extend(alone);
    blanks
}

/// A person as a blank takes one: the ID, or the name of somebody new.
fn written(who: &Who<Uuid>) -> Value {
    match who {
        Who::Known(id) => json!(id),
        Who::New(name) => json!(name),
    }
}
