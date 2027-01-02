//! The page of all businesses of a person.

use app::models::User;
use laravel::db;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use shop::{Business, id_of, with};
use undo::undo_body;

#[path = "support/asked.rs"]
mod asked;
#[path = "support/evening.rs"]
mod evening;
#[path = "support/practice.rs"]
mod practice;
#[path = "support/shop.rs"]
mod shop;
#[path = "support/undo.rs"]
mod undo;

/// 8:41 pm in Manila.
const CLOSING_TIME: &str = "2027-01-18T12:41:00Z";

/// Luz has the Carwash, Jen the Carinderia, and the keeper the Software. The keeper has the books of all three.
struct Three {
    luz: Business,
    jen: Business,
    keeper: Business,
    /// Jen's evening, which she did not save yet.
    evening: Value,
}

async fn named(user: &User, name: &str) -> laravel::Result<()> {
    let id = user.id as i64;
    db::query!("UPDATE users SET name = {name} WHERE id = {id}")
        .update()
        .await?;
    Ok(())
}

/// The receipts that have no time of the test clock get this one, because the database writes them with its own clock.
async fn written_at(business: &Business, time: &str) -> laravel::Result<()> {
    let id = business.id;
    db::query!(
        "UPDATE action_receipts SET created_at = {time}::text::timestamptz
         WHERE workspace_id = {id} AND why IS NULL"
    )
    .update()
    .await?;
    db::query!("UPDATE action_receipts SET why = 'the test set its time' WHERE workspace_id = {id}")
        .update()
        .await?;
    Ok(())
}

/// Monday evening. Luz and the keeper saved their day, and Jen did not.
async fn three(app: &Application) -> laravel::Result<Three> {
    let (luz, shop_id) = Business::before_the_start(app, "carwash", "The Carwash", json!({})).await?;
    let start = luz.start_of_the_carwash(shop_id).await?;
    luz.done("start.numbers", "start-key-1", start, json!({})).await?;
    written_at(&luz, "2027-01-17T08:00:00Z").await?;
    let evening = luz.evening_of_the_carwash(shop_id).await?;
    luz.done("day.close", "day-key-1", evening, json!({})).await?;
    written_at(&luz, "2027-01-18T12:10:00Z").await?;

    let (jen, shop_id) = Business::carinderia_with_numbers(app, "carinderia").await?;
    written_at(&jen, "2027-01-17T08:00:00Z").await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;

    let no_drawer = json!({ "drawer": false, "box_at_home": false, "stays_in_drawer": "" });
    let (keeper, shop_id) = Business::before_the_start(app, "software", "The Software", no_drawer).await?;
    let start = json!({
        "shop": shop_id, "first_day": "2027-01-18",
        "places": keeper.places(&[("10120", "22,540"), ("10200", "65,720")]).await?,
        "owed_to_us": [{ "person": "Green Gate School", "amount": "30,000" }],
    });
    keeper.done("start.numbers", "start-key-1", start, json!({})).await?;
    written_at(&keeper, "2027-01-17T08:00:00Z").await?;
    let day = json!({
        "shop": shop_id, "day": "2027-01-18",
        "wallet_in": keeper.places(&[("10120", "5,000")]).await?,
        "old_debts_paid": [
            { "person": "Green Gate School", "amount": "29,400", "place": keeper.place("10200").await? },
        ],
    });
    keeper.done("day.close", "day-key-1", day, json!({})).await?;
    written_at(&keeper, "2027-01-18T12:20:00Z").await?;

    for (business, name) in [(&luz, "Luz"), (&jen, "Jen"), (&keeper, "The keeper")] {
        named(&business.owner, name).await?;
    }
    for business in [&luz, &jen] {
        business.let_in(&keeper.owner, "admin").await?;
    }
    for (slug, age) in [("carwash", 3), ("carinderia", 2), ("software", 1)] {
        db::query!("UPDATE workspaces SET created_at = now() - make_interval(days => {age}::int) WHERE slug = {slug}")
            .update()
            .await?;
    }
    app.travel_to(CLOSING_TIME.parse::<Timestamp>()?);
    Ok(Three {
        luz,
        jen,
        keeper,
        evening,
    })
}

