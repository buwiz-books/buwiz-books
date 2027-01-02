//! The phone asks at closing time, and once more at 8.

use std::collections::BTreeMap;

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
use outside::{Happens, Knocked, MAIL_OVER_HTTP, Outside, Random, Shared, assert_everybody_is_asked, listen, look};
use phone::{
    ANDROID, IPHONE, PUSH_IS_ON, SERVER_PUBLIC, add_phone, assert_the_knocks_fit, is_phone_of, mixed_keys, phone,
    shown, taken,
};
use serde_json::Value;
use shop::{Business, with};

#[path = "support/evening.rs"]
mod evening;
#[path = "support/external_database.rs"]
mod external_database;
#[path = "support/outside.rs"]
mod outside;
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
        ("closes at 8:30 am, and both days miss", "08:30", MANILA, vec![mon, tue], "2027-01-19T00:29:00Z", Some((Morning, mon))),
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
        if let Some(Due {
            no_use_after,
            next_knock,
            ..
        }) = due
        {
            assert!(
                now < no_use_after && no_use_after <= now.checked_add(2.hours()).expect("a moment"),
                "{name}"
            );
            assert!(
                no_use_after < next_knock && next_knock <= now.checked_add(24.hours()).expect("a moment"),
                "{name}: a mail has until {next_knock}"
            );
        }
    }
}

/// The knocks that a shop has on 12 days, written out one after the other.
fn knocks_around(shop: &ShopClock, middle: Date) -> Vec<Timestamp> {
    let eight = Time::constant(8, 0, 0, 0);
    let mut knocks = Vec::new();
    for days in -5..7_i64 {
        let day = middle.checked_add(days.days()).expect("a day");
        let over = i64::from(shop.closes_at <= shop.day_ends_at);
        let morning = 1 + i64::from(shop.day_ends_at > eight);
        for (later, time) in [(over, shop.closes_at), (morning, eight)] {
            let date = day.checked_add(later.days()).expect("a day");
            let moment = date.to_datetime(time).in_tz(&shop.timezone).expect("a moment");
            knocks.push(moment.timestamp());
        }
    }
    knocks
}

fn half_hour(of_48: usize) -> Time {
    let minutes = i64::try_from(30 * of_48).expect("minutes");
    Time::midnight().checked_add(minutes.minutes()).expect("a time")
}

/// Whatever the hours of a shop are, its next knock is later than `after`, is the earliest such one of the list, and is a
/// moment at which the shop asks when its days are missing.
#[test]
fn the_next_knock_is_the_earliest_one_after() {
    let mut random = Random(1);
    for closes_at in 0..48 {
        for day_ends_at in 0..48 {
            for (timezone, middle) in [
                ("Asia/Manila", "2027-01-18"),
                ("America/New_York", "2027-03-14"),
                ("America/New_York", "2027-11-07"),
            ] {
                let middle = day(middle);
                let mut clock = ShopClock {
                    closes_at: half_hour(closes_at),
                    day_ends_at: half_hour(day_ends_at),
                    timezone: timezone.into(),
                    missing: (-5..7_i64)
                        .map(|days| middle.checked_add(days.days()).expect("a day"))
                        .collect(),
                };
                let minutes = i64::try_from(random.below(2 * 24 * 60)).expect("minutes");
                let noon = at(&format!("{middle}T12:00:00Z"));
                let knocks = knocks_around(&clock, middle);
                // Any moment, and the moment of a knock itself.
                let any = noon.checked_add((minutes - 24 * 60).minutes()).expect("a moment");
                let of_a_knock = knocks[8 + random.below(6)];
                for after in [any, of_a_knock] {
                    let next = clock.next_knock(after);
                    let earliest = knocks.iter().filter(|moment| **moment > after).min();
                    assert_eq!(Some(&next), earliest, "{clock:?} after {after}");
                    assert!(due_knock(&clock, next).is_some(), "{clock:?} at {next}");
                }
                clock.timezone = "Mars/Base".into();
                assert!(clock.next_knock(any) > any);
            }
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
    Ok(())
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
        (401, 403, "waiting", 2, false),
        (403, 201, "sent", 2, false),
        (410, 503, "waiting", 1, false),
        (403, 503, "waiting", 2, false),
        (400, 429, "waiting", 2, false),
        (413, 500, "waiting", 2, false),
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
    }
    Ok(())
}

/// What is stored of the first phone is of no use. The second one rings once, and without it a mail asks after 4 tries.
/// Nobody said that the address is gone, so the phone stays on the list.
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
            for minute in ["12:30", "12:31", "12:36", "13:06"] {
                minute_of(&jen, &format!("2027-01-18T{minute}:00Z"), &http).await?;
            }
            http.assert_sent_count(rings);
            assert_eq!(mails.sent::<KnockMailable>().len() - before, mailed, "{name}");
            let listed: Option<i64> = db::query!("SELECT COUNT(*) FROM phones WHERE gone_at IS NULL")
                .scalar()
                .await?;
            assert_eq!(listed, Some(i64::try_from(rings)? + 1), "{name}");
        }
    }
    Ok(())
}

/// A phone that was added with another key than the server has now counts as no phone, until it is added again.
#[laravel::test(app = with_push)]
async fn the_server_has_new_keys(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = with_phone(&app).await?;
    db::query!("UPDATE phones SET server_key = 'an earlier key'")
        .update()
        .await?;
    let offers = |marks: Value| json!({ "key": SERVER_PUBLIC, "shops": [shop_id], "marks": marks });
    assert_eq!(offer(&app, &jen.owner).await, offers(json!([])));
    let mails = mail::fake();
    let http = client::fake().with(PHONES, 201).prevent_stray_requests();
    minute_of(&jen, CLOSING_TIME, &http).await?;
    http.assert_nothing_sent();
    mails.assert_sent_times::<KnockMailable>(1);
    mails.assert_sent_where::<KnockMailable>(|sent| advises_a_phone(sent.text()));

    // An open page still has the key of before.
    let old = with(phone(ANDROID), json!({ "server_key": "an earlier key" }));
    add_phone(&app, &jen.owner, old).await.assert_status(422);
    add_phone(&app, &jen.owner, phone(ANDROID)).await.assert_status(201);
    assert_eq!(offer(&app, &jen.owner).await["marks"].as_array().map(Vec::len), Some(1));
    minute_of(&jen, EIGHT, &http).await?;
    http.assert_sent_count(1);
    Ok(())
}

