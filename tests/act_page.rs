//! The pages with the cards of a shop: who may save, and what is offered.

use std::time::Duration;

use act_page::{blanks_of, names};
use app::accounting::{date_in_timezone, seconds_until_next_date};
use app::models::User;
use laravel::db;
use laravel::str;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use shop::{Business, NOTHING, ONE_COST, person, shop, with};
use undo::undo_body;

#[path = "support/act_page.rs"]
mod act_page;
#[path = "support/external_database.rs"]
mod external_database;
#[path = "support/shop.rs"]
mod shop;
#[path = "support/undo.rs"]
mod undo;

#[laravel::test]
async fn the_page_opens_for_a_person_who_may_book(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::with_shop(&app, "carinderia").await?;
    let ice = jen.ice(shop_id).await?;
    let start = json!({ "shop": shop_id, "first_day": "2027-01-18" });
    let (ws_id, party_id) = (jen.id, str::uuid());
    db::query!(
        "INSERT INTO parties (id, workspace_id, name, party_type) VALUES ({party_id}, {ws_id}, 'Dodong', 'employee')"
    )
    .insert()
    .await?;
    let count = |list: &Value| list.as_array().expect("a list").len();
    for (role, may_add_a_cost, may_set_up_a_shop) in [
        ("owner", true, true),
        ("admin", true, false),
        ("accountant", true, false),
        ("bookkeeper", false, false),
        ("viewer", false, false),
    ] {
        let user = match role {
            "owner" => jen.owner.clone(),
            _ => jen.member(role).await?,
        };
        let today = jen.card_page(&user, "today").await?;
        assert_eq!(today["canSave"], may_add_a_cost, "{role}");
        assert_eq!(today["canSetUpShops"], may_set_up_a_shop, "{role}");
        assert_eq!(today["today"], "2027-01-20");
        let shops = jen.card_page(&user, "shop").await?;
        assert_eq!(shops["canSave"], may_set_up_a_shop, "{role}");
        assert_eq!(shops["canStart"], may_add_a_cost, "{role}");

        // A list that only a card offers is there only for who has that card, also when the open page asks.
        for (page, props) in [("today", today), ("shop", shops)] {
            let asked = app
                .get(format!("/w/carinderia/{page}"))
                .acting_as(&user)
                .header("X-Books-Person", user.id.to_string())
                .header("Accept", "application/json")
                .await
                .json();
            for values in [&props, &asked] {
                assert_eq!(count(&values["shops"]), 1, "{role} {page}");
                if page == "today" {
                    assert_eq!(count(&values["people"]) == 1, may_add_a_cost, "{role} {page}");
                    continue;
                }
                assert_eq!(count(&values["people"]) > 0, may_set_up_a_shop, "{role} {page}");
                for list in ["starts", "shops", "people"] {
                    let first = &values["first"][list];
                    assert_eq!(count(first), usize::from(may_add_a_cost), "{role} {page} {list}");
                }
            }
        }

        // The page says the same as the door.
        for (action, blanks, may) in [
            ("cost.save", &ice, may_add_a_cost),
            ("start.numbers", &start, may_add_a_cost),
            ("shop.save", &shop("The Carwash"), may_set_up_a_shop),
        ] {
            let look = json!({
                "action": action, "version": 1, "repeat_key": "a-look-1", "save": false, "blanks": blanks,
            });
            jen.knock(&user, look).await.assert_status(if may { 200 } else { 403 });
        }
    }
    assert_eq!(jen.rows().await?, NOTHING);

    let stranger = person("stranger@example.com").await?;
    for page in ["today", "shop"] {
        let url = format!("/w/carinderia/{page}");
        app.get(&url).acting_as(&stranger).await.assert_status(403);
        app.get(&url).await.assert_redirect_to("/login");
    }
    Ok(())
}

