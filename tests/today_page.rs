//! The page Today: what it gives to close the day with boxes, and what the door makes of it.

use act_page::names;
use app::mail::WorkspaceInvitationMailable;
use app::models::User;
use laravel::db;
use laravel::mail;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use shop::{Business, shop, with};

#[path = "support/act_page.rs"]
mod act_page;
#[path = "support/evening.rs"]
mod evening;
#[path = "support/shop.rs"]
mod shop;
#[path = "support/undo.rs"]
mod undo;

const GCASH: &str = "10120";
const NO_DRAWER: &str = r#"{ "drawer": false, "box_at_home": false, "stays_in_drawer": "" }"#;

/// 8:41 pm in Manila.
fn at_closing_time(app: &Application, day: &str) {
    let evening = format!("{day}T20:41:00+08:00");
    app.travel_to(evening.parse::<Timestamp>().expect("a time"));
}

impl Business {
    /// The page of this person. Opening it writes nothing.
    async fn today(&self, user: &User, query: &str) -> laravel::Result<Value> {
        let before = self.everything().await?;
        let page = self.card_page(user, &format!("today{query}")).await?;
        assert_eq!(self.everything().await?, before);
        Ok(page)
    }

    /// Presses Save on the evening as the boxes of the page send it: an empty box is empty text, and a line that nobody
    /// filled is there too.
    async fn close_with_boxes(&self, page: &Value, key: &str, filled: Value) -> laravel::Result<Value> {
        let boxes = json!({
            "shop": page["evening"]["shop"], "day": page["evening"]["day"],
            "drawer_start": "", "drawer_now": "", "i_took": "", "said_total": "", "stays_for_tomorrow": "",
            "paid_out": [{ "what": "", "amount": "", "person": "", "from": "" }],
            "wallet_in": [], "not_paid": [], "old_debts_paid": [], "money_in_no_sale": [],
        });
        self.press("day.close", key, with(boxes, filled), json!({})).await
    }
}

fn wallet(page: &Value) -> &Value {
    let places = page["shops"][0]["places"].as_array().expect("places");
    let wallet = places.iter().find(|place| place["is_wallet"] == true);
    &wallet.expect("a wallet")["id"]
}

fn carinderia_boxes(page: &Value) -> Value {
    json!({
        "drawer_now": "3,270",
        "paid_out": [
            { "what": "Market", "amount": "1,500", "person": "", "from": "" },
            { "what": "Helper", "amount": "500", "person": "", "from": "" },
            { "what": "Ice", "amount": "90", "person": "", "from": "" },
            { "what": "", "amount": "", "person": "", "from": "" },
        ],
        "i_took": "300",
        "wallet_in": [{ "place": wallet(page), "amount": "780" }],
        "not_paid": [{ "person": "Dodong", "amount": "260" }],
        "old_debts_paid": [{ "person": "Tess", "amount": "150", "place": "" }],
        "stays_for_tomorrow": "2,700",
    })
}

#[laravel::test]
async fn jen_closes_with_boxes(app: Application) -> laravel::Result<()> {
    for (slug, stays, entries) in [("carinderia", "2,700", 5), ("carinderia-two", "", 4)] {
        let (jen, _) = Business::carinderia_with_numbers(&app, slug).await?;
        at_closing_time(&app, "2027-01-18");
        let page = jen.today(&jen.owner, "").await?;
        assert_eq!(page["evening"]["day"], "2027-01-18");
        assert_eq!(page["evening"]["state"], "open");
        assert_eq!(page["evening"]["one_invoice"], json!(null));
        let boxes = with(carinderia_boxes(&page), json!({ "stays_for_tomorrow": stays }));

        let before = jen.everything().await?;
        let saved = jen.close_with_boxes(&page, "day-key-1", boxes).await?;
        assert_eq!(saved["answer"], "done", "{saved}");
        let after = jen.everything().await?;
        assert_eq!((after[0] - before[0], after[3] - before[3]), (entries, 1));

        let page = jen.today(&jen.owner, "").await?;
        assert_eq!(page["evening"]["state"], "saved");
        assert_eq!(page["evening"]["one_invoice"], "3850");
        let day = jen.day(&page).await;
        assert_eq!(day["numbers"]["sold"], "3850");
        assert_eq!(day["saved_at"], "2027-01-18T12:41:00Z");
        assert_eq!(day["receipt_id"], saved["receipt"]["id"]);
        assert_eq!(page["evening"]["receipt_id"], saved["receipt"]["id"]);
        let (left, to_box) = if stays.is_empty() {
            ("3270", "0")
        } else {
            ("2700", "570")
        };
        assert_eq!(day["numbers"]["stays_for_tomorrow"], left);
        assert_eq!(day["numbers"]["to_box"], to_box);
    }
    Ok(())
}

