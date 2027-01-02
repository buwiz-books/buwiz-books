//! The phone asks at closing time, and once more at 8.

use app::knock::send::{SendMessageJob, send_messages};
use app::knock::{Due, Knock, ShopClock, ask_for_the_day, due_knock};
use app::mail::KnockMailable;
use app::models::User;
use external_database::finish_once_waited_for;
use external_database::raw_postgres::PgConnection;
use laravel::db;
use laravel::http::client;
use laravel::mail;
use laravel::queue;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, Time};
use phone::{
    ANDROID, IPHONE, PUSH_IS_ON, add_phone, assert_everybody_is_asked, assert_the_knocks_fit, mixed_keys, phone, shown,
    taken,
};
use serde_json::Value;
use shop::{Business, with};

#[path = "support/evening.rs"]
mod evening;
#[path = "support/external_database.rs"]
mod external_database;
#[path = "support/phone.rs"]
mod phone;
#[path = "support/shop.rs"]
mod shop;

const PHONES: &str = "fcm.googleapis.com/*";
const CLOSING_TIME: &str = "2027-01-18T12:30:00Z";
const EIGHT: &str = "2027-01-19T00:00:00Z";

fn with_push() -> Application {
    app::testing::configure().with_envs(PUSH_IS_ON).create()
}

fn without_push() -> Application {
    app::testing::configure()
        .with_envs(PUSH_IS_ON.map(|(name, _)| (name, "")))
        .create()
}

/// The public key of one run of `push:keys` and the private key of another one.
fn with_mixed_keys() -> Application {
    app::testing::configure().with_envs(mixed_keys()).create()
}

fn at(moment: &str) -> Timestamp {
    moment.parse().expect("a moment")
}

/// The Carinderia, which closes at 20:30 from Monday to Saturday and asks Jen. Its first day is January 15, 2027.
async fn carinderia(app: &Application) -> laravel::Result<(Business, Uuid)> {
    let (jen, shop_id) = Business::before_the_start(app, "carinderia", "The Carinderia", json!({})).await?;
    let start = with(
        jen.start_of_the_carinderia(shop_id).await?,
        json!({ "first_day": "2027-01-15" }),
    );
    jen.done("start.numbers", "start-key-1", start, json!({})).await?;
    let who_closes = json!({ "shop": shop_id, "who_closes": jen.owner.id.to_string() });
    jen.save_shop("shop-key-2", with(shop::shop("The Carinderia"), who_closes))
        .await;
    Ok((jen, shop_id))
}

/// The same with the phone of Jen.
async fn with_phone(app: &Application) -> laravel::Result<(Business, Uuid)> {
    let (jen, shop_id) = carinderia(app).await?;
    // The limit for each minute does not take a clock that goes back.
    app.travel_to(at("2027-01-18T04:00:00Z"));
    add_phone(app, &jen.owner, phone(ANDROID)).await.assert_status(201);
    Ok((jen, shop_id))
}

/// What the server does each minute.
async fn minute(app: &Application, moment: &str) -> laravel::Result<()> {
    app.travel_to(at(moment));
    ask_for_the_day().await?;
    send_messages().await
}

/// A minute, after which the invariants hold.
async fn minute_of(jen: &Business, moment: &str, http: &client::HttpFake) -> laravel::Result<()> {
    minute(&jen.app, moment).await?;
    assert_the_knocks_fit(jen.id, taken(http)).await
}

/// The key after the shop, the way and the state of each message.
async fn messages(jen: &Business) -> laravel::Result<Vec<(String, String, String)>> {
    let id = jen.id;
    db::query!(
        "SELECT regexp_replace(subject_key, '^day[.]close:[^:]+:', ''), way, state FROM messages_out
         WHERE workspace_id = {id} ORDER BY subject_key, way DESC"
    )
    .select_as()
    .await
}

fn message(key: &str, way: &str, state: &str) -> (String, String, String) {
    (key.into(), way.into(), state.into())
}

async fn question_states(jen: &Business) -> laravel::Result<Vec<(String, String)>> {
    let id = jen.id;
    db::query!(
        "SELECT blanks->>'day', state FROM questions WHERE workspace_id = {id} AND kind = 'day_close' ORDER BY same_key"
    )
    .select_as()
    .await
}

async fn save_monday(jen: &Business, shop_id: Uuid) -> laravel::Result<String> {
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    jen.done("day.close", "day-key-1", evening, json!({})).await
}

async fn rest(jen: &Business, shop_id: Uuid, day: &str) -> laravel::Result<String> {
    let blanks = json!({ "shop": shop_id, "day": day, "how_often": "once" });
    jen.done("day.rest", &format!("rest-key-{day}"), blanks, json!({}))
        .await
}

fn day(text: &str) -> Date {
    text.parse().expect("a day")
}

