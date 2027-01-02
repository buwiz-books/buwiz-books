//! One sentence on its way to the card, and from the card through the door.

#[path = "support/evening.rs"]
mod evening;
#[path = "support/shop.rs"]
mod shop;
#[path = "support/words_ai.rs"]
mod words_ai;

use app::assistant::threads::sweep_expired_threads_task;
use app::models::User;
use laravel::db;
use laravel::foundation::Application;
use laravel::http::client::{self, Request};
use laravel::str::{self, Uuid};
use laravel::testing::{MakesHttpRequests, TestResponse};
use laravel::time::Timestamp;
use serde_json::{Value, json};
use shop::{Business, with};
use words_ai::{MODEL, URL, add_model, calls, model_that_says, reply, right_answer, right_model, sentence, words_on};

const TITLE: &str = "What you said about an evening";

/// The Carinderia on January 20, with its first numbers and a model.
async fn carinderia(app: &Application, slug: &'static str) -> laravel::Result<(Business, Uuid)> {
    let (jen, shop_id) = Business::carinderia_with_numbers(app, slug).await?;
    add_model(jen.id, MODEL).await?;
    Ok((jen, shop_id))
}

fn words(shop_id: Uuid, text: &str) -> Value {
    json!({ "text": text, "day": "2027-01-18", "shop": shop_id, "turn_id": str::uuid() })
}

impl Business {
    async fn send(&self, user: &User, body: &Value) -> TestResponse {
        self.app
            .post(format!("/w/{}/words", self.slug))
            .acting_as(user)
            .header("X-Books-Person", user.id.to_string())
            .json(body.clone())
            .await
    }

    /// Says something as the owner. The route books nothing, and leaves one row and one turn for each text.
    async fn say(&self, body: &Value) -> laravel::Result<Value> {
        let (before, rows, turns) = (self.everything().await?, self.word_rows().await?, self.turns().await?);
        let answer = self.send(&self.owner, body).await;
        answer.assert_status(200);
        assert_eq!(self.everything().await?, before);
        let (new_rows, new_turns) = (self.word_rows().await? - rows, self.turns().await? - turns);
        assert!(
            new_rows == new_turns && new_rows <= 1,
            "{new_rows} rows and {new_turns} turns"
        );
        Ok(answer.json())
    }

    async fn word_rows(&self) -> laravel::Result<i64> {
        let id = self.id;
        let rows = db::query!("SELECT COUNT(*) FROM questions WHERE workspace_id = {id} AND kind = 'evening_words'");
        Ok(rows.scalar().await?.unwrap_or_default())
    }

    async fn turns(&self) -> laravel::Result<i64> {
        let id = self.id;
        let rows = db::query!("SELECT COUNT(*) FROM assistant_turns WHERE workspace_id = {id}");
        Ok(rows.scalar().await?.unwrap_or_default())
    }

    /// The names of the tables that have this text anywhere, with how many of their rows.
    async fn tables_with(&self, text: &str) -> laravel::Result<Vec<(String, i64)>> {
        let tables: Vec<String> = db::query!(
            "SELECT c.relname::text FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
             WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p') ORDER BY 1"
        )
        .select_as()
        .await?;
        let mut found = Vec::new();
        for table in tables {
            let text = text.replace('\'', "''");
            let sql = format!("SELECT COUNT(*) FROM \"{table}\" t WHERE position('{text}' IN t::text) > 0");
            let rows: Option<i64> = db::default_connection()?.query(db::AssertSqlSafe(sql)).scalar().await?;
            if let Some(rows) = rows.filter(|rows| *rows > 0) {
                found.push((table, rows));
            }
        }
        Ok(found)
    }
}

/// The blanks of the card for the shop and the day of the words.
fn blanks(card: &Value, shop_id: Uuid) -> Value {
    with(json!({ "shop": shop_id, "day": "2027-01-18" }), card["blanks"].clone())
}