impl Business {
    /// What the saved day on the page asks the door.
    async fn day(&self, page: &Value) -> Value {
        let look = json!({
            "action": "day.show", "version": 1, "repeat_key": "card-of-a-day", "save": false,
            "blanks": { "shop": page["evening"]["shop"], "day": page["evening"]["day"] },
        });
        let day = self.knock(&self.owner, look).await.json();
        assert_eq!(day["answer"], "shown", "{day}");
        day
    }
}

#[laravel::test]
async fn nothing_is_saved_without_a_press(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let before = jen.everything().await?;
    let look = json!({
        "action": "day.close", "version": 1, "repeat_key": "day-key-1", "save": false,
        "blanks": jen.evening_of_the_carinderia(shop_id).await?,
    });
    let card = jen.knock(&jen.owner, look).await.json();
    assert_eq!((&card["answer"], &card["sold"]), (&json!("ready"), &json!("3850")));
    assert_eq!(jen.everything().await?, before);
    let page = jen.today(&jen.owner, "?day=2027-01-18").await?;
    assert_eq!(page["evening"]["state"], "open");
    jen.assert_the_evenings_fit().await
}

#[laravel::test]
async fn two_presses_on_save_make_one_day(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    let save = jen.seen("day.close", "day-key-1", evening.clone()).await;
    let first = jen.knock(&jen.owner, save.clone()).await.json();
    assert_eq!(first["answer"], "done", "{first}");
    let saved = jen.everything().await?;
    let second = jen.knock(&jen.owner, save).await.json();
    assert_eq!(second["answer"], "already_done", "{second}");
    assert_eq!(second["receipt"]["id"], first["receipt"]["id"]);
    // A card of another tab has another key, and gets the saved day.
    let other_tab = jen.press("day.close", "day-key-2", evening, json!({})).await?;
    assert_eq!(other_tab["answer"], "refused", "{other_tab}");
    assert_eq!(other_tab["receipt"]["id"], first["receipt"]["id"]);
    assert_eq!(jen.everything().await?, saved);
    jen.assert_the_evenings_fit().await
}

#[laravel::test]
async fn the_carwash_closes_with_boxes(app: Application) -> laravel::Result<()> {
    let (luz, shop_id) = Business::before_the_start(&app, "carwash", "The Carwash", json!({})).await?;
    let start = luz.start_of_the_carwash(shop_id).await?;
    luz.done("start.numbers", "start-key-1", start, json!({})).await?;
    at_closing_time(&app, "2027-01-18");
    let page = luz.today(&luz.owner, "").await?;
    let boxes = json!({
        "drawer_now": "2,250",
        "paid_out": [{ "what": "Washers", "amount": "1,200" }, { "what": "Soap", "amount": "250" }],
        "i_took": "500",
        "wallet_in": [{ "place": wallet(&page), "amount": "950" }],
        "not_paid": [{ "person": "Ben", "amount": "200" }],
        "old_debts_paid": [{ "person": "Mila", "amount": "150", "place": "" }],
        "stays_for_tomorrow": "1,000",
    });
    let saved = luz.close_with_boxes(&page, "day-key-1", boxes).await?;
    assert_eq!(saved["answer"], "done", "{saved}");
    let day = luz.day(&luz.today(&luz.owner, "").await?).await;
    assert_eq!(day["numbers"]["sold"], "4200");
    assert_eq!(day["numbers"]["wallet_in"][0]["amount"], "950");
    assert_eq!(day["numbers"]["not_paid"][0]["amount"], "200");

    let id = luz.id;
    let cash: Option<String> = db::query!(
        "SELECT trim_scale(m.amount)::text FROM money_lines m JOIN shops s ON s.drawer_place_id = m.place_id
         WHERE m.workspace_id = {id} AND m.why = 'sale' AND m.state = 'counted'"
    )
    .scalar()
    .await?;
    assert_eq!(cash.as_deref(), Some("3050"));
    Ok(())
}