#[laravel::test]
async fn an_open_page_gets_the_day_the_shops_and_the_people(app: Application) -> laravel::Result<()> {
    let (jen, _) = Business::with_shop(&app, "carinderia").await?;
    Business::with_shop(&app, "carwash").await?;
    let url = "/w/carinderia/today";
    let ws_id = jen.id;
    let party_id = str::uuid();
    db::query!(
        "INSERT INTO parties (id, workspace_id, name, party_type) VALUES ({party_id}, {ws_id}, 'Dodong', 'employee')"
    )
    .insert()
    .await?;
    // At noon in Manila it is still the day before in Pago Pago. The day of the shop ends at 04:00.
    let mut days = Vec::new();
    for (timezone, day_ends_in) in [("Asia/Manila", 16 * 3600), ("Pacific/Pago_Pago", 11 * 3600)] {
        db::query!("UPDATE workspaces SET timezone = {timezone} WHERE id = {ws_id}")
            .update()
            .await?;
        let page = jen.card_page(&jen.owner, "today").await?;
        let day = app
            .get(url)
            .acting_as(&jen.owner)
            .header("X-Books-Person", jen.owner.id.to_string())
            .header("Accept", "application/json")
            .await;
        day.assert_status(200);
        assert_eq!(
            day.json(),
            json!({
                "today": page["today"], "day_ends_in": day_ends_in, "shops": page["shops"], "people": page["people"],
                "evening": page["evening"], "knock": page["knock"],
            })
        );
        assert_eq!(names(&day.json()["shops"]), ["The Carinderia"]);
        assert!(!names(&day.json()["shops"][0]["places"]).is_empty());
        assert_eq!(names(&day.json()["people"]), ["Dodong"]);
        days.push(page["today"].clone());
    }
    assert_ne!(days[0], days[1]);

    let stranger = person("stranger@example.com").await?;
    let json = ("Accept", "application/json");
    app.get(url).header(json.0, json.1).await.assert_status(401);
    app.get(url)
        .acting_as(&stranger)
        .header("X-Books-Person", stranger.id.to_string())
        .header(json.0, json.1)
        .await
        .assert_status(403);
    Ok(())
}

#[laravel::test]
async fn a_card_is_saved_only_by_the_person_it_was_made_for(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::with_shop(&app, "carinderia").await?;
    let ana = jen.member("accountant").await?;
    let stranger = person("stranger@example.com").await?;
    let look = jen.seen("cost.save", "ice-key-1", jen.ice(shop_id).await?).await;
    let save = with(look.clone(), json!({ "save": true }));
    let look = with(look, json!({ "save": false }));
    let setup = jen.setup().await?;
    let of_jen = Some(jen.owner.id.to_string());
    for (session, page_of) in [(&ana, of_jen.clone()), (&ana, None), (&stranger, of_jen)] {
        let other_cards = ["start.numbers", "day.close"].map(|action| with(save.clone(), json!({ "action": action })));
        for body in [&look, &save].into_iter().chain(&other_cards) {
            let mut knock = app.post("/w/carinderia/act").acting_as(session).json(body.clone());
            if let Some(id) = &page_of {
                knock = knock.header("X-Books-Person", id);
            }
            let refused = knock.await;
            refused.assert_status(401);
            assert!(refused.json().get("answer").is_none(), "{}", refused.text());
        }
        for page in ["today", "shop"] {
            let mut ask = app
                .get(format!("/w/carinderia/{page}"))
                .acting_as(session)
                .header("Accept", "application/json");
            if let Some(id) = &page_of {
                ask = ask.header("X-Books-Person", id);
            }
            let refused = ask.await;
            refused.assert_status(401);
            assert!(refused.json().get("shops").is_none(), "{}", refused.text());
        }
    }
    assert_eq!((jen.rows().await?, jen.setup().await?), (NOTHING, setup));

    assert_eq!(jen.knock(&jen.owner, save).await.json()["answer"], "done");
    assert_eq!(jen.rows().await?, ONE_COST);
    Ok(())
}