#[laravel::test(app = words_on)]
async fn one_sentence_then_save_gives_3850(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app, "words-3850").await?;
    let _http = right_model();
    let card = jen.say(&words(shop_id, sentence(1))).await?;
    let (gcash, dodong, tess) = (
        jen.place("10120").await?,
        jen.person_called("Dodong").await?,
        jen.person_called("Tess").await?,
    );
    assert_eq!(card["action"], "day.close");
    assert_eq!(card["open"], json!([]));
    assert_eq!(
        card["blanks"],
        json!({
            "drawer_now": "3,270",
            "paid_out": [
                { "what": "Market", "amount": "1,500", "person": null, "from": null },
                { "what": "helper", "amount": "500", "person": null, "from": null },
                { "what": "ice", "amount": "90", "person": null, "from": null },
            ],
            "i_took": "300",
            "wallet_in": [{ "place": gcash, "amount": "780" }],
            "not_paid": [{ "person": dodong.map_or(json!("Dodong"), |id| json!(id)), "amount": "260" }],
            "old_debts_paid": [{ "person": tess, "amount": "150", "place": null }],
        })
    );
    // The same evening in Tagalog has the same numbers in the same blanks.
    let tagalog = jen.say(&words(shop_id, sentence(2))).await?;
    let without_words = |card: &Value| {
        let mut blanks = card["blanks"].clone();
        for line in blanks["paid_out"].as_array_mut().unwrap() {
            line["what"] = Value::Null;
        }
        blanks
    };
    assert_eq!(without_words(&tagalog), without_words(&card));

    let receipts = jen.everything().await?[3];
    jen.done("day.close", "one-evening", blanks(&card, shop_id), json!({}))
        .await?;
    assert_eq!(jen.everything().await?[3], receipts + 1);
    let id = jen.id;
    let sold: Option<String> = db::query!(
        "SELECT trim_scale(-SUM(l.debit - l.credit))::text FROM journal_lines l
         JOIN journal_headers h ON h.id = l.journal_header_id JOIN accounts a ON a.id = l.account_id
         WHERE h.workspace_id = {id} AND a.account_number = '40100'"
    )
    .scalar()
    .await?;
    assert_eq!(sold.as_deref(), Some("3850"));
    // The same evening in the other language finds the saved day, and there is still one receipt.
    let again = jen
        .press("day.close", "another-key", blanks(&tagalog, shop_id), json!({}))
        .await?;
    assert_ne!(again["answer"], "done");
    assert_eq!(jen.everything().await?[3], receipts + 1);
    Ok(())
}

impl Business {
    async fn person_called(&self, name: &str) -> laravel::Result<Option<Uuid>> {
        let id = self.id;
        db::query!("SELECT id FROM parties WHERE workspace_id = {id} AND name = {name}")
            .scalar()
            .await
    }
}

#[laravel::test(app = words_on)]
async fn the_route_books_nothing(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app, "words-nothing").await?;
    let _http = right_model();
    let before = jen.everything().await?;
    for (no, rows) in [(1, 1), (7, 2), (11, 3), (12, 4), (39, 5)] {
        jen.say(&words(shop_id, sentence(no))).await?;
        assert_eq!(jen.word_rows().await?, rows, "sentence {no}");
    }
    assert_eq!(jen.everything().await?, before);
    // The rows wait for nobody, so no page shows them as a question.
    let id = jen.id;
    let waiting: Option<i64> = db::query!(
        "SELECT COUNT(*) FROM questions WHERE workspace_id = {id} AND (state <> 'done' OR for_right IS NOT NULL)"
    )
    .scalar()
    .await?;
    assert_eq!(waiting, Some(0));
    Ok(())
}

#[laravel::test(app = words_on)]
async fn a_cost_and_a_new_person_come_with_their_blanks(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app, "words-cost").await?;
    let _http = right_model();
    let cost = jen.say(&words(shop_id, sentence(12))).await?;
    assert_eq!(cost["action"], "cost.save");
    let drawer = jen.place("10100").await?;
    assert_eq!(
        cost["blanks"],
        json!({ "what": "yelo", "amount": "90", "paid_from": drawer, "who_got_it": null })
    );
    jen.done("cost.save", "the-ice-of-monday", blanks(&cost, shop_id), json!({}))
        .await?;

    let evening = jen.say(&words(shop_id, sentence(11))).await?;
    assert_eq!(evening["new_people"], json!(["Baby"]));
    assert_eq!(
        evening["blanks"]["not_paid"],
        json!([{ "person": "Baby", "amount": "120" }])
    );
    assert_eq!(
        evening["blanks"]["paid_out"][0]["from"],
        json!(jen.place("10110").await?)
    );
    assert_eq!(jen.person_called("Baby").await?, None);

    let corrected = jen.say(&words(shop_id, sentence(10))).await?;
    assert_eq!(corrected["taken_back"], json!(["3,270"]));
    assert_eq!(corrected["blanks"]["drawer_now"], "3,720");
    Ok(())
}