impl Three {
    async fn jen_closes(&self) -> laravel::Result<String> {
        let receipt = self
            .jen
            .done("day.close", "day-key-1", self.evening.clone(), json!({}))
            .await?;
        written_at(&self.jen, CLOSING_TIME).await?;
        Ok(receipt)
    }

    async fn page(&self) -> laravel::Result<Value> {
        self.jen.all_businesses(&self.keeper.owner).await
    }
}

/// The slug, the state and the number of each business on the page.
fn numbers(page: &Value) -> Vec<(String, String, Value)> {
    let businesses = page["businesses"].as_array().expect("businesses");
    let text = |value: &Value| value.as_str().expect("text").to_string();
    businesses
        .iter()
        .map(|one| (text(&one["slug"]), text(&one["state"]), one["sold"].clone()))
        .collect()
}

fn line(slug: &str, state: &str, sold: Value) -> (String, String, Value) {
    (slug.into(), state.into(), sold)
}

fn together(sold: &str, is_so_far: bool) -> Value {
    json!({ "sold": sold, "currency": "PHP", "is_so_far": is_so_far })
}

#[laravel::test]
async fn three_numbers_and_one_sum(app: Application) -> laravel::Result<()> {
    let three = three(&app).await?;
    three.jen_closes().await?;
    let page = three.page().await?;
    assert_eq!(
        numbers(&page),
        [
            line("carwash", "saved", json!("4200")),
            line("carinderia", "saved", json!("3850")),
            line("software", "saved", json!("5000")),
        ]
    );
    assert_eq!(page["together"], together("13050", false));
    assert!(!page.to_string().contains("29400"), "an old bill is no sale of today");
    assert_eq!(three.luz.questions().await?.len(), 1);
    assert_eq!(page["questions"], 2, "soap and ice");
    Ok(())
}

#[laravel::test]
async fn one_day_is_still_open(app: Application) -> laravel::Result<()> {
    let three = three(&app).await?;
    let page = three.page().await?;
    assert_eq!(numbers(&page)[1], line("carinderia", "open", json!(null)));
    assert_eq!(page["together"], together("9200", true));
    Ok(())
}

#[laravel::test]
async fn what_happened_has_undo(app: Application) -> laravel::Result<()> {
    let three = three(&app).await?;
    let receipt = three.jen_closes().await?;
    let page = three.page().await?;
    let happened = page["happened"].as_array().expect("lines");
    let said: Vec<String> = happened
        .iter()
        .map(|line| format!("{} {} {}", line["person"], line["action"], line["what"]).replace('"', ""))
        .collect();
    assert_eq!(
        said,
        [
            "Jen day.close The Carinderia",
            "The keeper day.close The Software",
            "Luz day.close The Carwash"
        ]
    );
    assert_eq!(happened[0]["receipt_id"], json!(receipt));
    assert_eq!(happened[0]["slug"], "carinderia");

    three.jen.undo(&receipt, json!({})).await?;
    let page = three.page().await?;
    assert_eq!(page["together"], together("9200", true));
    assert_eq!(page["happened"].as_array().expect("lines").len(), 2);
    Ok(())
}