#[laravel::test]
async fn after_midnight_the_card_has_the_day_that_the_door_takes(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let day_at = async |time: &str| -> laravel::Result<Value> {
        // January 6 in Manila.
        app.travel_to(format!("2027-01-06T{time}:00+08:00").parse::<Timestamp>()?);
        let page = jen.card_page(&jen.owner, "today").await?;
        let asked = app
            .get("/w/carinderia/today")
            .acting_as(&jen.owner)
            .header("X-Books-Person", jen.owner.id.to_string())
            .header("Accept", "application/json")
            .await
            .json();
        assert_eq!(asked["today"], page["today"]);
        Ok(json!([asked["today"], asked["day_ends_in"]]))
    };
    // Without a shop it is the day of the business.
    assert_eq!(day_at("01:30").await?, json!(["2027-01-06", 81_000]));

    let carinderia = jen.save_shop("shop-key-1", shop("The Carinderia")).await;
    assert_eq!(day_at("01:30").await?, json!(["2027-01-05", 9_000]));
    let ice = with(jen.ice(carinderia).await?, json!({ "day": "2027-01-05" }));
    jen.cost("ice-key-1", ice).await;
    assert_eq!(day_at("03:59").await?, json!(["2027-01-05", 60]));
    assert_eq!(day_at("04:00").await?, json!(["2027-01-06", 86_400]));

    // The earliest day counts, and the page asks again when the day of any shop changes.
    let night_food = jen.save_shop("shop-key-2", shop("Night Food")).await;
    db::query!("UPDATE shops SET day_ends_at = '02:00' WHERE id = {night_food}")
        .update()
        .await?;
    assert_eq!(day_at("01:30").await?, json!(["2027-01-05", 1_800]));
    assert_eq!(day_at("02:30").await?, json!(["2027-01-05", 5_400]));
    assert_eq!(day_at("04:00").await?, json!(["2027-01-06", 79_200]));
    Ok(())
}

/// The table in docs/plans/blueprint/steps/step-1.md, "When a page with the day of a shop asks again".
#[laravel::test]
async fn a_page_asks_again_when_a_day_that_it_shows_ends(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let viewer = jen.member("viewer").await?;
    let asks = async |user: &User, url: &str| -> Value {
        let asked = app
            .get(url)
            .acting_as(user)
            .header("X-Books-Person", user.id.to_string())
            .header("Accept", "application/json")
            .await;
        asked.assert_status(200);
        asked.json()
    };
    let rows: [(&[&str], &str, &[&str], u64); 11] = [
        (&[], "18T23:59:59", &[], 1),
        (&[], "19T00:00:00", &[], 86_400),
        (&["04:00"], "18T23:59:59", &["18"], 14_401),
        (&["04:00"], "19T00:00:00", &["18"], 14_400),
        (&["04:00"], "19T03:59:59", &["18"], 1),
        (&["04:00"], "19T04:00:00", &["19"], 86_400),
        (&["04:00"], "19T04:00:01", &["19"], 86_399),
        (&["04:00", "02:00"], "19T01:59:59", &["18", "18"], 1),
        (&["04:00", "02:00"], "19T02:00:00", &["18", "19"], 7_200),
        (&["04:00", "02:00"], "19T03:59:59", &["18", "19"], 1),
        (&["04:00", "02:00"], "19T04:00:00", &["19", "19"], 79_200),
    ];
    let mut shops = Vec::new();
    for (ends, time, days, seconds) in rows {
        for (at, end) in ends.iter().copied().enumerate().skip(shops.len()) {
            let id = jen
                .save_shop(&format!("shop-key-{at}"), shop(&format!("Shop {at}")))
                .await;
            db::query!("UPDATE shops SET day_ends_at = {end}::time WHERE id = {id}")
                .update()
                .await?;
            shops.push(id);
        }
        app.travel_to(format!("2027-01-{time}+08:00").parse::<Timestamp>()?);
        let page = asks(&jen.owner, "/w/carinderia/shop").await;
        let starts = page["first"]["starts"].as_array().expect("the first numbers");
        let shown: Vec<_> = shops
            .iter()
            .map(|id| starts.iter().find(|start| start["shop"] == json!(id)).expect("a shop")["shop_today"].clone())
            .collect();
        let days: Vec<_> = days.iter().map(|day| json!(format!("2027-01-{day}"))).collect();
        assert_eq!(
            (shown, &page["day_ends_in"]),
            (days, &json!(seconds)),
            "{ends:?} {time}"
        );

        // Whoever looks, and on the other pages with the day of a shop.
        for (user, url, seconds) in [
            (&viewer, "/w/carinderia/shop", seconds),
            (&jen.owner, "/w/carinderia/today", seconds),
            (&jen.owner, "/today", seconds.min(3_600)),
        ] {
            assert_eq!(asks(user, url).await["day_ends_in"], seconds, "{url} {ends:?} {time}");
        }
    }
    Ok(())
}