/// The server is down from 7:50 to 9:30, and then no phone answers: the mail goes after the last try of the two hours.
#[laravel::test(app = with_push)]
async fn a_try_without_success_ends_in_a_mail_also_late(app: Application) -> laravel::Result<()> {
    let (jen, _) = with_phone(&app).await?;
    let mails = mail::fake();
    let http = client::fake().with(PHONES, 503).prevent_stray_requests();
    for (minute, mailed) in [("01:30", 0), ("01:31", 0), ("01:36", 1), ("02:06", 1)] {
        minute_of(&jen, &format!("2027-01-19T{minute}:00Z"), &http).await?;
        mails.assert_sent_times::<KnockMailable>(mailed);
    }
    http.assert_sent_count(3);

    // Down from 8:31 to 11 pm, when the two hours are over.
    minute_of(&jen, "2027-01-19T12:30:00Z", &http).await?;
    minute_of(&jen, "2027-01-19T15:00:00Z", &http).await?;
    http.assert_sent_count(4);
    mails.assert_sent_times::<KnockMailable>(2);
    Ok(())
}

/// 10 phones are more than are called at the same time, and each of them rings once.
#[laravel::test(app = with_push)]
async fn a_full_list_of_phones_rings(app: Application) -> laravel::Result<()> {
    let (jen, _) = with_phone(&app).await?;
    for at in 1..10 {
        add_phone(&app, &jen.owner, phone(&format!("{ANDROID}-{at}")))
            .await
            .assert_status(201);
    }
    let http = client::fake().with(PHONES, 201).prevent_stray_requests();
    minute(&app, CLOSING_TIME).await?;
    let called: std::collections::BTreeSet<String> = http.sent().iter().map(|request| request.url().into()).collect();
    assert_eq!((called.len(), http.sent().len()), (10, 10));
    assert_eq!(messages(&jen).await?, [message("2027-01-18:evening", "push", "sent")]);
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

/// The server stops after the phone rang or the mail was taken, and before it writes "sent". Two are harmless, and none
/// is not: the next try asks again, once.
#[laravel::test(app = with_push)]
async fn a_server_that_stops_before_it_writes_sent_asks_again(app: Application) -> laravel::Result<()> {
    let (jen, _) = with_phone(&app).await?;
    let (http, mails) = (client::fake().with(PHONES, 201).prevent_stray_requests(), mail::fake());
    for (way, evening) in [("push", "2027-01-18"), ("mail", "2027-01-19")] {
        if way == "mail" {
            db::query!("DELETE FROM phones").delete().await?;
        }
        let asks = || http.sent().len() + mails.sent::<KnockMailable>().len();
        let before = asks();
        for (time, expected) in [("12:30", 1), ("12:31", 2), ("12:32", 2)] {
            minute(&app, &format!("{evening}T{time}:00Z")).await?;
            assert_eq!(asks() - before, expected, "{way} at {time}");
            if time == "12:30" {
                let key = format!("%{evening}:evening");
                // What only the last transaction of a try writes.
                db::query!("UPDATE messages_out SET state = 'waiting', sent_at = NULL WHERE subject_key LIKE {key}")
                    .update()
                    .await?;
            }
        }
        assert_eq!(
            messages(&jen).await?.last(),
            Some(&message(&format!("{evening}:evening"), way, "sent"))
        );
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

/// A shop that closes at 9 in the morning. Its person has no phone, so a mail asks, also when the day after is done.
#[laravel::test(app = with_push)]
async fn a_shop_that_closes_in_the_morning(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    db::query!("UPDATE shops SET closes_at = '09:00' WHERE id = {shop_id}")
        .update()
        .await?;
    let mails = mail::fake();
    for (is_done, mailed) in [(false, 1), (true, 2)] {
        db::query!("DELETE FROM messages_out").delete().await?;
        // Tuesday began at 4:00.
        app.travel_to(at("2027-01-18T23:00:00Z"));
        if is_done {
            rest(&jen, shop_id, "2027-01-19").await?;
        }
        minute(&app, EIGHT).await?;
        mails.assert_sent_times::<KnockMailable>(mailed);
        assert_eq!(messages(&jen).await?, [message("2027-01-18:morning", "mail", "sent")]);
    }
    Ok(())
}

/// The rule "Who is asked, and how" in every combination: the page offers the knock exactly to who gets one.
async fn assert_the_page_offers_what_is_sent(app: Application, push_is_on: bool) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let person = jen.member("admin").await?;
    let (id, person_id) = (jen.id, person.id as i64);
    let _mails = mail::fake();
    let mut asked_times = 0;
    for role in ["owner", "admin", "accountant", "viewer"] {
        set_role(id, person_id, role).await?;
        for names in [Some(person_id), Some(jen.owner.id as i64), None] {
            name_closer(shop_id, names).await?;
            for (is_practice, is_closed, timezone) in [
                (false, false, "Asia/Manila"),
                (true, false, "Asia/Manila"),
                (false, true, "Asia/Manila"),
                (true, true, "Asia/Manila"),
                (false, false, "Mars/Base"),
            ] {
                db::query!("DELETE FROM messages_out").delete().await?;
                db::query!("UPDATE workspaces SET is_practice = {is_practice}, timezone = {timezone} WHERE id = {id}")
                    .update()
                    .await?;
                db::query!(
                    "UPDATE shops SET closed_on = CASE WHEN {is_closed} THEN '2027-01-18'::date END WHERE id = {shop_id}"
                )
                .update()
                .await?;
                minute(&app, CLOSING_TIME).await?;
                let asked: Option<bool> =
                    db::query!("SELECT EXISTS (SELECT 1 FROM messages_out WHERE to_user_id = {person_id})")
                        .scalar()
                        .await?;
                let is_asked = asked == Some(true);
                asked_times += usize::from(is_asked);
                let offered = offer(&app, &person).await;
                let expected = if is_asked && push_is_on {
                    json!([shop_id])
                } else {
                    Value::Null
                };
                assert_eq!(
                    offered["shops"], expected,
                    "{role} {names:?} practice {is_practice} closed {is_closed} {timezone}"
                );
            }
        }
    }
    // The roles that may close a day, once each.
    assert_eq!(asked_times, 3);
    Ok(())
}

#[laravel::test(app = with_push)]
async fn the_page_offers_a_knock_to_who_gets_one(app: Application) -> laravel::Result<()> {
    assert_the_page_offers_what_is_sent(app, true).await
}

#[laravel::test(app = without_push)]
async fn the_page_offers_no_knock_while_push_is_off(app: Application) -> laravel::Result<()> {
    assert_the_page_offers_what_is_sent(app, false).await
}

/// The keeper opens a page on the phone of Jen. From then on a mail asks Jen, until she adds the phone again.
#[laravel::test(app = with_push)]
async fn a_phone_knocks_only_for_who_is_signed_in(app: Application) -> laravel::Result<()> {
    let (jen, _) = with_phone(&app).await?;
    let keeper = jen.member("admin").await?;
    let mails = mail::fake();
    let http = client::fake().with(PHONES, 201).prevent_stray_requests();
    assert!(is_phone_of(&app, &jen.owner, ANDROID).await);
    minute_of(&jen, CLOSING_TIME, &http).await?;
    http.assert_sent_count(1);

    assert!(!is_phone_of(&app, &keeper, ANDROID).await);
    minute_of(&jen, EIGHT, &http).await?;
    http.assert_sent_count(1);
    mails.assert_sent_times::<KnockMailable>(1);
    mails.assert_sent_to::<KnockMailable>("carinderia@example.com");
    // Jen is back, and her browser has to give the address back too.
    assert!(!is_phone_of(&app, &jen.owner, ANDROID).await);
    Ok(())
}

/// What Today offers this person, who is in one business. Their account offers the same.
async fn offer(app: &Application, person: &User) -> Value {
    let of_today = offer_on(app, "/w/carinderia/today", person).await;
    assert_eq!(offer_on(app, "/account", person).await, of_today);
    of_today
}

async fn offer_on(app: &Application, path: &str, person: &User) -> Value {
    let page = app
        .get(path)
        .acting_as(person)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .await;
    page.json()["props"]["knock"].clone()
}

/// The account belongs to no business, so it offers the knock of each one where a shop asks the person.
#[laravel::test(app = with_push)]
async fn the_account_offers_the_knock_of_every_business(app: Application) -> laravel::Result<()> {
    let (jen, _) = carinderia(&app).await?;
    let carwash = Business::without_vat(&app, "carwash").await?;
    let shop_id = carwash.save_shop("shop-key-1", shop::shop("The Carwash")).await;
    add_member(carwash.id, &jen.owner).await?;
    assert_eq!(offer(&app, &carwash.owner).await, Value::Null);

    name_closer(shop_id, Some(jen.owner.id as i64)).await?;
    let shops_of = async |path: &str| offer_on(&app, path, &jen.owner).await["shops"].as_array().map(Vec::len);
    assert_eq!(shops_of("/w/carinderia/today").await, Some(1));
    assert_eq!(shops_of("/w/carwash/today").await, Some(1));
    assert_eq!(shops_of("/account").await, Some(2));

    let id = jen.id;
    db::query!("UPDATE workspaces SET is_practice = true WHERE id = {id}")
        .update()
        .await?;
    assert_eq!(offer_on(&app, "/account", &jen.owner).await["shops"], json!([shop_id]));
    Ok(())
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
    // The newest values of an open page have it too.
    let newest = app
        .get("/w/carinderia/today")
        .acting_as(&keeper)
        .header("Accept", "application/json")
        .header("X-Books-Person", keeper.id.to_string())
        .await;
    assert_eq!(newest.json()["knock"], offer(&keeper).await);
    // The page holds only what the person may use, and a viewer is never asked.
    set_role(jen.id, keeper.id as i64, "viewer").await?;
    assert_eq!(offer(&keeper).await, Value::Null);
    Ok(())
}

/// Where a message is when something happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Is {
    /// No phone answered yet.
    PushWaits,
    /// A phone was called, and it answers with this after the other thing happened.
    PushIsOut(u16),
    /// There is no phone, and the mail server took nothing yet.
    MailWaits,
    Sent,
    /// The phone is gone, and the mail server refused 4 times.
    Failed,
    /// The day was saved before the message went out, or its person was removed.
    NotNeeded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    /// A phone rings, and the mail server takes a mail.
    Taken,
    Gone,
    NoAnswer,
    NoAnswerAtLast,
    WindowEnds,
    /// The server was down until then.
    NextKnock,
    Done,
    DoneAndBack,
    Removed,
    RemovedAndNamed,
    NewKeys,
    NewPhone,
}

/// The table "The states of a message" of section 14 in `docs/plans/blueprint/steps/step-1.md`.
#[laravel::test]
async fn every_cell_of_the_states_of_a_message(_app: Application) -> laravel::Result<()> {
    use Is::{Failed, MailWaits, NotNeeded, PushIsOut, PushWaits, Sent};
    use Then::{
        Done, DoneAndBack, Gone, NewKeys, NewPhone, NextKnock, NoAnswer, NoAnswerAtLast, Removed, RemovedAndNamed,
        Taken, WindowEnds,
    };
    #[rustfmt::skip]
    let cells = [
        (PushWaits, Taken, "push sent"),
        (PushWaits, Gone, "push failed, mail sent"),
        (PushWaits, NoAnswer, "push waiting"),
        (PushWaits, NoAnswerAtLast, "push failed, mail sent"),
        (PushWaits, WindowEnds, "push failed, mail sent"),
        (PushWaits, NextKnock, "push failed, morning push sent"),
        (PushWaits, Done, "push not_needed"),
        (PushWaits, DoneAndBack, "push sent"),
        (PushWaits, Removed, "push not_needed"),
        (PushWaits, RemovedAndNamed, "push sent"),
        (PushWaits, NewKeys, "push failed, mail sent"),
        (PushWaits, NewPhone, "push sent"),
        (PushIsOut(201), Done, "push sent"),
        (PushIsOut(201), DoneAndBack, "push sent"),
        (PushIsOut(201), Removed, "push sent"),
        (PushIsOut(201), RemovedAndNamed, "push sent"),
        (PushIsOut(201), NewKeys, "push sent"),
        (PushIsOut(410), Done, "push failed, mail not_needed"),
        (PushIsOut(410), Removed, "push not_needed"),
        (PushIsOut(410), DoneAndBack, "push failed, mail sent"),
        (PushIsOut(410), RemovedAndNamed, "push not_needed, mail sent"),
        (PushIsOut(503), Done, "push not_needed"),
        (PushIsOut(503), DoneAndBack, "push sent"),
        (PushIsOut(503), Removed, "push not_needed"),
        (PushIsOut(503), RemovedAndNamed, "push sent"),
        (PushIsOut(503), NewKeys, "push failed, mail sent"),
        (PushIsOut(201), WindowEnds, "push sent"),
        (PushIsOut(503), WindowEnds, "push failed, mail sent"),
        (PushIsOut(201), NextKnock, "push sent, morning push sent"),
        (PushIsOut(503), NextKnock, "push failed, morning push sent"),
        (MailWaits, Taken, "mail sent"),
        (MailWaits, NoAnswer, "mail waiting"),
        (MailWaits, NoAnswerAtLast, "mail failed"),
        (MailWaits, WindowEnds, "mail sent"),
        (MailWaits, NextKnock, "mail failed, morning mail sent"),
        (MailWaits, Done, "mail not_needed"),
        (MailWaits, DoneAndBack, "mail sent"),
        (MailWaits, Removed, "mail not_needed"),
        (MailWaits, RemovedAndNamed, "mail sent"),
        (MailWaits, NewKeys, "mail sent"),
        (MailWaits, NewPhone, "mail sent"),
        (Sent, Taken, "push sent"),
        (Sent, Gone, "push sent"),
        (Sent, NoAnswer, "push sent"),
        (Sent, WindowEnds, "push sent"),
        (Sent, NextKnock, "push sent, morning push sent"),
        (Sent, Done, "push sent"),
        (Sent, DoneAndBack, "push sent"),
        (Sent, Removed, "push sent"),
        (Sent, RemovedAndNamed, "push sent"),
        (Sent, NewKeys, "push sent"),
        (Sent, NewPhone, "push sent"),
        (Failed, Taken, "push failed, mail sent"),
        (Failed, NoAnswer, "push failed, mail waiting"),
        (Failed, WindowEnds, "push failed, mail failed"),
        (Failed, NextKnock, "push failed, mail failed, morning mail sent"),
        (Failed, Done, "push failed, mail failed"),
        (Failed, DoneAndBack, "push failed, mail sent"),
        (Failed, Removed, "push failed, mail failed"),
        (Failed, RemovedAndNamed, "push failed, mail sent"),
        (Failed, NewKeys, "push failed, mail sent"),
        (Failed, NewPhone, "push sent, mail failed"),
        (NotNeeded, Taken, "push not_needed"),
        (NotNeeded, WindowEnds, "push not_needed"),
        (NotNeeded, NextKnock, "push not_needed"),
        (NotNeeded, DoneAndBack, "push sent"),
        (NotNeeded, Removed, "push not_needed"),
        (NotNeeded, RemovedAndNamed, "push sent"),
        (NotNeeded, NewKeys, "push not_needed"),
        (NotNeeded, NewPhone, "push not_needed"),
    ];
    let settings = [PUSH_IS_ON.as_slice(), &MAIL_OVER_HTTP].concat();
    let (external_app, database) = external_database::migrated_app_with("states", &settings).await?;
    let url = external_database::database_url(&database)?;
    let app = external_app.clone();
    let outcome = external_app
        .scope(async move || {
            let (jen, shop_id) = with_phone(&app).await?;
            rest(&jen, shop_id, "2027-01-18").await?;
            let mut table = States {
                shop_id,
                user_id: jen.owner.id as i64,
                jen,
                outside: Shared::default(),
                third: PgConnection::connect(&url).await?,
                url,
            };
            for (is, then, expected) in cells {
                assert_eq!(table.cell(is, then).await?, expected, "{is:?} {then:?}");
                assert_eq!(look(&table.outside).broken, Vec::<String>::new(), "{is:?} {then:?}");
            }
            Ok(())
        })
        .await;
    external_database::drop_database(database).await?;
    outcome
}

/// The shop of Jen, and what happens around its message. Everything happens over a connection of its own, so that it can
/// happen while a phone is called too.
struct States {
    jen: Business,
    shop_id: Uuid,
    user_id: i64,
    outside: Shared,
    third: PgConnection,
    url: String,
}

const MONDAY: &str = "2027-01-18";

impl States {
    /// What is written by the thing itself, and what is true after it.
    fn happens(&self, then: Then) -> (String, Happens) {
        let (id, user_id, shop_id) = (self.jen.id, self.user_id, self.shop_id);
        let day = |state: &str| format!("UPDATE shop_days SET state = '{state}' WHERE workspace_id = '{id}';");
        let removed = format!(
            "UPDATE shops SET asks_user_id = NULL WHERE id = '{shop_id}';
             UPDATE messages_out SET state = 'not_needed' WHERE workspace_id = '{id}' AND state = 'waiting';"
        );
        let named = format!("UPDATE shops SET asks_user_id = {user_id} WHERE id = '{shop_id}';");
        let on_the_list = |outside: &mut Outside| {
            outside.phones.insert(ANDROID.into(), "carinderia".into());
        };
        match then {
            Then::Done => (day("rest"), Box::new(|outside| _ = outside.done.insert(MONDAY.into()))),
            Then::DoneAndBack => (day("open"), Box::new(|outside| _ = outside.done.remove(MONDAY))),
            Then::Removed => (removed, Box::new(|outside| outside.closes = None)),
            Then::RemovedAndNamed => (removed + &named, Box::new(|outside| outside.closes = Some(JEN.into()))),
            Then::NewKeys => (
                "UPDATE phones SET server_key = 'an earlier key';".into(),
                Box::new(|outside| outside.phones.clear()),
            ),
            Then::NewPhone => (
                format!("UPDATE phones SET server_key = '{SERVER_PUBLIC}', gone_at = NULL;"),
                Box::new(on_the_list),
            ),
            Then::Taken | Then::Gone | Then::NoAnswer | Then::NoAnswerAtLast | Then::WindowEnds | Then::NextKnock => {
                (String::new(), Box::new(|_| ()))
            }
        }
    }

    async fn now(&mut self, then: Then) -> laravel::Result<()> {
        let (sql, truth) = self.happens(then);
        self.third.batch(&sql).await?;
        truth(&mut look(&self.outside));
        Ok(())
    }

    async fn tick(&self, moment: &str) -> laravel::Result<()> {
        look(&self.outside).now = at(moment);
        minute(&self.jen.app, moment).await
    }

    async fn cell(&mut self, is: Is, then: Then) -> laravel::Result<String> {
        self.third
            .batch("DELETE FROM messages_out; DELETE FROM questions;")
            .await?;
        *look(&self.outside) = Outside {
            closes: Some("carinderia".into()),
            ..Outside::default()
        };
        for start in [Then::DoneAndBack, Then::RemovedAndNamed, Then::NewPhone] {
            self.now(start).await?;
        }
        let _http = listen(&self.outside);
        let failing = [503, 503, 503];
        let mut next = "2027-01-18T12:31:00Z";
        match is {
            Is::PushWaits => look(&self.outside).answers = vec![503],
            Is::PushIsOut(status) => {
                let ((sql, truth), url) = (self.happens(then), self.url.clone());
                let (app, later) = (
                    self.jen.app.clone(),
                    if then == Then::WindowEnds {
                        Some("2027-01-18T14:30:00Z")
                    } else {
                        (then == Then::NextKnock).then_some(EIGHT)
                    },
                );
                let mut outside = look(&self.outside);
                outside.answers = vec![status];
                outside.meanwhile = Some(Box::new(move |outside| {
                    std::thread::spawn(move || write_from_outside(&url, &sql))
                        .join()
                        .expect("the write");
                    truth(outside);
                    if let Some(later) = later {
                        app.travel_to(at(later));
                    }
                }));
            }
            Is::MailWaits => {
                self.now(Then::NewKeys).await?;
                look(&self.outside).refuses_mail = true;
            }
            Is::Sent => {}
            Is::Failed => {
                look(&self.outside).answers = vec![410];
                look(&self.outside).refuses_mail = true;
                for minute in ["12:30", "12:31", "12:36"] {
                    self.tick(&format!("2027-01-18T{minute}:00Z")).await?;
                }
                next = "2027-01-18T13:07:00Z";
            }
            Is::NotNeeded => {
                look(&self.outside).answers = vec![503];
                self.tick(CLOSING_TIME).await?;
                let is_named_again = then == Then::RemovedAndNamed;
                self.now(if is_named_again { Then::Removed } else { Then::Done })
                    .await?;
                next = "2027-01-18T12:32:00Z";
            }
        }
        self.tick(match is {
            Is::Failed => "2027-01-18T13:06:00Z",
            Is::NotNeeded => "2027-01-18T12:31:00Z",
            Is::PushWaits | Is::PushIsOut(_) | Is::MailWaits | Is::Sent => CLOSING_TIME,
        })
        .await?;
        if !matches!(is, Is::PushIsOut(_)) {
            self.now(then).await?;
        }
        look(&self.outside).refuses_mail = matches!(then, Then::NoAnswer | Then::NoAnswerAtLast);
        match then {
            Then::Gone => look(&self.outside).answers = vec![410],
            Then::NoAnswer => look(&self.outside).answers = failing[..1].to_vec(),
            Then::NoAnswerAtLast => {
                look(&self.outside).answers = failing.to_vec();
                self.tick(next).await?;
                self.tick("2027-01-18T12:36:00Z").await?;
                // The mail after the last push is taken.
                look(&self.outside).refuses_mail = is == Is::MailWaits;
                next = "2027-01-18T13:06:00Z";
            }
            Then::WindowEnds => next = "2027-01-18T14:30:00Z",
            Then::NextKnock => next = EIGHT,
            Then::Taken
            | Then::Done
            | Then::DoneAndBack
            | Then::Removed
            | Then::RemovedAndNamed
            | Then::NewKeys
            | Then::NewPhone => {}
        }
        self.tick(next).await?;
        let left = messages(&self.jen).await?;
        let words = left.iter().map(|(key, way, state)| {
            let knock = if key.ends_with("morning") { "morning " } else { "" };
            format!("{knock}{way} {state}")
        });
        Ok(words.collect::<Vec<_>>().join(", "))
    }
}

/// Runs in a thread of its own, because a fake answers without waiting for anything.
fn write_from_outside(url: &str, sql: &str) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    runtime.block_on(async {
        let mut connection = PgConnection::connect(url).await.expect("a connection");
        connection.batch(sql).await.expect("the write");
    });
}