/// Each action that leaves a receipt has its words, and the button only where the door can take it back.
#[laravel::test]
async fn each_save_of_today_is_a_line(app: Application) -> laravel::Result<()> {
    let three = three(&app).await?;
    let jen = &three.jen;
    let shop_id = id_of(&three.evening["shop"]);
    jen.done("cost.save", "cost-key-1", jen.ice(shop_id).await?, json!({}))
        .await?;
    written_at(jen, "2027-01-18T12:31:00Z").await?;
    let answer = jen.answer_to("cost.word:ice", "50100", "always").await?;
    jen.done("question.answer", "answer-key-1", answer, json!({})).await?;
    written_at(jen, "2027-01-18T12:32:00Z").await?;
    let without_ice =
        json!({ "paid_out": [{ "what": "Market", "amount": "1,500" }, { "what": "Helper", "amount": "500" }] });
    jen.done(
        "day.close",
        "day-key-1",
        with(three.evening.clone(), without_ice),
        json!({}),
    )
    .await?;
    written_at(jen, "2027-01-18T12:33:00Z").await?;
    let fix = json!({ "shop": shop_id, "day": "2027-01-18", "i_took": "310" });
    jen.done("day.fix", "fix-key-1", fix, json!({})).await?;
    written_at(jen, "2027-01-18T12:34:00Z").await?;
    let renamed = with(shop::shop("Jen's Carinderia"), json!({ "shop": shop_id }));
    jen.save_shop("shop-key-2", renamed).await;
    written_at(jen, "2027-01-18T12:35:00Z").await?;

    let page = jen.all_businesses(&jen.owner).await?;
    let lines: Vec<Value> = page["happened"]
        .as_array()
        .expect("lines")
        .iter()
        .map(|line| {
            json!([
                line["action"],
                line["what"],
                line["account"],
                line["amount"],
                line["may_undo"]
            ])
        })
        .collect();
    assert_eq!(
        json!(lines),
        json!([
            ["shop.save", "Jen's Carinderia", null, null, false],
            ["day.fix", "Jen's Carinderia", null, null, true],
            ["day.close", "Jen's Carinderia", null, null, true],
            ["question.answer", "Ice", "Cost of Goods Sold", null, true],
            ["cost.save", "Ice", null, "90", true],
        ])
    );
    Ok(())
}

#[laravel::test]
async fn undo_needs_the_right(app: Application) -> laravel::Result<()> {
    let three = three(&app).await?;
    let receipt = three.jen_closes().await?;
    let viewer = three.jen.member("viewer").await?;
    let page = three.jen.all_businesses(&viewer).await?;
    assert_eq!(page["happened"][0]["may_undo"], false);
    let body = undo_body(&receipt, json!({}));
    three.jen.knock(&viewer, body.clone()).await.assert_status(403);

    assert_eq!(three.page().await?["happened"][0]["may_undo"], true);
    let look = three.jen.knock(&three.keeper.owner, body.clone()).await.json();
    let save = with(body, json!({ "save": true, "seen_hash": look["seen_hash"] }));
    let done = three.jen.knock(&three.keeper.owner, save).await.json();
    assert_eq!(done["answer"], "done", "{done}");
    Ok(())
}

#[laravel::test]
async fn i_see_only_my_businesses(app: Application) -> laravel::Result<()> {
    let three = three(&app).await?;
    let outsider = shop::person("outside@example.com").await?;
    for (user, slugs) in [
        (&three.jen.owner, vec!["carinderia"]),
        (&outsider, vec![]),
        (&three.keeper.owner, vec!["carwash", "carinderia", "software"]),
    ] {
        let page = three.jen.all_businesses(user).await?;
        let seen: Vec<String> = numbers(&page).into_iter().map(|(slug, ..)| slug).collect();
        assert_eq!(seen, slugs);
        for line in page["happened"].as_array().expect("lines") {
            assert!(slugs.contains(&line["slug"].as_str().expect("a slug")));
        }
    }
    app.get("/today").await.assert_redirect_to("/login");
    // A page of somebody else is not given to the person who is signed in now.
    app.get("/today")
        .acting_as(&three.jen.owner)
        .header("Accept", "application/json")
        .header("X-Books-Person", outsider.id.to_string())
        .await
        .assert_status(401);
    Ok(())
}

#[laravel::test]
async fn two_or_more_businesses_open_their_page(app: Application) -> laravel::Result<()> {
    let three = three(&app).await?;
    let outsider = shop::person("outside@example.com").await?;
    for (user, home) in [
        (&outsider, "/workspaces/create"),
        (&three.jen.owner, "/w/carinderia/today"),
        (&three.keeper.owner, "/today"),
    ] {
        app.get("/home").acting_as(user).await.assert_redirect_to(home);
    }
    Ok(())
}

#[laravel::test]
async fn two_currencies_have_no_sum(app: Application) -> laravel::Result<()> {
    let three = three(&app).await?;
    let id = three.keeper.id;
    db::query!("UPDATE workspaces SET functional_currency = 'USD' WHERE id = {id}")
        .update()
        .await?;
    let page = three.page().await?;
    assert_eq!(numbers(&page)[2], line("software", "saved", json!("5000")));
    assert_eq!(page["businesses"][2]["currency"], "USD");
    assert_eq!(page["together"], json!(null));
    Ok(())
}