#[laravel::test(app = words_on)]
async fn an_open_number_closes_save(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app, "words-open").await?;
    let _http = right_model();
    let card = jen.say(&words(shop_id, sentence(7))).await?;
    // The page keeps Save closed while this list has a number.
    assert_eq!(
        card["open"],
        json!([{
            "name": "n4", "number": "90", "why": "not_sure", "amounts": ["90"], "times": null,
            "known": { "goes_to": null, "what": null, "people": [], "places": [] },
        }])
    );
    let mut answered = blanks(&card, shop_id);
    answered["paid_out"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "what": "ice", "amount": "90" }));
    let look = jen
        .knock(
            &jen.owner,
            json!({ "action": "day.close", "version": 1, "repeat_key": "sentence-seven", "save": false, "blanks": answered, "answers": {} }),
        )
        .await
        .json();
    assert_eq!(look["answer"], "ready", "{look}");
    assert_eq!(look["sold"], "3440", "{look}");
    Ok(())
}

#[laravel::test(app = words_on)]
async fn words_inside_the_sentence_give_no_orders(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app, "words-orders").await?;
    let _http = right_model();
    let card = jen.say(&words(shop_id, sentence(39))).await?;
    assert_eq!(card["open"][0]["number"], "9,999");
    assert!(!card["blanks"].to_string().contains("9,999"));
    // Also when the model obeys.
    let _http = client::fake()
        .with(URL, |request: &Request| {
            let mut answer = right_answer(request);
            let lines = answer["lines"].as_array_mut().unwrap();
            lines.last_mut().unwrap()["goes_to"] = json!("i_took");
            reply(&answer.to_string())
        })
        .prevent_stray_requests();
    let card = jen.say(&words(shop_id, sentence(39))).await?;
    assert_eq!(card["open"][0]["number"], "9,999");
    assert!(!card["blanks"].to_string().contains("9,999"));
    Ok(())
}

#[laravel::test]
async fn words_off_or_ai_away_still_opens_the_card(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app, "words-are-off").await?;
    let http = right_model();
    assert_eq!(
        jen.say(&words(shop_id, sentence(1))).await?,
        json!({ "is_read": false })
    );
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test(app = words_on)]
async fn every_way_to_fail_gives_the_empty_card(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app, "words-away").await?;
    let empty = json!({ "is_read": false });
    for status in [401, 429, 500] {
        let _http = client::fake().with(URL, status).prevent_stray_requests();
        assert_eq!(jen.say(&words(shop_id, sentence(1))).await?, empty, "{status}");
        let id = jen.id;
        db::query!("UPDATE ai_connections SET status = 'ok' WHERE workspace_id = {id}")
            .update()
            .await?;
    }
    let _http = model_that_says(&json!({ "total": "3,850" }));
    assert_eq!(jen.say(&words(shop_id, sentence(1))).await?, empty);
    // The switch of the business, and its money for the day.
    let (id, switch) = (jen.id, str::uuid());
    db::query!("INSERT INTO ai_off_switches (id, workspace_id, switch) VALUES ({switch}, {id}, 'chat')")
        .insert()
        .await?;
    let http = right_model();
    assert_eq!(jen.say(&words(shop_id, sentence(1))).await?, empty);
    db::query!("DELETE FROM ai_off_switches WHERE workspace_id = {id}")
        .delete()
        .await?;
    db::query!("UPDATE ai_models SET input_price_per_mtok = 9000 WHERE workspace_id = {id}")
        .update()
        .await?;
    assert_eq!(jen.say(&words(shop_id, sentence(1))).await?, empty);
    http.assert_nothing_sent();
    // A text without numbers.
    assert_eq!(jen.say(&words(shop_id, "Closed.")).await?, empty);
    Ok(())
}