/// The table "When a shop asks" of section 14 in `docs/plans/blueprint/steps/step-1.md`. A missing day is written as its
/// date, and a day that is saved, a rest day or a closed weekday is not there.
#[test]
fn every_moment_of_the_table() {
    use Knock::{Evening, Morning};
    const MANILA: &str = "Asia/Manila";
    const NEW_YORK: &str = "America/New_York";
    let (mon, tue) = ("2027-01-18", "2027-01-19");
    #[rustfmt::skip]
    let rows = [
        ("half past eight", "20:30", MANILA, vec![mon], "2027-01-18T12:30:00Z", Some((Evening, mon))),
        ("one minute before", "20:30", MANILA, vec![mon], "2027-01-18T12:29:00Z", None),
        ("one second before", "20:30", MANILA, vec![mon], "2027-01-18T12:29:59Z", None),
        ("down from 8:25 to 9 pm", "20:30", MANILA, vec![mon], "2027-01-18T13:00:00Z", Some((Evening, mon))),
        ("the last second of two hours", "20:30", MANILA, vec![mon], "2027-01-18T14:29:59Z", Some((Evening, mon))),
        ("two hours later", "20:30", MANILA, vec![mon], "2027-01-18T14:30:00Z", None),
        ("down from 8 to 11 pm", "20:30", MANILA, vec![mon], "2027-01-18T15:00:00Z", None),
        ("saved, a rest day or a closed weekday", "20:30", MANILA, vec![], "2027-01-18T12:30:00Z", None),
        ("only an earlier day is missing", "20:30", MANILA, vec!["2027-01-16"], "2027-01-18T12:30:00Z", None),
        ("one minute before 8", "20:30", MANILA, vec![mon, tue], "2027-01-18T23:59:00Z", None),
        ("8 in the morning", "20:30", MANILA, vec![mon, tue], "2027-01-19T00:00:00Z", Some((Morning, mon))),
        ("two hours after 8", "20:30", MANILA, vec![mon, tue], "2027-01-19T02:00:00Z", None),
        ("8 in the morning, saved", "20:30", MANILA, vec![tue], "2027-01-19T00:00:00Z", None),
        ("8 on the second morning", "20:30", MANILA, vec![mon], "2027-01-20T00:00:00Z", None),
        ("closes at 1 am", "01:00", MANILA, vec![mon, tue], "2027-01-18T17:00:00Z", Some((Evening, mon))),
        ("closes at 1 am, before it", "01:00", MANILA, vec![mon, tue], "2027-01-18T16:59:00Z", None),
        ("closes at 1 am, on the evening before", "01:00", MANILA, vec![mon], "2027-01-18T12:30:00Z", None),
        ("closes at midnight", "00:00", MANILA, vec![mon, tue], "2027-01-18T16:00:00Z", Some((Evening, mon))),
        ("closes at 11 pm, asked after midnight", "23:00", MANILA, vec![mon, tue], "2027-01-18T16:30:00Z", Some((Evening, mon))),
        ("closes as the day ends", "04:00", MANILA, vec![mon, tue], "2027-01-18T20:00:00Z", Some((Evening, mon))),
        ("closes at 3:30 am, asked after the day ended", "03:30", MANILA, vec![mon, tue], "2027-01-18T20:30:00Z", Some((Evening, mon))),
        ("closes at 9 am: the evening goes first", "09:00", MANILA, vec![tue], "2027-01-19T01:00:00Z", Some((Evening, tue))),
        ("closes at 9 am, and both days miss", "09:00", MANILA, vec![mon, tue], "2027-01-19T00:30:00Z", Some((Morning, mon))),
        ("another day for a server in UTC", "20:30", NEW_YORK, vec![mon, tue], "2027-01-19T01:30:00Z", Some((Evening, mon))),
        ("clocks go forward", "20:30", NEW_YORK, vec!["2027-03-14"], "2027-03-15T00:30:00Z", Some((Evening, "2027-03-14"))),
        ("clocks go back", "20:30", NEW_YORK, vec!["2027-11-07"], "2027-11-08T01:30:00Z", Some((Evening, "2027-11-07"))),
        ("the hour that is not there", "02:30", NEW_YORK, vec!["2027-03-13"], "2027-03-14T07:30:00Z", Some((Evening, "2027-03-13"))),
        ("the hour that comes twice, first", "01:30", NEW_YORK, vec!["2027-11-06"], "2027-11-07T05:30:00Z", Some((Evening, "2027-11-06"))),
        ("a name with a space", "20:30", " Asia/Manila ", vec![mon], "2027-01-18T12:30:00Z", Some((Evening, mon))),
        ("a zone that nobody knows", "20:30", "Mars/Base", vec![mon], "2027-01-18T20:30:00Z", None),
        ("no zone", "20:30", "", vec![mon], "2027-01-18T20:30:00Z", None),
    ];
    for (name, closes_at, timezone, missing, now, expected) in rows {
        let clock = ShopClock {
            closes_at: closes_at.parse().expect("a time"),
            day_ends_at: Time::constant(4, 0, 0, 0),
            timezone: timezone.into(),
            missing: missing.into_iter().map(day).collect(),
        };
        let now = at(now);
        let due = due_knock(&clock, now);
        assert_eq!(
            due.map(|due| (due.knock, due.day)),
            expected.map(|(knock, date)| (knock, day(date))),
            "{name}"
        );
        if let Some(Due { no_use_after, .. }) = due {
            assert!(
                now < no_use_after && no_use_after <= now.checked_add(2.hours()).expect("a moment"),
                "{name}"
            );
        }
    }
}

/// Every minute of 5 days around a change of the clocks asks for each day once in the evening and once in the morning.
#[test]
fn the_hour_changes_in_new_york() {
    for (from, changes_on) in [
        ("2027-03-12T12:00:00Z", "2027-03-14"),
        ("2027-11-05T12:00:00Z", "2027-11-07"),
    ] {
        for closes_at in ["20:30", "23:30", "00:30", "01:30", "02:30", "03:30"] {
            let clock = ShopClock {
                closes_at: closes_at.parse().expect("a time"),
                day_ends_at: Time::constant(4, 0, 0, 0),
                timezone: "America/New_York".into(),
                missing: vec![day(changes_on)],
            };
            let mut asked: Vec<(Knock, i64)> = Vec::new();
            for minute in 0..5 * 24 * 60 {
                let now = at(from).checked_add(i64::from(minute).minutes()).expect("a moment");
                let Some(due) = due_knock(&clock, now) else { continue };
                assert_eq!(due.day, day(changes_on));
                match asked.last_mut() {
                    Some((knock, minutes)) if *knock == due.knock => *minutes += 1,
                    _ => asked.push((due.knock, 1)),
                }
            }
            // Two hours without a gap are one message, whose key is unique.
            assert_eq!(
                asked,
                [(Knock::Evening, 120), (Knock::Morning, 120)],
                "{changes_on} {closes_at}"
            );
        }
    }
}