fn with_push_and_mail() -> Application {
    app::testing::configure()
        .with_envs(PUSH_IS_ON)
        .with_envs(MAIL_OVER_HTTP)
        .create()
}

/// Everybody who is near the shop, by the name in their address.
const JEN: &str = "carinderia";
const KEEPER: &str = "admin";

/// The hours of the shop in a walk.
#[derive(Debug, Clone, Copy)]
struct Hours {
    closes_at: Time,
    day_ends_at: Time,
}

const OF_THE_CARINDERIA: Hours = Hours {
    closes_at: Time::constant(20, 30, 0, 0),
    day_ends_at: Time::constant(4, 0, 0, 0),
};

/// What can happen in a walk over the knocks of two days of the Carinderia, one thing after the other.
struct Walk<'a> {
    jen: &'a Business,
    keeper: &'a User,
    shop_id: Uuid,
    outside: Shared,
    random: Random,
    now: Timestamp,
    monday: Date,
    hours: Hours,
    /// How many days somebody saves. The first two have all their knocks in the walk.
    days: i64,
    /// Days that are done around a missing one, and somebody else who signs in on a phone.
    has_more: bool,
    /// The days that are done, with the save that can be taken back. A rest day can not.
    receipts: BTreeMap<String, Option<String>>,
    is_member: bool,
    /// Who was due for a knock in a minute that the server was there, and since when.
    due: BTreeMap<Knocked, Timestamp>,
    steps: usize,
    asks_before: usize,
    /// No knock was near in the step before.
    is_new: bool,
    trace: Vec<String>,
}