#[laravel::test]
async fn software_has_no_drawer_boxes(app: Application) -> laravel::Result<()> {
    let no_drawer = serde_json::from_str(NO_DRAWER)?;
    let (keeper, shop_id) = Business::before_the_start(&app, "software", "The Software", no_drawer).await?;
    let start = json!({
        "shop": shop_id, "first_day": "2027-01-18",
        "places": keeper.places(&[("10120", "0"), ("10200", "29,400")]).await?,
    });
    keeper.done("start.numbers", "start-key-1", start, json!({})).await?;
    at_closing_time(&app, "2027-01-18");
    let page = keeper.today(&keeper.owner, "").await?;
    let offered = &page["shops"][0];
    assert_eq!(
        (&offered["has_drawer"], &offered["has_box"]),
        (&json!(false), &json!(false))
    );
    assert_eq!(offered["drawer_id"], json!(null));

    let wallet_in = json!({ "wallet_in": [{ "place": wallet(&page), "amount": "5,000" }] });
    let counted = with(wallet_in.clone(), json!({ "drawer_now": "100" }));
    let refused = keeper.close_with_boxes(&page, "day-key-1", counted).await?;
    assert_eq!(refused["blanks"][0]["name"], "drawer_now", "{refused}");
    let saved = keeper.close_with_boxes(&page, "day-key-1", wallet_in).await?;
    assert_eq!(saved["answer"], "done", "{saved}");
    let day = keeper.day(&keeper.today(&keeper.owner, "").await?).await;
    assert_eq!(day["numbers"]["sold"], "5000");
    assert_eq!(day["numbers"]["stays_for_tomorrow"], json!(null));
    Ok(())
}

/// Every text and number in the page data, without the commas and zeros of an amount.
fn leaves(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items.iter().flat_map(leaves).collect(),
        Value::Object(fields) => fields.values().flat_map(leaves).collect(),
        Value::String(text) => vec![text.replace(',', "").replace(".00", "")],
        Value::Number(number) => vec![number.to_string()],
        Value::Null | Value::Bool(_) => Vec::new(),
    }
}

#[laravel::test]
async fn the_page_does_not_show_what_should_be_in_the_drawer(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    // The drawer began with 2,700, and after the ice it should hold 2,610.
    let ice = jen.ice(shop_id).await?;
    assert_eq!(jen.act("cost.save", "ice-key-1", ice).await["answer"], "done");
    at_closing_time(&app, "2027-01-18");
    let page = jen.today(&jen.owner, "").await?;
    let asked = app
        .get("/w/carinderia/today")
        .acting_as(&jen.owner)
        .header("X-Books-Person", jen.owner.id.to_string())
        .header("Accept", "application/json")
        .await
        .json();
    for given in [&page, &asked] {
        assert_eq!(given["evening"]["state"], "open");
        let leaves = leaves(given);
        for number in ["2700", "2610"] {
            assert!(!leaves.iter().any(|leaf| leaf == number), "{number} in {given}");
        }
    }
    // The door does not say it either, before the count.
    let uncounted = jen
        .close_with_boxes(&page, "day-key-1", json!({ "i_took": "300" }))
        .await?;
    assert_eq!(
        uncounted["blanks"],
        json!([{ "name": "drawer_now", "why": "Count the drawer." }])
    );
    Ok(())
}

#[laravel::test]
async fn a_viewer_can_look_and_has_no_save(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    let rest = json!({ "shop": shop_id, "day": "2027-01-18", "how_often": "once" });
    let before = jen.everything().await?;
    for (role, may_close, may_close_each_week) in [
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
        let page = jen.today(&user, "?day=2027-01-18").await?;
        assert_eq!(page["evening"]["state"], "open", "{role}");
        assert_eq!(page["canClose"], may_close, "{role}");
        assert_eq!(page["canSetUpShops"], may_close_each_week, "{role}");
        let every_week = with(rest.clone(), json!({ "how_often": "every_week" }));
        for (action, blanks, may) in [
            ("day.close", &evening, may_close),
            ("day.rest", &rest, may_close),
            ("day.rest", &every_week, may_close_each_week),
        ] {
            let look = json!({
                "action": action, "version": 1, "repeat_key": "a-look-1", "save": false, "blanks": blanks,
            });
            jen.knock(&user, look).await.assert_status(if may { 200 } else { 403 });
        }
    }
    assert_eq!(jen.everything().await?, before);

    jen.done("day.close", "day-key-1", evening, json!({})).await?;
    let viewer: User = User::query()
        .filter(User::email.eq("viewer@carinderia.example.com"))
        .first_or_fail()
        .await?;
    let page = jen.today(&viewer, "?day=2027-01-18").await?;
    assert_eq!(page["evening"]["state"], "saved");
    assert_eq!(page["evening"]["one_invoice"], "3850");
    Ok(())
}