#[laravel::test(app = with_push)]
async fn half_past_eight_in_manila(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = with_phone(&app).await?;
    let http = client::fake().with(PHONES, 201).prevent_stray_requests();
    minute_of(&jen, "2027-01-18T12:29:00Z", &http).await?;
    http.assert_nothing_sent();
    assert_eq!(question_states(&jen).await?, []);

    minute_of(&jen, CLOSING_TIME, &http).await?;
    let [request] = http.sent().try_into().expect("1 push");
    assert_eq!(request.url(), ANDROID);
    // Two hours.
    assert_eq!(request.header("ttl"), Some("7200"));
    let path = format!("/w/carinderia/today?shop={shop_id}&day=2027-01-18");
    assert_eq!(
        shown(&request),
        json!({
            "title": "The Carinderia", "body": "How was the day?", "url": path,
            "tag": format!("day.close:{shop_id}:2027-01-18:evening"),
        })
    );
    assert_eq!(messages(&jen).await?, [message("2027-01-18:evening", "push", "sent")]);
    assert_eq!(question_states(&jen).await?, [("2027-01-18".into(), "open".into())]);
    Ok(())
}

#[laravel::test(app = with_push)]
async fn asked_twice_it_is_still_one(app: Application) -> laravel::Result<()> {
    let (jen, _) = with_phone(&app).await?;
    let http = client::fake().with(PHONES, 201).prevent_stray_requests();
    for run in 0..30 {
        minute_of(&jen, &format!("2027-01-18T12:{}:00Z", 30 + run), &http).await?;
    }
    http.assert_sent_count(1);
    assert_eq!(question_states(&jen).await?.len(), 1);
    assert_eq!(messages(&jen).await?.len(), 1);
    Ok(())
}

/// Runs `scenario` with the Carinderia and the phone of Jen in a database of its own. The connection is for a third one.
async fn in_own_database(
    scenario: impl AsyncFnOnce(Business, PgConnection) -> laravel::Result<()>,
) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app_with("knock", &PUSH_IS_ON).await?;
    let url = external_database::database_url(&database)?;
    let app = external_app.clone();
    let outcome = external_app
        .scope(async move || {
            let (jen, _) = with_phone(&app).await?;
            scenario(jen, PgConnection::connect(&url).await?).await
        })
        .await;
    external_database::drop_database(database).await?;
    outcome
}

#[laravel::test]
async fn two_runners_at_the_same_time(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, mut third| {
        let http = client::fake().with(PHONES, 201).prevent_stray_requests();
        jen.app.travel_to(at(CLOSING_TIME));
        third.batch("BEGIN; LOCK TABLE messages_out IN SHARE MODE").await?;
        let (one, other, released) = tokio::join!(
            ask_for_the_day(),
            ask_for_the_day(),
            finish_once_waited_for(&mut third, 2, "")
        );
        released?;
        one?;
        other?;
        http.assert_sent_count(1);
        assert_eq!(messages(&jen).await?, [message("2027-01-18:evening", "push", "sent")]);
        assert_the_knocks_fit(jen.id, 1).await
    })
    .await
}

#[laravel::test]
async fn two_workers_at_the_same_time(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, mut third| {
        let http = client::fake().with(PHONES, 201).prevent_stray_requests();
        jen.app.travel_to(at(CLOSING_TIME));
        let job = waiting_message(&jen).await?;
        third.batch("BEGIN; SELECT id FROM messages_out FOR UPDATE").await?;
        let (one, other, released) = tokio::join!(
            job.clone().handle(),
            job.clone().handle(),
            finish_once_waited_for(&mut third, 2, "")
        );
        released?;
        one?;
        other?;
        http.assert_sent_count(1);
        assert_the_knocks_fit(jen.id, 1).await
    })
    .await
}

/// Asks, and leaves the message to a worker that did not start yet.
async fn waiting_message(jen: &Business) -> laravel::Result<SendMessageJob> {
    let queue = queue::fake();
    ask_for_the_day().await?;
    queue.assert_pushed_times::<SendMessageJob>(1);
    let id = jen.id;
    let row: Option<(i64, Uuid)> =
        db::query!("SELECT to_user_id, id FROM messages_out WHERE workspace_id = {id} AND state = 'waiting'")
            .select_one_as()
            .await?;
    let (user_id, message_id) = row.expect("a message that waits");
    Ok(SendMessageJob {
        workspace_id: id,
        user_id,
        message_id,
    })
}

#[laravel::test(app = with_push)]
async fn already_saved_no_knock(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = with_phone(&app).await?;
    save_monday(&jen, shop_id).await?;
    let http = client::fake();
    minute_of(&jen, CLOSING_TIME, &http).await?;
    minute_of(&jen, EIGHT, &http).await?;
    http.assert_nothing_sent();
    assert_eq!(messages(&jen).await?, []);
    Ok(())
}

#[laravel::test(app = with_push)]
async fn we_were_closed_today(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = with_phone(&app).await?;
    rest(&jen, shop_id, "2027-01-18").await?;
    let http = client::fake();
    minute_of(&jen, CLOSING_TIME, &http).await?;
    minute_of(&jen, EIGHT, &http).await?;
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test(app = with_push)]
async fn a_closed_sunday(app: Application) -> laravel::Result<()> {
    let (jen, _) = with_phone(&app).await?;
    let http = client::fake();
    minute_of(&jen, "2027-01-17T12:30:00Z", &http).await?;
    minute_of(&jen, "2027-01-18T00:00:00Z", &http).await?;
    http.assert_nothing_sent();
    assert_eq!(question_states(&jen).await?, []);
    Ok(())
}