#[laravel::test]
async fn a_practice_business_is_not_in_the_sum(app: Application) -> laravel::Result<()> {
    let three = three(&app).await?;
    three.jen_closes().await?;
    let id = three.keeper.id;
    // In another currency too, which does not matter to the others.
    db::query!("UPDATE workspaces SET is_practice = TRUE, functional_currency = 'USD' WHERE id = {id}")
        .update()
        .await?;
    let page = three.page().await?;
    assert_eq!(numbers(&page)[2], line("software", "saved", json!("5000")));
    assert_eq!(page["businesses"][2]["is_practice"], true);
    assert_eq!(page["together"], together("8050", false));
    practice::assert_nothing_goes_out("software").await
}

#[laravel::test]
async fn one_broken_business_does_not_hide_the_others(app: Application) -> laravel::Result<()> {
    let three = three(&app).await?;
    three.jen_closes().await?;
    // Every look at the shops of the Carinderia fails.
    let id = three.jen.id;
    let broken = format!(
        "CREATE FUNCTION pg_temp.fails_for_one(one UUID) RETURNS BOOLEAN LANGUAGE plpgsql AS
         $$ BEGIN IF one = '{id}' THEN RAISE EXCEPTION 'broken'; END IF; RETURN TRUE; END $$"
    );
    let database = db::default_connection()?;
    for sql in [
        broken,
        "CREATE POLICY one_is_broken ON shops AS RESTRICTIVE FOR SELECT TO app_runtime
         USING (pg_temp.fails_for_one(workspace_id))"
            .to_string(),
    ] {
        database.query(db::AssertSqlSafe(sql)).statement().await?;
    }
    let page = three.page().await?;
    assert_eq!(
        numbers(&page),
        [
            line("carwash", "saved", json!("4200")),
            line("carinderia", "not_loaded", json!(null)),
            line("software", "saved", json!("5000")),
        ]
    );
    assert_eq!(page["together"], together("9200", true));
    assert_eq!(page["happened"].as_array().expect("lines").len(), 2);
    assert_eq!(page["questions"], 1);
    Ok(())
}

/// The table "What a business says": the days of its shops, and then its state and its number.
#[laravel::test]
async fn the_shops_of_a_business_make_one_line(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    app.travel_to(CLOSING_TIME.parse::<Timestamp>()?);
    let now = async || -> laravel::Result<(String, Value, Value)> {
        let page = jen.all_businesses(&jen.owner).await?;
        let (_, state, sold) = numbers(&page).remove(0);
        Ok((state, sold, page["together"].clone()))
    };
    let only_gcash = json!({ "drawer": false, "box_at_home": false, "stays_in_drawer": "" });
    let none = json!(null);
    assert_eq!(now().await?, ("no_shop".into(), none.clone(), none.clone()));

    let first = jen
        .save_shop("shop-key-1", with(shop::shop("Day Food"), only_gcash.clone()))
        .await;
    assert_eq!(now().await?, ("open".into(), none.clone(), none.clone()));
    let rest = json!({ "shop": first, "day": "2027-01-18", "how_often": "once" });
    jen.done("day.rest", "rest-key-1", rest, json!({})).await?;
    assert_eq!(now().await?, ("rest".into(), none.clone(), none.clone()));

    let second = jen
        .save_shop("shop-key-2", with(shop::shop("Night Food"), only_gcash))
        .await;
    assert_eq!(now().await?, ("open".into(), none.clone(), none));
    let day = |shop: laravel::str::Uuid, wallet_in: Value| json!({ "shop": shop, "day": "2027-01-18", "wallet_in": wallet_in });
    let sold = jen.places(&[("10120", "700")]).await?;
    jen.done("day.close", "day-key-1", day(second, sold), json!({})).await?;
    assert_eq!(now().await?, ("saved".into(), json!("700"), together("700", false)));

    let undone = json!({ "shop": first, "day": "2027-01-18", "what": "Ice", "amount": "1", "paid_from": jen.place("10120").await? });
    jen.done("cost.save", "cost-key-1", undone, json!({})).await?;
    assert_eq!(now().await?, ("open".into(), json!("700"), together("700", true)));
    let sold = jen.places(&[("10120", "300")]).await?;
    jen.done("day.close", "day-key-2", day(first, sold), json!({})).await?;
    assert_eq!(now().await?, ("saved".into(), json!("1000"), together("1000", false)));
    // A day without a sale is saved too, and its number is 0.
    Ok(())
}