#[test]
fn the_day_ends_at_midnight_in_the_zone_of_the_business() {
    for (now, timezone, seconds) in [
        ("2027-01-18T15:59:59Z", "Asia/Manila", 1),
        ("2027-01-18T15:59:59.5Z", "Asia/Manila", 1),
        ("2027-01-18T16:00:00Z", "Asia/Manila", 86_400),
        ("2027-01-18T23:59:30Z", "UTC", 30),
        // The day on which the clock goes forward has 23 hours.
        ("2027-03-14T05:00:00Z", "America/New_York", 82_800),
    ] {
        let now: Timestamp = now.parse().unwrap();
        assert_eq!(seconds_until_next_date(now, timezone), seconds, "{now} {timezone}");
        let day = |later: u64| date_in_timezone(now + Duration::from_secs(later), timezone);
        assert_eq!(day(seconds), day(0).tomorrow().unwrap(), "{now} {timezone}");
    }
}

#[laravel::test]
async fn an_open_page_gets_only_the_shops_and_who_can_close_them(app: Application) -> laravel::Result<()> {
    let (jen, _) = Business::with_shop(&app, "carinderia").await?;
    Business::with_shop(&app, "carwash").await?;
    let page = jen.card_page(&jen.owner, "shop").await?;
    let url = "/w/carinderia/shop";
    let json = ("Accept", "application/json");
    let now = app
        .get(url)
        .acting_as(&jen.owner)
        .header("X-Books-Person", jen.owner.id.to_string())
        .header(json.0, json.1)
        .await;
    now.assert_status(200);
    assert_eq!(
        now.json(),
        json!({
            "day_ends_in": 16 * 3600, "shops": page["shops"], "people": page["people"], "first": page["first"],
        })
    );
    assert!(now.json()["shops"][0]["updated_at"].is_string());

    let stranger = person("stranger@example.com").await?;
    app.get(url).header(json.0, json.1).await.assert_status(401);
    app.get(url)
        .acting_as(&stranger)
        .header("X-Books-Person", stranger.id.to_string())
        .header(json.0, json.1)
        .await
        .assert_status(403);
    Ok(())
}