/// What can happen between the question and the sending, by the table "What the sender does".
#[laravel::test(app = with_push)]
async fn saved_between_the_question_and_the_sending(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = with_phone(&app).await?;
    let (id, owner_id) = (jen.id, jen.owner.id as i64);
    let keeper = jen.member("owner").await?;
    let http = client::fake();
    for what in [
        "saved",
        "rest",
        "another closer",
        "nobody closes",
        "no right",
        "shop closed",
        "too late",
    ] {
        db::query!("DELETE FROM messages_out WHERE workspace_id = {id}")
            .delete()
            .await?;
        app.travel_to(at(CLOSING_TIME));
        let job = waiting_message(&jen).await?;
        let mut undo = None;
        match what {
            "saved" => undo = Some(save_monday(&jen, shop_id).await?),
            "rest" => {
                rest(&jen, shop_id, "2027-01-18").await?;
            }
            "another closer" => name_closer(shop_id, Some(keeper.id as i64)).await?,
            "nobody closes" => name_closer(shop_id, None).await?,
            "no right" => set_role(id, owner_id, "viewer").await?,
            "shop closed" => {
                db::query!("UPDATE shops SET closed_on = '2027-01-18' WHERE id = {shop_id}")
                    .update()
                    .await?;
            }
            "too late" => {
                app.travel_to(at("2027-01-18T14:30:00Z"));
            }
            _ => unreachable!(),
        }
        app.job(job).await.assert_succeeded();
        assert_eq!(
            messages(&jen).await?,
            [message("2027-01-18:evening", "push", "not_needed")],
            "{what}"
        );
        assert_the_knocks_fit(id, 0).await?;

        name_closer(shop_id, Some(owner_id)).await?;
        set_role(id, owner_id, "owner").await?;
        db::query!("UPDATE shops SET closed_on = NULL WHERE id = {shop_id}")
            .update()
            .await?;
        db::query!("UPDATE shop_days SET state = 'open' WHERE workspace_id = {id} AND state = 'rest'")
            .update()
            .await?;
        if let Some(receipt) = undo {
            jen.done("undo", &receipt, json!({ "receipt": receipt }), json!({}))
                .await?;
        }
    }
    http.assert_nothing_sent();
    Ok(())
}

async fn name_closer(shop_id: Uuid, user_id: Option<i64>) -> laravel::Result<()> {
    db::query!("UPDATE shops SET asks_user_id = {user_id} WHERE id = {shop_id}")
        .update()
        .await?;
    Ok(())
}

async fn set_role(workspace_id: Uuid, user_id: i64, role: &str) -> laravel::Result<()> {
    db::query!(
        "UPDATE workspace_members SET role = {role} WHERE workspace_id = {workspace_id} AND user_id = {user_id}"
    )
    .update()
    .await?;
    Ok(())
}

/// A save and a rest day close the question, and its receipt says which one it was. A day that is taken back is asked again
/// only when a knock has its moment.
#[laravel::test(app = with_push)]
async fn a_save_closes_the_question_of_its_day(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = with_phone(&app).await?;
    let http = client::fake().with(PHONES, 201);
    let asked = |state: &str| vec![("2027-01-18".to_string(), state.to_string())];
    minute_of(&jen, CLOSING_TIME, &http).await?;
    let receipt = save_monday(&jen, shop_id).await?;
    assert_eq!(question_states(&jen).await?, asked("done"));
    let closed_by: Option<(Option<Uuid>, Option<i64>)> =
        db::query!("SELECT receipt_id, answered_by FROM questions WHERE kind = 'day_close'")
            .select_one_as()
            .await?;
    assert_eq!(closed_by, Some((Some(receipt.parse()?), Some(jen.owner.id as i64))));

    jen.done("undo", &receipt, json!({ "receipt": receipt }), json!({}))
        .await?;
    assert_eq!(question_states(&jen).await?, asked("done"));
    minute_of(&jen, "2027-01-18T12:31:00Z", &http).await?;
    assert_eq!(question_states(&jen).await?, asked("open"));
    http.assert_sent_count(1);
    minute_of(&jen, EIGHT, &http).await?;
    http.assert_sent_count(2);
    rest(&jen, shop_id, "2027-01-18").await?;
    assert_eq!(question_states(&jen).await?, asked("done"));
    assert_the_knocks_fit(jen.id, 2).await
}

#[laravel::test(app = with_push)]
async fn once_more_at_eight(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = with_phone(&app).await?;
    let http = client::fake().with(PHONES, 201).prevent_stray_requests();
    minute_of(&jen, CLOSING_TIME, &http).await?;
    minute_of(&jen, "2027-01-18T23:59:00Z", &http).await?;
    http.assert_sent_count(1);
    for moment in [EIGHT, "2027-01-19T00:01:00Z", "2027-01-19T01:59:00Z"] {
        minute_of(&jen, moment, &http).await?;
    }
    let [_, morning] = http.sent().try_into().expect("1 morning message");
    assert_eq!(
        shown(&morning)["body"],
        "Yesterday: closed, or shall we type the total?"
    );
    assert_eq!(
        shown(&morning)["url"],
        format!("/w/carinderia/today?shop={shop_id}&day=2027-01-18")
    );

    // January 19 is a day of its own. Once that one is a rest day, nobody asks for January 18 again.
    rest(&jen, shop_id, "2027-01-19").await?;
    minute_of(&jen, "2027-01-19T12:30:00Z", &http).await?;
    minute_of(&jen, "2027-01-20T00:00:00Z", &http).await?;
    http.assert_sent_count(2);
    assert_eq!(question_states(&jen).await?, [("2027-01-18".into(), "open".into())]);
    Ok(())
}