/// The row of the day is another one each time that it is read, so the door can not show the day in one version.
#[laravel::test]
async fn a_day_that_the_door_does_not_show_is_unknown(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let evening = async || -> laravel::Result<Value> {
        let page = app
            .get("/w/carinderia/today?day=2027-01-18")
            .acting_as(&jen.owner)
            .header("X-Books-Person", jen.owner.id.to_string())
            .header("Accept", "application/json")
            .await;
        page.assert_status(200);
        Ok(page.json()["evening"].clone())
    };
    let boxes = jen.evening_of_the_carinderia(shop_id).await?;
    let receipt = jen.done("day.close", "day-key-1", boxes, json!({})).await?;
    let saved = evening().await?;
    assert_eq!(
        (&saved["state"], &saved["receipt_id"]),
        (&json!("saved"), &json!(receipt))
    );
    assert_eq!(saved.get("why"), None);

    db::query!("ALTER TABLE shop_days RENAME TO shop_days_away")
        .statement()
        .await?;
    db::query!(
        "CREATE VIEW shop_days AS
         SELECT id, workspace_id, shop_id, day, state, start_amount, counted_amount, should_be, said_total, gap,
                gap_answer, stays_for_tomorrow, sure, saved_by, saved_at, rev, created_at, clock_timestamp() AS updated_at
         FROM shop_days_away"
    )
    .statement()
    .await?;
    assert_eq!(
        evening().await?,
        json!({
            "shop": shop_id, "day": "2027-01-18", "state": "unknown",
            "why": "Someone is changing this day. Load it again.",
            "one_invoice": null, "receipt_id": null, "shop_today": saved["shop_today"],
        })
    );

    db::query!("DROP VIEW shop_days").statement().await?;
    db::query!("ALTER TABLE shop_days_away RENAME TO shop_days")
        .statement()
        .await?;
    assert_eq!(evening().await?, saved);
    Ok(())
}

/// Where the app opens for a person, and where an invitation leads.
#[laravel::test]
async fn home_stays_as_it_is_without_a_shop(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let jen = Business::without_vat(&app, "carinderia").await?;
    let opens = async |email: &str, home: &str, invited_to: &str| -> laravel::Result<()> {
        app.get("/home").acting_as(&jen.owner).await.assert_redirect_to(home);
        let person = shop::person(email).await?;
        app.post("/w/carinderia/invitations")
            .acting_as(&jen.owner)
            .json(json!({ "email": email, "role": "viewer" }))
            .await
            .assert_status(201);
        let sent = mail.sent::<WorkspaceInvitationMailable>();
        let token = sent.last().expect("an invitation").mailable().token.clone();
        app.post(format!("/invitations/{token}/accept"))
            .acting_as(&person)
            .header("X-Inertia", "true")
            .header("X-Requested-With", "XMLHttpRequest")
            .await
            .assert_redirect_to(invited_to);
        Ok(())
    };
    opens("one@example.com", "/w/carinderia", "/w/carinderia/transactions").await?;
    let shop_id = jen.save_shop("shop-key-1", shop("The Carinderia")).await;
    opens("two@example.com", "/w/carinderia/today", "/w/carinderia/today").await?;
    let has_shop = async || -> laravel::Result<Value> {
        let page = jen.card_page(&jen.owner, "today").await?;
        Ok(page["workspaces"][0]["has_shop"].clone())
    };
    assert_eq!(has_shop().await?, true);
    db::query!("UPDATE shops SET closed_on = '2027-01-19' WHERE id = {shop_id}")
        .update()
        .await?;
    opens("three@example.com", "/w/carinderia", "/w/carinderia/transactions").await?;
    assert_eq!(has_shop().await?, false);
    Ok(())
}

#[laravel::test]
async fn the_invoice_line_is_for_the_country_and_the_currency_of_its_rule(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    jen.done("day.close", "day-key-1", evening, json!({})).await?;
    let id = jen.id;
    for (country, currency, one_invoice) in [
        (Some("PH"), "PHP", json!("3850")),
        (Some("PH"), "USD", json!(null)),
        (Some("SG"), "PHP", json!(null)),
        (None, "PHP", json!(null)),
    ] {
        db::query!("UPDATE workspaces SET country_code = {country}, functional_currency = {currency} WHERE id = {id}")
            .update()
            .await?;
        let page = jen.today(&jen.owner, "?day=2027-01-18").await?;
        assert_eq!(page["evening"]["one_invoice"], one_invoice, "{country:?} {currency}");
    }
    Ok(())
}