/// The table "The day of a business". The number, the word and the lines speak about the same day.
#[laravel::test]
async fn the_page_speaks_about_the_day_of_the_shop(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    app.travel_to("2027-01-18T12:00:00Z".parse::<Timestamp>()?);
    let only_gcash = json!({ "drawer": false, "box_at_home": false, "stays_in_drawer": "" });
    let food = jen
        .save_shop("shop-key-1", with(shop::shop("The Carinderia"), only_gcash.clone()))
        .await;
    written_at(&jen, "2027-01-17T08:00:00Z").await?;
    let close = async |key: &str, shop: laravel::str::Uuid, day: &str, at: &str| -> laravel::Result<String> {
        app.travel_to(at.parse::<Timestamp>()?);
        let wallet_in = jen.places(&[("10120", "700")]).await?;
        let blanks = json!({ "shop": shop, "day": day, "wallet_in": wallet_in });
        let receipt = jen.done("day.close", key, blanks, json!({})).await?;
        written_at(&jen, at).await?;
        Ok(receipt)
    };
    let assert_says = async |at: &str, state: &str, sold: Value, lines: &[&str]| -> laravel::Result<()> {
        app.travel_to(at.parse::<Timestamp>()?);
        let page = jen.all_businesses(&jen.owner).await?;
        assert_eq!(numbers(&page), [line("carinderia", state, sold)], "{at}");
        let happened = page["happened"].as_array().expect("lines");
        let said: Vec<String> = happened
            .iter()
            .map(|line| format!("{} {}", line["action"], line["what"]).replace('"', ""))
            .collect();
        assert_eq!(said, lines, "{at}");
        Ok(())
    };
    let (sold, none) = (json!("700"), json!(null));
    let closed = ["day.close The Carinderia"];

    // The times of the business are 8 hours ahead of these.
    assert_says("2027-01-18T15:59:00Z", "open", none.clone(), &[]).await?;
    let receipt = close("day-key-1", food, "2027-01-18", "2027-01-18T16:40:00Z").await?;
    assert_says("2027-01-18T16:40:00Z", "saved", sold.clone(), &closed).await?;
    assert_says("2027-01-18T19:59:59Z", "saved", sold.clone(), &closed).await?;
    assert_says("2027-01-18T20:00:00Z", "open", none.clone(), &[]).await?;
    assert_says("2027-01-19T04:00:00Z", "open", none.clone(), &[]).await?;

    // Monday is saved late, at noon on Tuesday.
    assert_eq!(jen.undo(&receipt, json!({})).await?["answer"], "done");
    close("day-key-2", food, "2027-01-18", "2027-01-19T04:00:00Z").await?;
    assert_says("2027-01-19T04:01:00Z", "open", none, &[]).await?;
    close("day-key-3", food, "2027-01-19", "2027-01-19T12:00:00Z").await?;
    assert_says("2027-01-19T12:00:00Z", "saved", sold.clone(), &closed).await?;

    // Another shop whose day ends at 2:00. At 3:00 only the Carinderia still has Tuesday.
    let night = jen
        .save_shop("shop-key-2", with(shop::shop("Night Food"), only_gcash))
        .await;
    written_at(&jen, "2027-01-17T08:00:00Z").await?;
    db::query!("UPDATE shops SET day_ends_at = '02:00' WHERE id = {night}")
        .update()
        .await?;
    close("day-key-4", night, "2027-01-19", "2027-01-19T17:00:00Z").await?;
    let both = ["day.close Night Food", "day.close The Carinderia"];
    assert_says("2027-01-19T17:59:59Z", "saved", json!("1400"), &both).await?;
    assert_says("2027-01-19T19:00:00Z", "open", sold, &closed).await
}