#[laravel::test(app = with_push)]
async fn the_server_was_down(app: Application) -> laravel::Result<()> {
    // From 8 to 11 pm.
    let (jen, _) = with_phone(&app).await?;
    let http = client::fake().with(PHONES, 201).prevent_stray_requests();
    minute_of(&jen, "2027-01-18T11:59:00Z", &http).await?;
    minute_of(&jen, "2027-01-18T15:00:00Z", &http).await?;
    http.assert_nothing_sent();
    minute_of(&jen, EIGHT, &http).await?;
    http.assert_sent_count(1);
    assert_eq!(messages(&jen).await?, [message("2027-01-18:morning", "push", "sent")]);
    // From 8:25 to 9 pm, on January 19.
    minute_of(&jen, "2027-01-19T12:25:00Z", &http).await?;
    http.assert_sent_count(1);
    minute_of(&jen, "2027-01-19T13:00:00Z", &http).await?;
    http.assert_sent_count(2);
    Ok(())
}

/// A worker that stops after it took a message leaves it to the next try.
#[laravel::test(app = with_push)]
async fn a_worker_that_stopped_leaves_its_message(app: Application) -> laravel::Result<()> {
    let (jen, _) = with_phone(&app).await?;
    app.travel_to(at(CLOSING_TIME));
    let job = waiting_message(&jen).await?;
    let id = job.message_id;
    // What the first transaction of a try writes.
    db::query!("UPDATE messages_out SET tries = 1, next_try_at = '2027-01-18T12:31:00Z' WHERE id = {id}")
        .update()
        .await?;
    let http = client::fake().with(PHONES, 201).prevent_stray_requests();
    minute_of(&jen, "2027-01-18T12:30:59Z", &http).await?;
    http.assert_nothing_sent();
    minute_of(&jen, "2027-01-18T12:31:00Z", &http).await?;
    http.assert_sent_count(1);

    // The last try was taken, and nobody knows its end. A mail asks.
    let mails = mail::fake();
    db::query!("UPDATE messages_out SET state = 'waiting', sent_at = NULL, tries = 4 WHERE id = {id}")
        .update()
        .await?;
    minute(&app, "2027-01-18T13:10:00Z").await?;
    http.assert_sent_count(1);
    mails.assert_sent_times::<KnockMailable>(1);
    assert_eq!(
        messages(&jen).await?,
        [
            message("2027-01-18:evening", "push", "failed"),
            message("2027-01-18:evening", "mail", "sent"),
        ]
    );
    assert_everybody_is_asked().await
}

#[laravel::test(app = with_push)]
async fn the_closing_hour_was_changed(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = with_phone(&app).await?;
    let http = client::fake().with(PHONES, 201).prevent_stray_requests();
    minute_of(&jen, CLOSING_TIME, &http).await?;
    let later = json!({ "shop": shop_id, "closes_at": "21:30", "who_closes": jen.owner.id.to_string() });
    jen.save_shop("shop-key-3", with(shop::shop("The Carinderia"), later))
        .await;
    minute_of(&jen, "2027-01-18T13:30:00Z", &http).await?;
    http.assert_sent_count(1);
    Ok(())
}

#[laravel::test(app = with_push)]
async fn a_shop_that_closes_after_midnight(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = with_phone(&app).await?;
    let late = json!({ "shop": shop_id, "closes_at": "01:00", "who_closes": jen.owner.id.to_string() });
    jen.save_shop("shop-key-3", with(shop::shop("The Carinderia"), late))
        .await;
    let http = client::fake().with(PHONES, 201).prevent_stray_requests();
    minute_of(&jen, CLOSING_TIME, &http).await?;
    http.assert_nothing_sent();
    // 1:00 on January 19.
    minute_of(&jen, "2027-01-18T17:00:00Z", &http).await?;
    assert_eq!(messages(&jen).await?, [message("2027-01-18:evening", "push", "sent")]);
    Ok(())
}

#[laravel::test(app = with_push)]
async fn one_bad_time_zone_stops_nobody(app: Application) -> laravel::Result<()> {
    let (bad, _) = with_phone(&app).await?;
    let bad_id = bad.id;
    db::query!("UPDATE workspaces SET timezone = 'Mars/Base' WHERE id = {bad_id}")
        .update()
        .await?;
    // Another business of the same person.
    app.travel_to(at("2027-01-21T04:00:00Z"));
    let (slug, name) = ("carwash", "The Carwash");
    let answer = app
        .post("/workspaces")
        .acting_as(&bad.owner)
        .json(json!({ "name": slug, "slug": slug, "functional_currency": "PHP", "coa_preset": "philippines_smb_non_vat" }))
        .await;
    let id = shop::id_of(&answer.json()["workspace"]["id"]);
    let owner = User::find(bad.owner.id).await?.expect("Jen");
    let good = Business {
        app: app.clone(),
        owner,
        id,
        slug,
    };
    let shop_id = good.save_shop("shop-key-1", shop::shop(name)).await;
    let start = with(
        good.start_of_the_carwash(shop_id).await?,
        json!({ "owed_to_us": [], "we_owe": [] }),
    );
    good.done("start.numbers", "start-key-1", start, json!({})).await?;
    name_closer(shop_id, Some(good.owner.id as i64)).await?;

    let http = client::fake().with(PHONES, 201).prevent_stray_requests();
    minute_of(&good, CLOSING_TIME, &http).await?;
    // The evening in UTC.
    minute_of(&good, "2027-01-18T20:30:00Z", &http).await?;
    assert_eq!(messages(&good).await?, [message("2027-01-18:evening", "push", "sent")]);
    assert_eq!(messages(&bad).await?, []);
    Ok(())
}