#[laravel::test]
async fn the_address_names_the_shop_and_the_day(app: Application) -> laravel::Result<()> {
    let (jen, carinderia) = Business::with_shop(&app, "carinderia").await?;
    let evening =
        async |query: &str| -> laravel::Result<Value> { Ok(jen.today(&jen.owner, query).await?["evening"].clone()) };
    let on = |shop: Uuid, day: &str, state: &str| json!({ "shop": shop, "day": day, "state": state, "one_invoice": null, "receipt_id": null, "shop_today": "2027-01-20" });
    assert_eq!(evening("").await?, on(carinderia, "2027-01-20", "open"));
    assert_eq!(evening("?day=2027-01-18").await?, on(carinderia, "2027-01-18", "open"));
    // A Sunday, on which the shop is closed.
    assert_eq!(evening("?day=2027-01-17").await?, on(carinderia, "2027-01-17", "rest"));

    let night_food = jen.save_shop("shop-key-2", shop("Night Food")).await;
    assert_eq!(evening("").await?, json!(null));
    assert_eq!(
        evening(&format!("?shop={night_food}")).await?,
        on(night_food, "2027-01-20", "open")
    );
    let rest = json!({ "shop": night_food, "day": "2027-01-20", "how_often": "once" });
    jen.done("day.rest", "rest-key-1", rest, json!({})).await?;
    assert_eq!(evening(&format!("?shop={night_food}")).await?["state"], "rest");

    let (_, of_luz) = Business::with_shop(&app, "carwash").await?;
    db::query!("UPDATE shops SET closed_on = '2027-01-20' WHERE id = {night_food}")
        .update()
        .await?;
    for no_shop in [of_luz, night_food] {
        assert_eq!(evening(&format!("?shop={no_shop}")).await?, json!(null));
    }
    Ok(())
}

/// What the door does not take is answered as an unknown shop: the page without an evening.
#[laravel::test]
async fn an_address_that_the_door_does_not_take_has_no_evening(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    at_closing_time(&app, "2027-01-20");
    for query in [
        "day=-000001-01-01",
        "day=0000-01-01",
        "day=9999-12-31",
        "day=1999-12-31",
        "day=2027-01-17",
        "day=2027-01-21",
        "day=2077-01-18",
        "day=2027-02-30",
        "day=yesterday",
        "day=2027-01-18%00x",
        "shop=00000000-0000-4000-8000-000000000000",
        "shop=the-carinderia",
        "shop=%27",
    ] {
        for json in [false, true] {
            let mut page = app.get(format!("/w/carinderia/today?{query}")).acting_as(&jen.owner);
            page = if json {
                page.header("X-Books-Person", jen.owner.id.to_string())
                    .header("Accept", "application/json")
            } else {
                page.header("X-Inertia", "true")
            };
            let page = page.await;
            page.assert_status(200);
            let page = page.json();
            let given = if json { &page } else { &page["props"] };
            assert_eq!(given["evening"], json!(null), "{query}");
            assert_eq!(names(&given["shops"]), ["The Carinderia"], "{query}");
        }
        // The next request has its evening.
        for (query, day) in [
            ("".to_string(), "2027-01-20"),
            ("?shop=&day=".to_string(), "2027-01-20"),
            (format!("?shop={shop_id}&day=2027-01-18"), "2027-01-18"),
        ] {
            assert_eq!(jen.today(&jen.owner, &query).await?["evening"]["day"], day, "{query}");
        }
    }
    Ok(())
}

/// The page of a day asks for that day, also when the shop has another one by now.
#[laravel::test]
async fn a_day_saved_after_midnight_keeps_its_invoice_line(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    app.travel_to("2027-01-19T04:05:00+08:00".parse::<Timestamp>()?);
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    let receipt = jen.done("day.close", "day-key-1", evening, json!({})).await?;
    let page = jen
        .today(&jen.owner, &format!("?shop={shop_id}&day=2027-01-18"))
        .await?;
    assert_eq!(
        page["evening"],
        json!({
            "shop": shop_id, "day": "2027-01-18", "state": "saved", "one_invoice": "3850", "receipt_id": receipt,
            "shop_today": "2027-01-19",
        })
    );
    Ok(())
}