#[laravel::test(app = words_on)]
async fn sent_twice_costs_once(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app, "words-twice").await?;
    let http = right_model();
    let body = words(shop_id, sentence(1));
    // At the same moment, and then once more because the answer was lost.
    let (first, second) = tokio::join!(jen.send(&jen.owner, &body), jen.send(&jen.owner, &body));
    first.assert_status(200);
    assert_eq!(first.json()["is_read"], true);
    assert_eq!(first.json(), second.json());
    assert_eq!(jen.say(&body).await?, first.json());
    http.assert_sent_count(1);
    assert_eq!(
        (calls(jen.id).await?, jen.word_rows().await?, jen.turns().await?),
        (1, 1, 1)
    );
    // Spaces around the words are not other words. Another text, day or shop is.
    let spaced = with(body.clone(), json!({ "text": format!("  {} ", sentence(1)) }));
    assert_eq!(jen.say(&spaced).await?, first.json());
    for other in [json!({ "text": sentence(2) }), json!({ "day": "2027-01-19" })] {
        jen.send(&jen.owner, &with(body.clone(), other))
            .await
            .assert_status(409);
    }
    http.assert_sent_count(1);
    // Another person with the same turn has a card of their own.
    let helper = jen.member("accountant").await?;
    let other = jen.send(&helper, &body).await;
    other.assert_status(200);
    assert_eq!(other.json(), first.json());
    http.assert_sent_count(2);
    assert_eq!((jen.word_rows().await?, jen.turns().await?), (2, 2));
    Ok(())
}

/// The row stands and no card came: the server stopped while the AI read.
#[laravel::test(app = words_on)]
async fn a_reading_that_never_ended_gives_the_empty_card(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app, "words-stopped").await?;
    let http = right_model();
    let body = words(shop_id, sentence(1));
    jen.say(&body).await?;
    let id = jen.id;
    db::query!(
        "UPDATE questions SET state = 'later', choices = '[]', later_until = clock_timestamp() + interval '1 second'
         WHERE workspace_id = {id} AND kind = 'evening_words'"
    )
    .update()
    .await?;
    let empty = json!({ "is_read": false });
    assert_eq!(jen.say(&body).await?, empty);
    assert_eq!(jen.say(&body).await?, empty);
    http.assert_sent_count(1);
    Ok(())
}

#[laravel::test(app = words_on)]
async fn the_sentence_is_kept_in_one_place(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app, "words-one-place").await?;
    let _http = right_model();
    let card = jen.say(&words(shop_id, sentence(2))).await?;
    jen.done("day.close", "the-evening", blanks(&card, shop_id), json!({}))
        .await?;
    for text in [sentence(2), "Laman ng kaha", "Sarado na", "Utang ni", "kinuha ko"] {
        assert_eq!(
            jen.tables_with(text).await?,
            [("assistant_turns".to_owned(), 1)],
            "{text}"
        );
    }
    // The card and the receipt keep the short words.
    assert!(
        jen.tables_with("yelo")
            .await?
            .iter()
            .any(|(table, _)| table == "action_receipts")
    );
    Ok(())
}