#[laravel::test(app = with_push)]
async fn the_phone_does_not_answer(app: Application) -> laravel::Result<()> {
    let (jen, _) = with_phone(&app).await?;
    // The phone does not exist any more.
    let mails = mail::fake();
    let http = client::fake().with(PHONES, 410).prevent_stray_requests();
    minute_of(&jen, CLOSING_TIME, &http).await?;
    minute_of(&jen, "2027-01-18T12:31:00Z", &http).await?;
    http.assert_sent_count(1);
    mails.assert_sent_times::<KnockMailable>(1);
    mails.assert_sent_to::<KnockMailable>("carinderia@example.com");
    let gone = vec![
        message("2027-01-18:evening", "push", "failed"),
        message("2027-01-18:evening", "mail", "sent"),
    ];
    assert_eq!(messages(&jen).await?, gone);
    let listed: Option<i64> = db::query!("SELECT COUNT(*) FROM phones WHERE gone_at IS NULL")
        .scalar()
        .await?;
    assert_eq!(listed, Some(0));
    drop(http);

    // The phone is added again, and its service has trouble on the next evening.
    add_phone(&app, &jen.owner, phone(ANDROID)).await.assert_status(201);
    let http = client::fake().with(PHONES, 503).prevent_stray_requests();
    let mut tried = Vec::new();
    for minute in 0..60 {
        let before = http.sent().len();
        minute_of(&jen, &format!("2027-01-19T12:{minute:02}:00Z"), &http).await?;
        if http.sent().len() > before {
            tried.push(minute);
        }
    }
    mails.assert_sent_times::<KnockMailable>(1);
    minute_of(&jen, "2027-01-19T13:06:00Z", &http).await?;
    minute_of(&jen, "2027-01-19T13:07:00Z", &http).await?;
    // 12:30, then after 1, 5 and 30 minutes.
    assert_eq!(tried, [30, 31, 36]);
    http.assert_sent_count(4);
    minute_of(&jen, "2027-01-19T14:00:00Z", &http).await?;
    http.assert_sent_count(4);
    mails.assert_sent_times::<KnockMailable>(2);
    let silent = vec![
        message("2027-01-19:evening", "push", "failed"),
        message("2027-01-19:evening", "mail", "sent"),
    ];
    let expected = [gone, silent].concat();
    assert_eq!(messages(&jen).await?, expected);
    Ok(())
}

/// The table "What a phone answers": one phone that rings is enough, and a mail goes at once when none is left.
#[laravel::test(app = with_push)]
async fn two_phones_of_one_person(app: Application) -> laravel::Result<()> {
    let (jen, _) = with_phone(&app).await?;
    let id = jen.id;
    let mails = mail::fake();
    let mut mailed = 0;
    for (android, iphone, state, left, mail) in [
        (201, 201, "sent", 2, false),
        (201, 410, "sent", 1, false),
        (201, 503, "sent", 2, false),
        (404, 410, "failed", 0, true),
        (401, 403, "failed", 0, true),
        (403, 201, "sent", 1, false),
        (410, 503, "waiting", 1, false),
        (403, 503, "waiting", 1, false),
        (400, 429, "waiting", 2, false),
        (503, 503, "waiting", 2, false),
    ] {
        db::query!("DELETE FROM messages_out WHERE workspace_id = {id}")
            .delete()
            .await?;
        for address in [ANDROID, IPHONE] {
            add_phone(&app, &jen.owner, phone(address)).await.assert_status(201);
        }
        let http = client::fake()
            .with(PHONES, android)
            .with("web.push.apple.com/*", iphone);
        app.travel_to(at(CLOSING_TIME));
        ask_for_the_day().await?;
        http.assert_sent_count(2);
        let push = messages(&jen).await?.remove(0);
        assert_eq!(push, message("2027-01-18:evening", "push", state), "{android} {iphone}");
        let phones: Option<i64> = db::query!("SELECT COUNT(*) FROM phones WHERE gone_at IS NULL")
            .scalar()
            .await?;
        assert_eq!(phones, Some(left), "{android} {iphone}");
        mailed += usize::from(mail);
        mails.assert_sent_times::<KnockMailable>(mailed);
        assert_everybody_is_asked().await?;
    }
    Ok(())
}