/// Two people can have one name, and then a line names one of them by its ID.
#[laravel::test]
async fn a_line_names_one_of_two_people_with_one_name(app: Application) -> laravel::Result<()> {
    let (jen, _) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    at_closing_time(&app, "2027-01-18");
    let (workspace, other) = (jen.id, str::uuid());
    db::query!(
        "INSERT INTO parties (id, workspace_id, name, party_type, phone, created_at)
         VALUES ({other}, {workspace}, 'TESS', 'customer', '0917 555 0101', '2027-01-02T09:00:00+08:00')"
    )
    .insert()
    .await?;
    let page = jen.today(&jen.owner, "").await?;
    let people = page["people"].as_array().expect("people");
    for person in people {
        let is_tess = person["name"].as_str().expect("a name").to_lowercase() == "tess";
        assert_eq!(person.get("namesake").is_some(), is_tess, "{person}");
    }
    let chosen = people.iter().find(|person| person["id"] == json!(other));
    assert_eq!(
        chosen.expect("the other Tess")["namesake"],
        json!({ "kind": "customer", "contact": "0917 555 0101", "added_on": "2027-01-02" })
    );

    let with_debt_of = |person: Value| {
        let debts = json!({ "not_paid": [{ "person": person, "amount": "260" }], "old_debts_paid": [] });
        with(carinderia_boxes(&page), debts)
    };
    let refused = jen
        .close_with_boxes(&page, "day-key-1", with_debt_of(json!("Tess")))
        .await?;
    assert_eq!(refused["answer"], "refused", "{refused}");
    let saved = jen
        .close_with_boxes(&page, "day-key-2", with_debt_of(json!(other)))
        .await?;
    assert_eq!(saved["answer"], "done", "{saved}");
    Ok(())
}

/// After midnight and before the day of the shop ends, the evening of the day before is still open.
#[laravel::test]
async fn the_evening_has_the_day_of_its_shop(app: Application) -> laravel::Result<()> {
    let (jen, _) = Business::with_shop(&app, "carinderia").await?;
    for (time, day) in [
        ("2027-01-19T01:30:00+08:00", "2027-01-18"),
        ("2027-01-19T04:00:00+08:00", "2027-01-19"),
    ] {
        app.travel_to(time.parse::<Timestamp>()?);
        for query in ["", "?day=2027-01-17"] {
            let evening = jen.today(&jen.owner, query).await?["evening"].clone();
            assert_eq!(evening["shop_today"], day, "{time}");
        }
        assert_eq!(jen.today(&jen.owner, "").await?["evening"]["day"], day, "{time}");
    }
    Ok(())
}

#[laravel::test]
async fn a_closing_takes_a_number_for_exactly_the_places_that_the_page_offers(app: Application) -> laravel::Result<()> {
    let (jen, _) = Business::with_shop(&app, "carinderia").await?;
    let no_drawer = with(shop("Party Trays"), serde_json::from_str(NO_DRAWER)?);
    jen.save_shop("shop-key-2", no_drawer).await;
    jen.place_of_kind("credit_card", "Card").await?;
    let page = jen.today(&jen.owner, "").await?;
    assert_eq!(names(&page["shops"]), ["Party Trays", "The Carinderia"]);
    let places: Vec<Uuid> = db::query!("SELECT id FROM financial_accounts ORDER BY id")
        .select_as()
        .await?;
    let gcash = json!(jen.place(GCASH).await?);
    for shop in page["shops"].as_array().expect("shops") {
        let has_drawer = shop["has_drawer"] == true;
        assert_eq!(has_drawer, shop["name"] == "The Carinderia");
        for id in &places {
            let look = json!({
                "action": "day.close", "version": 1, "repeat_key": "a-look-1", "save": false,
                "blanks": {
                    "shop": shop["id"], "day": "2027-01-20",
                    "drawer_start": if has_drawer { "100" } else { "" },
                    "drawer_now": if has_drawer { "100" } else { "" },
                    "wallet_in": [{ "place": id, "amount": "12.34" }],
                },
            });
            let answer = jen.knock(&jen.owner, look).await.json();
            let offered = shop["places"].as_array().expect("places");
            let place = offered.iter().find(|place| place["id"] == json!(id));
            let takes_money = place.is_some_and(|place| place["takes_money"] == true);
            assert_eq!(takes_money, answer["answer"] == "ready", "{place:?} {answer}");
            let is_wallet = place.is_some_and(|place| place["is_wallet"] == true);
            assert_eq!(is_wallet, json!(id) == gcash);
        }
    }
    Ok(())
}