#[laravel::test]
async fn only_open_places_of_this_business_are_offered(app: Application) -> laravel::Result<()> {
    let (jen, carinderia) = Business::with_shop(&app, "carinderia").await?;
    let night_food = jen.save_shop("shop-key-2", shop("Night Food")).await;
    let gave_up = jen.save_shop("shop-key-3", shop("Party Trays")).await;
    let without_drawer = with(
        shop("Party Trays"),
        json!({ "shop": gave_up, "drawer": false, "stays_in_drawer": "" }),
    );
    jen.save_shop("shop-key-4", without_drawer).await;
    let closed = jen.save_shop("shop-key-5", shop("Old Shop")).await;
    db::query!("UPDATE shops SET closed_on = '2027-01-10' WHERE id = {closed}")
        .update()
        .await?;
    Business::with_shop(&app, "carwash").await?;

    let shared = ["Box at Home", "GCash", "Cash in Bank"];
    let page = jen.card_page(&jen.owner, "today").await?;
    assert_eq!(names(&page["shops"]), ["Night Food", "Party Trays", "The Carinderia"]);
    for (position, id, drawer) in [
        (2, carinderia, Some("Cash on Hand")),
        (0, night_food, Some("Drawer Night Food")),
        (1, gave_up, None),
    ] {
        let offered = &page["shops"][position];
        assert_eq!(offered["id"], json!(id));
        let expected: Vec<&str> = drawer.into_iter().chain(shared).collect();
        assert_eq!(names(&offered["places"]), expected);
        let first = drawer.map(|_| &offered["places"][0]["id"]);
        assert_eq!(first.unwrap_or(&json!(null)), &offered["drawer_id"]);
    }

    let (gcash, bank, drawer) = (
        jen.place("10120").await?,
        jen.place("10200").await?,
        jen.place("10100").await?,
    );
    db::query!("UPDATE financial_accounts SET is_active = false WHERE id IN ({gcash}, {drawer})")
        .update()
        .await?;
    db::query!("UPDATE financial_accounts SET currency_code = 'USD' WHERE id = {bank}")
        .update()
        .await?;
    let page = jen.card_page(&jen.owner, "today").await?;
    assert_eq!(names(&page["shops"][2]["places"]), ["Box at Home"]);
    assert!(page["shops"][2]["drawer_id"].is_null());
    Ok(())
}

#[laravel::test]
async fn only_open_people_of_this_business_are_offered(app: Application) -> laravel::Result<()> {
    let (jen, _) = Business::with_shop(&app, "carinderia").await?;
    let (luz, _) = Business::with_shop(&app, "carwash").await?;
    for (business, name, is_active) in [
        (&jen, "Tess", true),
        (&jen, "dodong", true),
        (&jen, "Kiko", false),
        (&luz, "Ben", true),
    ] {
        let (id, ws_id) = (str::uuid(), business.id);
        db::query!(
            "INSERT INTO parties (id, workspace_id, name, party_type, is_active)
             VALUES ({id}, {ws_id}, {name}, 'customer', {is_active})"
        )
        .insert()
        .await?;
    }
    let page = jen.card_page(&jen.owner, "today").await?;
    assert_eq!(names(&page["people"]), ["dodong", "Tess"]);
    Ok(())
}

#[laravel::test]
async fn the_three_businesses_are_set_up_and_come_back_as_they_were_typed(app: Application) -> laravel::Result<()> {
    for (slug, name, changes) in [
        ("carinderia", "The Carinderia", json!({})),
        (
            "carwash",
            "The Carwash",
            json!({ "colour": "blue", "open_days": "1234567", "stays_in_drawer": "1,000" }),
        ),
        (
            "software",
            "The Software",
            json!({ "drawer": false, "box_at_home": false, "stays_in_drawer": "", "colour": "purple" }),
        ),
    ] {
        let business = Business::without_vat(&app, slug).await?;
        assert_eq!(business.card_page(&business.owner, "shop").await?["shops"], json!([]));
        let owner_id = business.owner.id.to_string();
        let typed = with(with(shop(name), changes), json!({ "who_closes": owner_id }));
        let shop_id = business.save_shop("shop-key-1", typed.clone()).await;

        let page = business.card_page(&business.owner, "shop").await?;
        let stays = typed["stays_in_drawer"].as_str().expect("text").replace(',', "");
        let expected = with(typed, json!({ "shop": shop_id, "stays_in_drawer": stays }));
        assert_eq!(blanks_of(&page["shops"][0]), expected);
        assert_eq!(page["shops"].as_array().map(Vec::len), Some(1));
        assert_eq!(page["people"], json!([{ "id": owner_id, "name": "Jen" }]));

        // What the page got can be sent back as it is, and then nothing is different.
        business.save_shop("shop-key-2", blanks_of(&page["shops"][0])).await;
        let again = business.card_page(&business.owner, "shop").await?;
        assert_eq!(blanks_of(&again["shops"][0]), blanks_of(&page["shops"][0]));
    }
    Ok(())
}