/// What is stored of the first phone is of no use, so it is gone, and the second one rings once.
#[laravel::test(app = with_push)]
async fn one_phone_never_stops_another(app: Application) -> laravel::Result<()> {
    let (jen, _) = with_phone(&app).await?;
    let mails = mail::fake();
    let unreadable = [
        (
            "locked with an older app key",
            ANDROID,
            "locked with an older app key".to_string(),
        ),
        ("no keys", ANDROID, laravel::crypt::encrypt_string("{}")?),
        (
            "keys of no phone",
            ANDROID,
            laravel::crypt::encrypt_string(r#"{"p256dh":"AAAA","auth":"AAAA"}"#)?,
        ),
        ("an address of nobody", "https://example.com/push", String::new()),
    ];
    for (name, address, keys) in unreadable {
        for (phones, rings, mailed) in [(vec![ANDROID, IPHONE], 1, 0), (vec![ANDROID], 0, 1)] {
            db::query!("DELETE FROM messages_out").delete().await?;
            db::query!("DELETE FROM phones").delete().await?;
            for phone_address in phones {
                add_phone(&app, &jen.owner, phone(phone_address))
                    .await
                    .assert_status(201);
            }
            db::query!(
                "UPDATE phones SET address = {address}, keys = COALESCE(NULLIF({keys}, ''), keys) WHERE address = {ANDROID}"
            )
            .update()
            .await?;
            let before = mails.sent::<KnockMailable>().len();
            let http = client::fake()
                .with("web.push.apple.com/*", 201)
                .prevent_stray_requests();
            for moment in [CLOSING_TIME, "2027-01-18T12:31:00Z", "2027-01-18T12:36:00Z"] {
                minute_of(&jen, moment, &http).await?;
            }
            http.assert_sent_count(rings);
            assert_eq!(mails.sent::<KnockMailable>().len() - before, mailed, "{name}");
            let listed: Vec<String> = db::query!("SELECT address FROM phones WHERE gone_at IS NULL")
                .select_as::<(String,)>()
                .await?
                .into_iter()
                .map(|(address,)| address)
                .collect();
            assert_eq!(listed, vec![IPHONE; rings], "{name}");
        }
    }
    Ok(())
}

/// The phones were added with other keys than the server has now.
#[laravel::test(app = with_push)]
async fn the_server_has_new_keys(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = with_phone(&app).await?;
    let mails = mail::fake();
    let http = client::fake().with(PHONES, 403).prevent_stray_requests();
    minute_of(&jen, CLOSING_TIME, &http).await?;
    minute_of(&jen, "2027-01-18T12:31:00Z", &http).await?;
    http.assert_sent_count(1);
    mails.assert_sent_times::<KnockMailable>(1);
    assert_eq!(
        offer(&app, &jen.owner).await,
        json!({ "key": phone::SERVER_PUBLIC, "shops": [shop_id], "marks": [] })
    );
    Ok(())
}

#[laravel::test(app = with_mixed_keys)]
async fn two_keys_that_are_no_pair_turn_push_off(app: Application) -> laravel::Result<()> {
    let (jen, _) = carinderia(&app).await?;
    app.travel_to(at("2027-01-18T04:00:00Z"));
    add_phone(&app, &jen.owner, phone(ANDROID)).await.assert_status(422);
    assert!(!app::push::is_on());
    assert_eq!(offer(&app, &jen.owner).await, Value::Null);
    let (mails, http) = (mail::fake(), client::fake());
    minute_of(&jen, CLOSING_TIME, &http).await?;
    http.assert_nothing_sent();
    mails.assert_sent_times::<KnockMailable>(1);
    mails.assert_sent_where::<KnockMailable>(|sent| !advises_a_phone(sent.text()));
    Ok(())
}

/// A knock that was not needed for a while asks as soon as it is due again, by the way that the person has then.
#[laravel::test(app = with_push)]
async fn needed_again(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = with_phone(&app).await?;
    let http = client::fake().with(PHONES, 201).prevent_stray_requests();
    app.travel_to(at(CLOSING_TIME));
    let job = waiting_message(&jen).await?;
    let receipt = save_monday(&jen, shop_id).await?;
    app.job(job).await.assert_succeeded();
    jen.done("undo", &receipt, json!({ "receipt": receipt }), json!({}))
        .await?;
    http.assert_nothing_sent();
    for moment in ["2027-01-18T12:40:00Z", "2027-01-18T12:41:00Z"] {
        minute_of(&jen, moment, &http).await?;
    }
    http.assert_sent_count(1);
    assert_eq!(messages(&jen).await?, [message("2027-01-18:evening", "push", "sent")]);

    // On the next evening the phone is gone by the time of the Undo.
    let mails = mail::fake();
    app.travel_to(at("2027-01-19T12:30:00Z"));
    let job = waiting_message(&jen).await?;
    name_closer(shop_id, None).await?;
    app.job(job).await.assert_succeeded();
    name_closer(shop_id, Some(jen.owner.id as i64)).await?;
    db::query!("DELETE FROM phones").delete().await?;
    minute_of(&jen, "2027-01-19T12:31:00Z", &http).await?;
    mails.assert_sent_times::<KnockMailable>(1);
    assert_eq!(
        messages(&jen).await?[1..],
        [
            message("2027-01-19:evening", "push", "not_needed"),
            message("2027-01-19:evening", "mail", "sent"),
        ]
    );
    Ok(())
}

fn advises_a_phone(text: Option<&str>) -> bool {
    text.expect("a text").contains("Add your phone in your account")
}

/// The table "What the mail advises".
#[laravel::test(app = with_push)]
async fn a_mail_advises_only_what_the_app_offers(app: Application) -> laravel::Result<()> {
    let (jen, _) = carinderia(&app).await?;
    let silent = client::fake().with(PHONES, 503).prevent_stray_requests();
    let mails = mail::fake();
    minute_of(&jen, CLOSING_TIME, &silent).await?;
    // The phone is on the list now, and it does not answer.
    add_phone(&app, &jen.owner, phone(ANDROID)).await.assert_status(201);
    for moment in ["12:30", "12:31", "12:36", "13:06"] {
        minute_of(&jen, &format!("2027-01-19T{moment}:00Z"), &silent).await?;
    }
    let advice: Vec<bool> = mails
        .sent::<KnockMailable>()
        .iter()
        .map(|mail| advises_a_phone(mail.text()))
        .collect();
    assert_eq!(advice, [true, false]);
    mails.assert_sent_where::<KnockMailable>(|sent| advises_a_phone(sent.text()));
    mails.assert_sent_where::<KnockMailable>(|sent| !advises_a_phone(sent.text()));
    Ok(())
}

#[laravel::test(app = without_push)]
async fn without_a_phone_a_mail_asks(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let owner_id = jen.owner.id as i64;
    db::query!("UPDATE users SET locale = 'fil' WHERE id = {owner_id}")
        .update()
        .await?;
    let (mails, http) = (mail::fake(), client::fake());
    for moment in [CLOSING_TIME, "2027-01-18T12:31:00Z", EIGHT, "2027-01-19T00:01:00Z"] {
        minute_of(&jen, moment, &http).await?;
    }
    http.assert_nothing_sent();
    mails.assert_sent_times::<KnockMailable>(2);
    let path = format!("/w/carinderia/today?shop={shop_id}&day=2027-01-18");
    for subject in [
        "The Carinderia: Kumusta ang araw?",
        "The Carinderia: Kahapon: sarado, o ita-type natin ang total?",
    ] {
        mails.assert_sent_where::<KnockMailable>(|sent| {
            // Push is off, so there is no word about a phone: the text ends with the page.
            sent.subject() == subject && sent.text().is_some_and(|text| text.ends_with(&path))
        });
    }
    Ok(())
}

#[laravel::test(app = with_push)]
async fn a_removed_person_gets_nothing(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = with_phone(&app).await?;
    let keeper = jen.member("admin").await?;
    add_phone(&app, &keeper, phone(IPHONE)).await.assert_status(201);
    name_closer(shop_id, Some(keeper.id as i64)).await?;
    app.travel_to(at(CLOSING_TIME));
    let job = waiting_message(&jen).await?;
    let (id, keeper_id) = (jen.id, keeper.id as i64);
    let member: Option<Uuid> =
        db::query!("SELECT id FROM workspace_members WHERE workspace_id = {id} AND user_id = {keeper_id}")
            .scalar()
            .await?;
    app.delete(format!("/w/carinderia/members/{}", member.expect("a member")))
        .acting_as(&jen.owner)
        .header("X-Books-Person", jen.owner.id.to_string())
        .await
        .assert_status(200);
    // In the same save, before anybody tries to send it.
    assert_eq!(
        messages(&jen).await?,
        [message("2027-01-18:evening", "push", "not_needed")]
    );
    let http = client::fake();
    app.job(job).await.assert_succeeded();
    minute_of(&jen, "2027-01-18T12:31:00Z", &http).await?;
    minute_of(&jen, EIGHT, &http).await?;
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test(app = with_push)]
async fn the_words_have_no_amount(app: Application) -> laravel::Result<()> {
    let (jen, _) = with_phone(&app).await?;
    let owner_id = jen.owner.id as i64;
    let http = client::fake().with(PHONES, 201);
    for (locale, moments) in [
        ("en", [CLOSING_TIME, EIGHT]),
        ("fil", ["2027-01-19T12:30:00Z", "2027-01-20T00:00:00Z"]),
    ] {
        db::query!("UPDATE users SET locale = {locale} WHERE id = {owner_id}")
            .update()
            .await?;
        for moment in moments {
            minute_of(&jen, moment, &http).await?;
        }
    }
    let shown: Vec<Value> = http.sent().iter().map(shown).collect();
    let bodies: Vec<&str> = shown.iter().filter_map(|knock| knock["body"].as_str()).collect();
    assert_eq!(
        bodies,
        [
            "How was the day?",
            "Yesterday: closed, or shall we type the total?",
            "Kumusta ang araw?",
            "Kahapon: sarado, o ita-type natin ang total?",
        ]
    );
    for knock in &shown {
        let fields: Vec<&String> = knock.as_object().expect("an object").keys().collect();
        assert_eq!(fields, ["title", "body", "url", "tag"]);
        assert_eq!(knock["title"], "The Carinderia");
        let words = format!("{}{}", knock["title"], knock["body"]);
        assert!(
            !words.contains(|letter: char| letter.is_ascii_digit() || letter == '₱'),
            "{words}"
        );
        // Everybody in the first numbers of the shop.
        for name in ["Kiko", "Tess", "Nene", "Carwash"] {
            assert!(!words.contains(name), "{words}");
        }
    }
    Ok(())
}

#[laravel::test(app = with_push)]
async fn another_business_sees_nothing(app: Application) -> laravel::Result<()> {
    use app::models::WorkspaceRole;
    use app::tenancy::with_workspace_context;
    let (jen, _) = with_phone(&app).await?;
    let http = client::fake().with(PHONES, 201);
    minute_of(&jen, CLOSING_TIME, &http).await?;
    let stranger = Business::without_vat(&app, "stranger").await?;
    let seen = async |workspace_id: Uuid, user: &User| {
        let user_id = user.id as i64;
        with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
            let counts: Option<(i64, i64, i64)> = db::query!(
                "SELECT (SELECT COUNT(*) FROM messages_out), (SELECT COUNT(*) FROM phones),
                        (SELECT COUNT(*) FROM questions WHERE kind = 'day_close')"
            )
            .select_one_as()
            .await?;
            Ok(counts.expect("three counts"))
        })
        .await
    };
    assert_eq!(seen(stranger.id, &stranger.owner).await?, (0, 0, 0));
    assert_eq!(seen(jen.id, &jen.owner).await?, (1, 1, 1));
    // A phone is a row of its person, also in the same business.
    assert_eq!(seen(jen.id, &stranger.owner).await?, (1, 0, 1));
    Ok(())
}