/// The longest wait between two tries, and one minute.
const LAST_TRY_MINUTES: i64 = 31;

impl Walk<'_> {
    fn moment(&self, days: i64, time: Time) -> Timestamp {
        let date = self.monday.checked_add(days.days()).expect("a day");
        date.to_datetime(time)
            .in_tz("Asia/Manila")
            .expect("a moment")
            .timestamp()
    }

    /// The knocks of a week: the day, which one, when it begins, and when the next one of the shop after its two hours does.
    fn knocks(&self) -> Vec<(String, &'static str, Timestamp, Timestamp)> {
        let Hours { closes_at, day_ends_at } = self.hours;
        let eight = Time::constant(8, 0, 0, 0);
        let mut begin = Vec::new();
        for days in 0..5 {
            let day = self.monday.checked_add(days.days()).expect("a day").to_string();
            let evening = self.moment(days + i64::from(closes_at <= day_ends_at), closes_at);
            let morning = self.moment(days + 1 + i64::from(day_ends_at > eight), eight);
            begin.extend([(day.clone(), "evening", evening), (day, "morning", morning)]);
        }
        let next = |from: Timestamp| {
            let over = from.checked_add(2.hours()).expect("a moment");
            let later = begin
                .iter()
                .map(|(_, _, moment)| *moment)
                .filter(|moment| *moment > over);
            later.min().unwrap_or(Timestamp::MAX)
        };
        let knocks = begin.iter();
        knocks
            .map(|(day, name, from)| (day.clone(), *name, *from, next(*from)))
            .collect()
    }

    /// Three hours after the last knock of Tuesday began.
    fn end(&self) -> Timestamp {
        let (_, _, morning, _) = self.knocks().swap_remove(3);
        morning.checked_add(3.hours()).expect("a moment")
    }

    /// The server asks and sends, as in each minute that it is there.
    async fn tick(&mut self, minutes: i64) -> laravel::Result<()> {
        self.now = self.now.checked_add(minutes.minutes())?;
        self.jen.app.travel_to(self.now);
        {
            let mut outside = look(&self.outside);
            outside.now = self.now;
            let mut near = self.knocks();
            near.retain(|(day, _, from, _)| {
                let until = from.checked_add(2.hours()).expect("a moment");
                (*from..until).contains(&self.now) && !outside.done.contains(day)
            });
            // The evening goes first.
            let has_evening = near.iter().any(|(_, name, ..)| *name == "evening");
            near.retain(|(_, name, ..)| *name == "evening" || !has_evening);
            if let Some(person) = &outside.closes {
                for (day, name, ..) in near {
                    self.due.entry((day, name, person.clone())).or_insert(self.now);
                }
            }
        }
        ask_for_the_day().await?;
        send_messages().await?;
        self.check()
    }

    /// The invariants, which know nothing of the rows.
    fn check(&mut self) -> laravel::Result<()> {
        let outside = look(&self.outside);
        if !outside.broken.is_empty() {
            return Err(laravel::Error::msg(outside.broken.join("\n")));
        }
        for (day, name, from, next) in self.knocks() {
            let over = from.checked_add(2.hours())?;
            let last_try = over.checked_add(LAST_TRY_MINUTES.minutes())?;
            // When the next knock is nearer than the last try, every mail that was refused counts.
            let is_short = next <= last_try;
            if self.now < if is_short { over } else { last_try } {
                continue;
            }
            let mut ends: BTreeMap<Knocked, Timestamp> = self
                .due
                .extract_if(.., |(of, which, _), _| *of == day && *which == name)
                .collect();
            if is_short {
                ends.values_mut().for_each(|since| *since = from);
            }
            // A server that was down until the next knock asks with that one.
            if self.now < next {
                assert_everybody_is_asked(&outside.asks, &ends)?;
            }
        }
        Ok(())
    }

    /// The page of each person lists the phones that are not gone, and no others. The page of the day offers the knock to
    /// who closes the shop, and to nobody else.
    async fn check_the_lists(&self) -> laravel::Result<()> {
        for (person, name) in [(&self.jen.owner, JEN), (self.keeper, KEEPER)] {
            let page = self
                .jen
                .app
                .get("/account")
                .acting_as(person)
                .header("X-Inertia", "true");
            let page = page.header("X-Requested-With", "XMLHttpRequest").await.json();
            let listed = page["props"]["phones"].as_array().map(Vec::len);
            let phones = look(&self.outside)
                .phones
                .values()
                .filter(|owner| *owner == name)
                .count();
            if listed != Some(phones) {
                return Err(laravel::Error::msg(format!(
                    "{name} has {phones} phones, and the page lists {listed:?}"
                )));
            }
            let is_offered = !offer(&self.jen.app, person).await.is_null();
            if (name == JEN || self.is_member) && is_offered != (look(&self.outside).closes.as_deref() == Some(name)) {
                return Err(laravel::Error::msg(format!(
                    "the knock is offered to {name}: {is_offered}"
                )));
            }
        }
        Ok(())
    }

    async fn save(&self, action: &str, blanks: Value) -> String {
        // The key of an Undo is its receipt.
        let key = blanks["receipt"]
            .as_str()
            .map_or_else(|| format!("walk-{}-{}", self.monday, self.steps), Into::into);
        let body = json!({ "action": action, "version": 1, "repeat_key": key, "save": false, "blanks": blanks, "answers": {} });
        let look = self.jen.knock(&self.jen.owner, body.clone()).await.json();
        let seen = json!({ "save": true, "seen_hash": look["seen_hash"] });
        let saved = self.jen.knock(&self.jen.owner, with(body, seen)).await.json();
        assert_eq!(saved["answer"], "done", "{look} {saved}");
        saved["receipt"]["id"].as_str().expect("a receipt").to_string()
    }

    /// The days that are over or begin today, by the clock of the shop.
    fn day(&mut self) -> String {
        let begun = (0..self.days).filter(|days| self.moment(*days, self.hours.day_ends_at) <= self.now);
        let days = begun.count().max(1);
        self.monday
            .checked_add((self.random.below(days) as i64).days())
            .expect("a day")
            .to_string()
    }

    fn phones_of(&self, name: &str) -> Vec<String> {
        let outside = look(&self.outside);
        let phones = outside.phones.iter().filter(|(_, owner)| *owner == name);
        phones.map(|(address, _)| address.clone()).collect()
    }

    fn names(&mut self, who: Option<&str>) {
        let mut outside = look(&self.outside);
        outside.closes = who.map(Into::into);
        self.due.retain(|(_, _, person), _| Some(person.as_str()) == who);
    }

    /// A knock comes near: how the phones and the mail server are, and whether the server is down for its first part.
    async fn begin(&mut self) -> laravel::Result<()> {
        let (bad, refuses) = ([0, 50, 100, 100][self.random.below(4)], self.random.below(2) == 0);
        {
            let mut outside = look(&self.outside);
            (outside.bad_answers, outside.refuses_mail) = (bad, refuses);
        }
        if self.has_more && self.random.below(3) == 0 {
            let is_rest = self.random.below(2) == 0;
            if let Some(day) = self.save_a_day(is_rest).await {
                self.trace.push(format!("{}: {day} is done, rest: {is_rest}", self.now));
            }
        }
        let down = if self.random.below(2) == 0 {
            80 + self.random.below(45)
        } else {
            1
        };
        self.trace.push(format!(
            "{}: {bad} of 100 knocks have no success, the mail server refuses: {refuses}, down for {down} minutes",
            self.now
        ));
        self.tick(down as i64).await
    }

    /// Saves a day that is not done, and says which one it was.
    async fn save_a_day(&mut self, is_rest: bool) -> Option<String> {
        let day = self.day();
        if self.receipts.contains_key(&day) {
            return None;
        }
        let receipt = if is_rest {
            self.save(
                "day.rest",
                json!({ "shop": self.shop_id, "day": day, "how_often": "once" }),
            )
            .await
        } else {
            let numbers = json!({ "drawer_now": "3,270", "stays_for_tomorrow": "2,700" });
            self.save("day.close", with(json!({ "shop": self.shop_id, "day": day }), numbers))
                .await
        };
        self.receipts.insert(day.clone(), (!is_rest).then_some(receipt));
        look(&self.outside).done.insert(day.clone());
        self.due.retain(|(of, _, _), _| *of != day);
        Some(day)
    }

    /// Takes the newest save back, and says which day it was.
    async fn take_back(&mut self) -> Option<String> {
        let newest = self.receipts.iter().rev();
        let (day, receipt) = newest
            .filter_map(|(day, receipt)| Some((day.clone(), receipt.clone()?)))
            .next()?;
        self.receipts.remove(&day);
        self.save("undo", json!({ "receipt": receipt })).await;
        look(&self.outside).done.remove(&day);
        Some(day)
    }

    async fn step(&mut self) -> laravel::Result<()> {
        self.steps += 1;
        let is_quiet = self.knocks().iter().all(|(_, _, from, _)| {
            let busy =
                from.checked_sub(5.minutes()).expect("a moment")..from.checked_add(160.minutes()).expect("a moment");
            !busy.contains(&self.now)
        });
        if is_quiet {
            self.is_new = true;
            self.trace.push(format!("{}: quiet", self.now));
            let begins = self
                .knocks()
                .into_iter()
                .map(|(_, _, from, _)| from.as_second() - self.now.as_second());
            let minutes = begins
                .map(|seconds| seconds / 60 - 5)
                .filter(|minutes| *minutes > 0)
                .min();
            return self.tick(minutes.unwrap_or(20).min(20)).await;
        }
        if std::mem::take(&mut self.is_new) {
            return self.begin().await;
        }
        let what = self.random.below(100);
        let said = match what {
            0..75 => {
                let minutes = 1 + self.random.below(12);
                for _ in 0..minutes {
                    self.tick(1).await?;
                }
                format!("{minutes} minutes")
            }
            75..78 => {
                let minutes = 2 + self.random.below(100);
                self.tick(minutes as i64).await?;
                format!("down for {minutes} minutes")
            }
            78..80 => {
                let bad = [0, 50, 100, 100][self.random.below(4)];
                look(&self.outside).bad_answers = bad;
                format!("{bad} of 100 knocks have no success")
            }
            80..83 => {
                let mut outside = look(&self.outside);
                outside.refuses_mail = !outside.refuses_mail;
                format!("the mail server refuses: {}", outside.refuses_mail)
            }
            83..85 => {
                let is_rest = self.random.below(4) == 0;
                let Some(day) = self.save_a_day(is_rest).await else {
                    return Ok(());
                };
                format!("{day} is done")
            }
            85..87 => {
                let Some(day) = self.take_back().await else {
                    return Ok(());
                };
                format!("{day} is taken back")
            }
            87..92 => {
                let Some(day) = self.save_a_day(false).await else {
                    return Ok(());
                };
                self.tick(1).await?;
                self.take_back().await;
                format!("{day} is done for a minute")
            }
            92..94 if self.is_member => {
                let (id, keeper_id) = (self.jen.id, self.keeper.id as i64);
                let member: Option<Uuid> =
                    db::query!("SELECT id FROM workspace_members WHERE workspace_id = {id} AND user_id = {keeper_id}")
                        .scalar()
                        .await?;
                let removed = self
                    .jen
                    .app
                    .delete(format!("/w/carinderia/members/{}", member.expect("a member")));
                let removed = removed
                    .acting_as(&self.jen.owner)
                    .header("X-Books-Person", self.jen.owner.id.to_string());
                removed.await.assert_status(200);
                self.is_member = false;
                if look(&self.outside).closes.as_deref() == Some(KEEPER) {
                    self.names(None);
                }
                "the keeper is removed".into()
            }
            92..96 => {
                if !self.is_member {
                    add_member(self.jen.id, self.keeper).await?;
                    self.is_member = true;
                }
                let who = [KEEPER, KEEPER, JEN][self.random.below(3)];
                let user = if who == JEN { &self.jen.owner } else { self.keeper };
                name_closer(self.shop_id, Some(user.id as i64)).await?;
                self.names(Some(who));
                format!("{who} closes")
            }
            96..99 => {
                let (user, name) = [(&self.jen.owner, JEN), (self.keeper, KEEPER)][self.random.below(2)];
                let phones = self.phones_of(name);
                if self.has_more && self.random.below(3) == 0 {
                    let others = [(&self.jen.owner, JEN), (self.keeper, KEEPER)];
                    let (other, its) = others[self.random.below(2)];
                    if let Some(address) = phones.first() {
                        let is_mine = is_phone_of(&self.jen.app, other, address).await;
                        if is_mine != (its == name) {
                            return Err(laravel::Error::msg(format!("{its} has the phone of {name}: {is_mine}")));
                        }
                        if !is_mine {
                            look(&self.outside).phones.remove(address);
                        }
                    }
                    self.trace
                        .push(format!("{}: {its} is signed in on a phone of {name}", self.now));
                    return self.check_the_lists().await;
                }
                if let Some(address) = phones.first().filter(|_| self.random.below(3) == 0) {
                    let id: Option<Uuid> = db::query!("SELECT id FROM phones WHERE address = {address}")
                        .scalar()
                        .await?;
                    let removed = self.jen.app.delete(format!("/account/phones/{}", id.expect("a phone")));
                    let removed = removed.acting_as(user).header("X-Books-Person", user.id.to_string());
                    removed.await.assert_status(200);
                    look(&self.outside).phones.remove(address);
                    self.trace.push(format!("{}: {name} removes a phone", self.now));
                    return self.check_the_lists().await;
                }
                if phones.len() > 2 {
                    return Ok(());
                }
                // A phone that is added again has a new address.
                let address = format!("{ANDROID}-{}-{}", self.monday, self.steps);
                add_phone(&self.jen.app, user, phone(&address)).await.assert_status(201);
                look(&self.outside).phones.insert(address, name.into());
                format!("a phone of {name}")
            }
            _ => {
                db::query!("UPDATE phones SET server_key = 'an earlier key'")
                    .update()
                    .await?;
                look(&self.outside).phones.clear();
                "the server has new keys".into()
            }
        };
        self.trace.push(format!("{}: {said}", self.now));
        self.check()?;
        let asks = look(&self.outside).asks.len();
        // Only an answer, a phone that is added and new keys change a list.
        if asks > self.asks_before || what >= 96 {
            self.asks_before = asks;
            self.check_the_lists().await?;
        }
        Ok(())
    }
}