/// In a database of its own, because each save has to be a transaction with its own time.
#[laravel::test]
async fn the_page_and_the_receipt_know_which_save_the_shop_is_from(_app: Application) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app("act_page").await?;
    let app = external_app.clone();
    let outcome = external_app
        .scope(async move || {
            let jen = Business::without_vat(&app, "carinderia").await?;
            let first = jen.act("shop.save", "shop-key-1", shop("The Carinderia")).await;
            let loaded = jen.card_page(&jen.owner, "shop").await?["shops"][0].clone();
            let later = with(blanks_of(&loaded), json!({ "closes_at": "21:00" }));
            let second = jen.act("shop.save", "shop-key-2", later.clone()).await;
            let reloaded = jen.card_page(&jen.owner, "shop").await?["shops"][0].clone();

            let look = json!({
                "action": "shop.save", "version": 1, "repeat_key": "shop-key-3", "save": false, "blanks": later,
            });
            let now = jen.knock(&jen.owner, look).await.json()["shop_now"].clone();
            assert_eq!(first["receipt"]["records"][0]["id"], loaded["shop"]);
            assert_eq!(first["receipt"]["created_at"], loaded["updated_at"]);
            assert_eq!(second["receipt"]["created_at"], reloaded["updated_at"]);
            assert_eq!(now["updated_at"], reloaded["updated_at"]);
            assert_ne!(now["updated_at"], loaded["updated_at"]);
            Ok(())
        })
        .await;
    external_database::drop_database(database).await?;
    outcome
}

#[laravel::test]
async fn a_person_who_left_does_not_close_the_shop_any_more(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let dado = jen.member("viewer").await?;
    let closes = json!({ "who_closes": dado.id.to_string() });
    jen.save_shop("shop-key-1", with(shop("The Carinderia"), closes)).await;
    let (ws_id, dado_id) = (jen.id, dado.id as i64);
    db::query!("DELETE FROM workspace_members WHERE workspace_id = {ws_id} AND user_id = {dado_id}")
        .delete()
        .await?;

    let page = jen.card_page(&jen.owner, "shop").await?;
    assert_eq!(page["shops"][0]["who_closes"], "");
    assert_eq!(names(&page["people"]), ["Jen"]);
    Ok(())
}

#[laravel::test]
async fn the_entry_page_names_the_receipt_that_undo_takes(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::with_shop(&app, "carinderia").await?;
    let receipt = jen.cost("ice-key-1", jen.ice(shop_id).await?).await;
    let ws_id = jen.id;
    let entry = db::query!("SELECT id::text FROM journal_headers WHERE workspace_id = {ws_id}")
        .scalar::<String>()
        .await?
        .expect("an entry");
    let page = jen.card_page(&jen.owner, &format!("transactions/{entry}")).await?;
    assert_eq!(page["savedByCard"], true);
    assert_eq!(page["receiptId"], json!(receipt));
    assert_eq!(jen.rows().await?, ONE_COST);

    let journal = jen.journal().await?;
    let undone = jen.look_then_save(undo_body(&receipt, json!({}))).await;
    assert_eq!(undone["answer"], "done", "{undone}");
    jen.assert_undo_kept_the_books(&journal, undo_body(&receipt, json!({})))
        .await?;
    let page = jen.card_page(&jen.owner, &format!("transactions/{entry}")).await?;
    assert!(page["entry"]["reversed_by_journal_id"].is_string());
    Ok(())
}