#[laravel::test(app = with_push)]
async fn a_practice_business_is_quiet(app: Application) -> laravel::Result<()> {
    let (jen, _) = with_phone(&app).await?;
    let id = jen.id;
    db::query!("UPDATE workspaces SET is_practice = true WHERE id = {id}")
        .update()
        .await?;
    let (mails, http) = (mail::fake(), client::fake());
    minute_of(&jen, CLOSING_TIME, &http).await?;
    minute_of(&jen, EIGHT, &http).await?;
    http.assert_nothing_sent();
    mails.assert_nothing_sent();
    Ok(())
}

async fn offer(app: &Application, person: &User) -> Value {
    let page = app
        .get("/w/carinderia/today")
        .acting_as(person)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .await;
    page.json()["props"]["knock"].clone()
}

/// The page Today offers the knock only to the person whom a shop asks, and knows their phones by a mark.
#[laravel::test(app = with_push)]
async fn the_page_offers_the_knock_to_who_closes(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let keeper = jen.member("admin").await?;
    let offer = async |person: &User| offer(&app, person).await;
    assert_eq!(
        offer(&jen.owner).await,
        json!({ "key": phone::SERVER_PUBLIC, "shops": [shop_id], "marks": [] })
    );
    assert_eq!(offer(&keeper).await, Value::Null);
    add_phone(&app, &jen.owner, phone(ANDROID)).await.assert_status(201);
    // SHA-256 of the address.
    let mark = offer(&jen.owner).await["marks"][0].clone();
    assert_eq!(mark.as_str().map(str::len), Some(64));
    name_closer(shop_id, Some(keeper.id as i64)).await?;
    assert_eq!(offer(&jen.owner).await, Value::Null);
    assert_eq!(offer(&keeper).await["marks"], json!([]));
    // The page holds only what the person may use, and a viewer is never asked.
    set_role(jen.id, keeper.id as i64, "viewer").await?;
    assert_eq!(offer(&keeper).await, Value::Null);
    Ok(())
}