async fn add_member(workspace_id: Uuid, user: &User) -> laravel::Result<()> {
    let (id, user_id) = (laravel::str::uuid(), user.id as i64);
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         VALUES ({id}, {workspace_id}, {user_id}, 'admin')"
    )
    .insert()
    .await?;
    Ok(())
}

/// Seeds that walked into a rule once, with the rule. The first ones walk the hours of the Carinderia.
const SEEDS_WITH_A_NAME: [(u64, &str); 4] = [
    (3, "a knock that is due again asks, whatever became of earlier tries"),
    (2, "a try without success ends in a mail, also late"),
    (4, "a phone leaves the list only when its address is gone"),
    (5, "a phone belongs to the server key it was added with"),
];
/// These walk with hours that are drawn, as every new one.
const SEEDS_WITH_HOURS: [(u64, &str); 2] = [
    (1, "the next knock is found by going forward"),
    (1, "a phone knocks only for the person who is signed in on it"),
];

fn number(name: &str, otherwise: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(otherwise)
}

/// KNOCK_SEEDS and KNOCK_FROM walk other ones.
#[laravel::test(app = with_push_and_mail)]
async fn walks_ask_everybody_who_is_due_once(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let keeper = jen.member("admin").await?;
    let (from, seeds) = (number("KNOCK_FROM", 100), number("KNOCK_SEEDS", 8));
    let with_hours = SEEDS_WITH_HOURS.map(|(seed, name)| (seed, name, true));
    let named = SEEDS_WITH_A_NAME.map(|(seed, name)| (seed, name, false)).into_iter();
    let named = named.chain(with_hours).filter(|_| from == 100);
    let walks = named.chain((from..from + seeds).map(|seed| (seed, "a new one", true)));
    let mut failures = Vec::new();
    for (week, (seed, name, has_more)) in walks.enumerate() {
        let monday = day("2027-01-18").checked_add((7 * week as i64).days())?;
        db::query!("DELETE FROM messages_out").delete().await?;
        db::query!("DELETE FROM phones").delete().await?;
        db::query!("DELETE FROM questions").delete().await?;
        let keeper_id = keeper.id as i64;
        db::query!("DELETE FROM workspace_members WHERE user_id = {keeper_id}")
            .delete()
            .await?;
        add_member(jen.id, &keeper).await?;
        name_closer(shop_id, Some(keeper_id)).await?;
        let hours = if has_more {
            let mut random = Random(seed ^ 0xc10c);
            Hours {
                closes_at: half_hour(random.below(48)),
                day_ends_at: half_hour(random.below(48)),
            }
        } else {
            OF_THE_CARINDERIA
        };
        let Hours { closes_at, day_ends_at } = hours;
        db::query!("UPDATE shops SET closes_at = {closes_at}, day_ends_at = {day_ends_at} WHERE id = {shop_id}")
            .update()
            .await?;
        let mut walk = Walk {
            jen: &jen,
            keeper: &keeper,
            shop_id,
            outside: Shared::default(),
            random: Random(seed),
            now: Timestamp::MIN,
            monday,
            hours,
            days: if has_more { 4 } else { 2 },
            has_more,
            receipts: BTreeMap::new(),
            is_member: true,
            due: BTreeMap::new(),
            steps: 0,
            asks_before: 0,
            is_new: true,
            trace: Vec::new(),
        };
        let (_, _, first, _) = walk.knocks().swap_remove(0);
        walk.now = first.checked_sub(10.minutes())?;
        app.travel_to(walk.now);
        {
            let mut outside = look(&walk.outside);
            outside.draws = Some(Random(seed ^ 0x5eed));
            outside.closes = Some(KEEPER.into());
        }
        if walk.random.below(3) > 0 {
            let address = format!("{ANDROID}-{monday}");
            add_phone(&app, &keeper, phone(&address)).await.assert_status(201);
            look(&walk.outside).phones.insert(address, KEEPER.into());
        }
        let _http = listen(&walk.outside);
        while walk.now < walk.end() {
            if let Err(why) = walk.step().await {
                eprintln!("seed {seed}, {hours:?}: {why}");
                failures.push(format!(
                    "seed {seed}, {name}, {hours:?}: {why}\n{}",
                    walk.trace.join("\n")
                ));
                break;
            }
        }
    }
    let count = failures.len();
    failures.sort_by_key(String::len);
    failures.truncate(3);
    assert!(failures.is_empty(), "{count} walks failed\n{}", failures.join("\n\n"));
    Ok(())
}