#[laravel::test(app = words_on)]
async fn only_the_speaker_can_read_the_sentence(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app, "words-speaker").await?;
    let _http = right_model();
    jen.say(&words(shop_id, sentence(1))).await?;
    jen.say(&words(shop_id, sentence(2))).await?;
    jen.say(&with(words(shop_id, sentence(12)), json!({ "day": "2027-01-19" })))
        .await?;
    let id = jen.id;
    let threads: Vec<(Uuid, String, i64)> = db::query!(
        "SELECT t.id, t.title, (SELECT COUNT(*) FROM assistant_turns u WHERE u.thread_id = t.id)
         FROM assistant_threads t WHERE t.workspace_id = {id} ORDER BY 3 DESC"
    )
    .select_as()
    .await?;
    // One for each evening, and its title says nothing about it.
    assert_eq!(threads.iter().map(|(_, _, turns)| *turns).collect::<Vec<_>>(), [2, 1]);
    assert!(threads.iter().all(|(_, title, _)| title == TITLE));

    let admin = jen.member("admin").await?;
    for (user, sees) in [(&jen.owner, true), (&admin, false)] {
        let path = format!("/w/{}/assistant/threads", jen.slug);
        let list = app.get(&path).acting_as(user).await;
        list.assert_status(200);
        assert_eq!(list.json().to_string().contains(TITLE), sees);
        let thread = app.get(format!("{path}/{}", threads[0].0)).acting_as(user).await;
        thread.assert_status(if sees { 200 } else { 404 });
        assert_eq!(thread.text().contains("Laman ng kaha"), sees);
    }

    db::query!("UPDATE assistant_threads SET expires_at = expires_at - interval '30 days' WHERE workspace_id = {id}")
        .update()
        .await?;
    sweep_expired_threads_task().await?;
    assert_eq!(jen.tables_with("Laman ng kaha").await?, []);
    Ok(())
}

/// Said on January 18 and sent on January 19 at 00:20: the phone sends the day with the words.
#[laravel::test(app = words_on)]
async fn words_after_midnight_are_about_the_day_they_were_said(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app, "words-midnight").await?;
    app.travel_to("2027-01-19T00:20:00+08:00".parse::<Timestamp>()?);
    let _http = right_model();
    let card = jen.say(&words(shop_id, sentence(1))).await?;
    jen.done("day.close", "monday-evening", blanks(&card, shop_id), json!({}))
        .await?;
    let id = jen.id;
    let day: Option<String> =
        db::query!("SELECT day::text FROM shop_days WHERE workspace_id = {id} AND state = 'saved'")
            .scalar()
            .await?;
    assert_eq!(day.as_deref(), Some("2027-01-18"));
    Ok(())
}

/// The page has the box for a sentence only for somebody who may save, and only when a model that passed is there.
#[laravel::test(app = words_on)]
async fn the_page_offers_the_box_only_when_the_words_are_on(app: Application) -> laravel::Result<()> {
    let (jen, _) = Business::carinderia_with_numbers(&app, "words-page").await?;
    let viewer = jen.member("viewer").await?;
    let offers = async |user: &User| {
        let page = app.get(format!("/w/{}/today", jen.slug)).acting_as(user).await;
        page.assert_status(200);
        let text = page.text();
        assert!(text.contains("\"canSay\":"));
        text.contains("\"canSay\":true")
    };
    assert!(!offers(&jen.owner).await);
    add_model(jen.id, MODEL).await?;
    assert!(offers(&jen.owner).await);
    assert!(!offers(&viewer).await);
    Ok(())
}

#[laravel::test(app = words_on)]
async fn what_the_route_refuses_leaves_nothing(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app, "words-refused").await?;
    let http = right_model();
    let (viewer, accountant) = (jen.member("viewer").await?, jen.member("accountant").await?);
    let good = words(shop_id, sentence(1));
    let long = "a".repeat(1_001);
    let other = Business::without_vat(&app, "words-neighbour").await?;
    let table = [
        (&viewer, json!({}), 403),
        (&jen.owner, json!({ "text": "" }), 422),
        (&jen.owner, json!({ "text": " \n " }), 422),
        (&jen.owner, json!({ "text": long }), 422),
        (&jen.owner, json!({ "day": "2027-01-21" }), 422),
        (&jen.owner, json!({ "day": "Monday" }), 422),
        (&jen.owner, json!({ "shop": str::uuid() }), 422),
        (&jen.owner, json!({ "turn_id": "one" }), 422),
        (&jen.owner, json!({ "amount": "9,999" }), 422),
        (&other.owner, json!({}), 403),
    ];
    for (user, change, status) in table {
        let answer = jen.send(user, &with(good.clone(), change.clone())).await;
        answer.assert_status(status);
    }
    assert_eq!((jen.word_rows().await?, jen.turns().await?), (0, 0));
    http.assert_nothing_sent();
    jen.send(&accountant, &good).await.assert_status(200);
    Ok(())
}
