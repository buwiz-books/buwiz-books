//! A shop with its places of money and its accounts.

use laravel::db;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use shop::{Business, shop, with};

#[path = "support/shop.rs"]
mod shop;
#[path = "support/undo.rs"]
mod undo;

/// Places of money: name, kind, account number, account name, account subtype, and whether it belongs to a shop.
type Place = (String, String, String, String, Option<String>, bool);

async fn places(business: &Business) -> laravel::Result<Vec<Place>> {
    let id = business.id;
    db::query!(
        "SELECT p.name, p.account_kind, a.account_number, a.name, a.subtype, p.shop_id IS NOT NULL
         FROM financial_accounts p JOIN accounts a ON a.id = p.account_id
         WHERE p.workspace_id = {id}
         ORDER BY a.account_number"
    )
    .select_as()
    .await
}

fn place(name: &str, kind: &str, number: &str, account: &str, subtype: &str, of_shop: bool) -> Place {
    (
        name.into(),
        kind.into(),
        number.into(),
        account.into(),
        Some(subtype.into()),
        of_shop,
    )
}

#[laravel::test]
async fn a_new_shop_gets_places_and_accounts(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let [_, _, accounts, _, _] = jen.setup().await?;
    let shop_id = jen.save_shop("shop-key-1", shop("The Carinderia")).await;

    assert_eq!(
        places(&jen).await?,
        [
            place("Cash on Hand", "cash", "10100", "Cash on Hand", "cash", true),
            place("Box at Home", "cash", "10110", "Box at Home", "cash", false),
            place("GCash", "ewallet", "10120", "GCash", "e_wallet", false),
            place("Cash in Bank", "bank", "10200", "Cash in Bank", "bank", false),
        ]
    );
    // Box at Home, GCash, Helpers' Pay, and Drawer Short or Over. Customer Deposits comes when it is first needed.
    assert_eq!(jen.setup().await?, [1, 4, accounts + 4, 1, 1]);
    let id = jen.id;
    let made: Vec<(String, String, String, Option<String>)> = db::query!(
        "SELECT m.source_key, a.name, a.account_type, a.subtype
         FROM category_mappings m JOIN accounts a ON a.id = m.account_id
         WHERE m.workspace_id = {id} AND m.source_key IN ('helpers_pay', 'drawer_gap', 'customer_deposits')
         ORDER BY m.source_key"
    )
    .select_as()
    .await?;
    let row = |key: &str, name: &str, kind: &str, subtype: &str| {
        (
            key.to_string(),
            name.to_string(),
            kind.to_string(),
            Some(subtype.to_string()),
        )
    };
    assert_eq!(
        made,
        [
            row("drawer_gap", "Drawer Short or Over", "other_expense", "cash_over_short"),
            row("helpers_pay", "Helpers' Pay", "expense", "payroll_expenses"),
        ]
    );
    let saved: Option<(String, String, String, String, bool)> = db::query!(
        "SELECT s.open_days, s.closes_at::text, s.stays_in_drawer::text, d.name,
                s.drawer_place_id IS NOT NULL AND s.box_place_id IS NOT NULL
         FROM shops s JOIN dimensions d ON d.id = s.dimension_id AND d.dimension_type = 'location'
         WHERE s.id = {shop_id}"
    )
    .select_one_as()
    .await?;
    let saved = saved.expect("the shop");
    assert_eq!((saved.0.as_str(), saved.1.as_str()), ("123456", "20:30:00"));
    assert_eq!(
        (saved.2.as_str(), saved.3.as_str()),
        ("2700.00000000", "The Carinderia")
    );
    assert!(saved.4);
    Ok(())
}

#[laravel::test]
async fn a_shop_without_a_drawer_has_no_place_for_it(app: Application) -> laravel::Result<()> {
    let keeper = Business::without_vat(&app, "software").await?;
    let blanks = with(
        shop("The Software"),
        json!({ "drawer": false, "box_at_home": false, "stays_in_drawer": "" }),
    );
    let shop_id = keeper.save_shop("shop-key-1", blanks).await;
    let drawer: Option<Option<Uuid>> = db::query!("SELECT drawer_place_id FROM shops WHERE id = {shop_id}")
        .scalar()
        .await?;
    assert_eq!(drawer.flatten(), None);
    let names: Vec<String> = places(&keeper).await?.into_iter().map(|place| place.0).collect();
    assert_eq!(names, ["GCash", "Cash in Bank"]);
    Ok(())
}

#[laravel::test]
async fn saving_the_shop_twice_makes_no_second_account(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let shop_id = jen.save_shop("shop-key-1", shop("The Carinderia")).await;
    let [shops, places, accounts, locations, receipts] = jen.setup().await?;

    let again = jen.act("shop.save", "shop-key-1", shop("The Carinderia")).await;
    assert_eq!(again["answer"], "already_done", "{again}");
    let same_name = jen.act("shop.save", "shop-key-2", shop("the carinderia")).await;
    assert_eq!(same_name["answer"], "refused", "{same_name}");
    assert_eq!(jen.setup().await?, [shops, places, accounts, locations, receipts]);

    let changed = with(
        shop("Jen's Carinderia"),
        json!({ "shop": shop_id, "closes_at": "21:00" }),
    );
    assert_eq!(jen.save_shop("shop-key-3", changed).await, shop_id);
    assert_eq!(jen.setup().await?, [shops, places, accounts, locations, receipts + 1]);
    let before: Option<Value> = db::query!("SELECT before FROM action_receipts WHERE repeat_key = 'shop-key-3'")
        .scalar()
        .await?;
    let before = before.expect("the shop as it was");
    assert_eq!(before["name"], "The Carinderia");
    let location: Option<String> =
        db::query!("SELECT d.name FROM dimensions d JOIN shops s ON s.dimension_id = d.id WHERE s.id = {shop_id}")
            .scalar()
            .await?;
    assert_eq!(location.as_deref(), Some("Jen's Carinderia"));

    // A drawer that the shop gave up is there again when it comes back.
    let no_drawer = with(
        shop("Jen's Carinderia"),
        json!({ "shop": shop_id, "drawer": false, "stays_in_drawer": "" }),
    );
    jen.save_shop("shop-key-4", no_drawer).await;
    jen.save_shop("shop-key-5", with(shop("Jen's Carinderia"), json!({ "shop": shop_id })))
        .await;
    assert_eq!(jen.setup().await?, [shops, places, accounts, locations, receipts + 3]);
    Ok(())
}

#[laravel::test]
async fn only_the_owner_sets_up_a_shop(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let before = jen.setup().await?;
    let body = jen.seen("shop.save", "shop-key-1", shop("The Carinderia")).await;
    for role in ["admin", "accountant", "bookkeeper", "viewer"] {
        let user = jen.member(role).await?;
        jen.knock(&user, body.clone()).await.assert_status(403);
    }
    assert_eq!(jen.setup().await?, before);
    jen.knock(&jen.owner, body).await.assert_status(200);
    assert_eq!(jen.setup().await?[0], 1);
    Ok(())
}

#[laravel::test]
async fn a_wash_goes_to_sales_not_professional_fees(app: Application) -> laravel::Result<()> {
    let luz = Business::without_vat(&app, "carwash").await?;
    let shop_id = luz.save_shop("shop-key-1", shop("The Carwash")).await;
    let income: Option<String> = db::query!(
        "SELECT a.account_number FROM shops s JOIN accounts a ON a.id = s.income_account_id WHERE s.id = {shop_id}"
    )
    .scalar()
    .await?;
    assert_eq!(income.as_deref(), Some("40100"));
    Ok(())
}

#[laravel::test]
async fn a_second_shop_gets_its_own_drawer(app: Application) -> laravel::Result<()> {
    let luz = Business::without_vat(&app, "carwash").await?;
    luz.save_shop("shop-key-1", shop("The Carwash")).await;
    let [_, places_before, accounts, _, _] = luz.setup().await?;
    luz.save_shop("shop-key-2", shop("Night Wash")).await;
    assert_eq!(luz.setup().await?, [2, places_before + 1, accounts + 1, 2, 2]);

    let places = places(&luz).await?;
    let drawers: Vec<_> = places.iter().filter(|place| place.5).cloned().collect();
    assert_eq!(
        drawers,
        [
            place("Cash on Hand", "cash", "10100", "Cash on Hand", "cash", true),
            place("Drawer Night Wash", "cash", "10101", "Drawer Night Wash", "cash", true),
        ]
    );
    assert_eq!(places.iter().filter(|place| place.1 == "bank").count(), 1);
    Ok(())
}

#[laravel::test]
async fn a_vat_business_is_told_to_wait(app: Application) -> laravel::Result<()> {
    let luz = Business::open(&app, "carwash", "philippines_smb").await?;
    let before = luz.setup().await?;
    let answer = luz.act("shop.save", "shop-key-1", shop("The Carwash")).await;
    assert_eq!(answer["answer"], "refused", "{answer}");
    let why = answer["why"].as_str().unwrap();
    assert!(why.contains("VAT") && why.contains("Please wait"), "{why}");
    assert_eq!(luz.setup().await?, before);

    // Only the label counts, not the country and not the list of accounts.
    let id = luz.id;
    db::query!(
        "UPDATE accounts SET vat_classification = 'non_vat' WHERE workspace_id = {id} AND account_number = '40100'"
    )
    .update()
    .await?;
    luz.save_shop("shop-key-1", shop("The Carwash")).await;
    Ok(())
}

#[laravel::test]
async fn a_wrong_blank_or_a_closed_place_saves_nothing(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let before = jen.setup().await?;
    for (blank, value) in [
        ("closes_at", json!("25:00")),
        ("closes_at", json!("8:30")),
        ("open_days", json!("21")),
        ("open_days", json!("11")),
        ("open_days", json!("8")),
        ("colour", json!("mango")),
        ("drawer", Value::Null),
    ] {
        let answer = jen
            .act(
                "shop.save",
                "shop-key-1",
                with(shop("The Carinderia"), json!({ blank: value })),
            )
            .await;
        assert_eq!(answer["answer"], "needs_blank", "{answer}");
        assert_eq!(answer["blanks"][0]["name"], blank, "{answer}");
    }
    let keeps_without_a_drawer = with(shop("The Carinderia"), json!({ "drawer": false }));
    let answer = jen.act("shop.save", "shop-key-1", keeps_without_a_drawer).await;
    assert_eq!(answer["blanks"][0]["name"], "stays_in_drawer", "{answer}");

    let stranger = shop::person("stranger@example.com").await?;
    let who_closes = with(shop("The Carinderia"), json!({ "who_closes": stranger.id.to_string() }));
    let answer = jen.act("shop.save", "shop-key-1", who_closes).await;
    assert_eq!(answer["answer"], "refused", "{answer}");
    assert_eq!(jen.setup().await?, before);

    let shop_id = jen.save_shop("shop-key-1", shop("The Carinderia")).await;
    let id = jen.id;
    db::query!("UPDATE financial_accounts SET is_active = false WHERE workspace_id = {id} AND name = 'GCash'")
        .update()
        .await?;
    let before = jen.setup().await?;
    let answer = jen
        .act(
            "shop.save",
            "shop-key-2",
            with(shop("The Carinderia"), json!({ "shop": shop_id })),
        )
        .await;
    assert_eq!(answer["answer"], "refused", "{answer}");
    assert_eq!(jen.setup().await?, before);
    Ok(())
}

#[laravel::test]
async fn the_app_login_can_not_delete_a_row(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    jen.save_shop("shop-key-1", shop("The Carinderia")).await;
    for table in ["shops", "costs", "money_lines"] {
        let may: Option<bool> = db::query!("SELECT has_table_privilege('app_runtime', {table}, 'DELETE')")
            .scalar()
            .await?;
        assert_eq!(may, Some(false), "{table}");
    }
    Ok(())
}

/// Points a role at the account with this number.
async fn point(business: &Business, role: &str, number: &str) -> laravel::Result<()> {
    let id = business.id;
    db::query!(
        "INSERT INTO category_mappings (id, workspace_id, mapping_type, source_key, account_id)
         SELECT gen_random_uuid(), {id}, 'core', {role}, a.id
         FROM accounts a WHERE a.workspace_id = {id} AND a.account_number = {number}
         ON CONFLICT (workspace_id, mapping_type, source_key) DO UPDATE SET account_id = EXCLUDED.account_id"
    )
    .insert()
    .await?;
    Ok(())
}

/// Looks and saves, and expects the same refusal both times and no new row.
async fn assert_refused(business: &Business, blanks: Value, why: &str) -> laravel::Result<()> {
    let before = business.setup().await?;
    let answer = business.act("shop.save", "refused-key", blanks).await;
    assert_eq!(answer["answer"], "refused", "{answer}");
    assert_eq!(answer["why"], why, "{answer}");
    assert_eq!(business.setup().await?, before);
    Ok(())
}

#[laravel::test]
async fn a_save_from_an_older_card_is_asked(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let shop_id = jen.save_shop("shop-key-1", shop("The Carinderia")).await;
    let partner = jen.member("owner").await?;

    let new_name = with(shop("Jen's Carinderia"), json!({ "shop": shop_id }));
    let older = jen.seen("shop.save", "shop-key-2", new_name).await;
    let closes_later = with(shop("The Carinderia"), json!({ "shop": shop_id, "closes_at": "21:00" }));
    jen.save_shop("shop-key-3", closes_later).await;
    let before = jen.setup().await?;

    let answer = jen.knock(&partner, older).await.json();
    assert_eq!(answer["answer"], "question", "{answer}");
    assert_eq!(answer["shop_now"]["closes_at"], "21:00:00", "{answer}");
    assert_eq!(jen.setup().await?, before);
    let saved: Option<(String, String)> = db::query!("SELECT name, closes_at::text FROM shops WHERE id = {shop_id}")
        .select_one_as()
        .await?;
    assert_eq!(saved, Some(("The Carinderia".into(), "21:00:00".into())));
    Ok(())
}

#[laravel::test]
async fn two_roles_on_one_account_are_refused(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    point(&jen, "default_bank", "10100").await?;
    assert_refused(
        &jen,
        shop("The Carinderia"),
        "The account '10100 Cash on Hand' is for both the drawer and the bank. Give each its own account first.",
    )
    .await?;

    point(&jen, "default_bank", "10200").await?;
    point(&jen, "gcash", "10200").await?;
    assert_refused(
        &jen,
        shop("The Carinderia"),
        "The account '10200 Cash in Bank' is for both the bank and GCash. Give each its own account first.",
    )
    .await
}

#[laravel::test]
async fn a_shared_place_is_never_the_drawer_of_a_shop(app: Application) -> laravel::Result<()> {
    let luz = Business::without_vat(&app, "carwash").await?;
    luz.save_shop("shop-key-1", shop("The Carwash")).await;
    let night_wash = luz.save_shop("shop-key-2", shop("Night Wash")).await;
    point(&luz, "box_at_home", "10101").await?;
    assert_refused(
        &luz,
        shop("Party Wash"),
        "The account '10101 Drawer Night Wash' is for both the drawer of a shop and the box at home. Give each its own account first.",
    )
    .await?;
    assert_refused(
        &luz,
        with(shop("Night Wash"), json!({ "shop": night_wash })),
        "The account '10101 Drawer Night Wash' is for both the drawer and the box at home. Give each its own account first.",
    )
    .await
}

#[laravel::test]
async fn the_income_account_of_an_open_shop_stays_active(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let shop_id = jen.save_shop("shop-key-1", shop("The Carinderia")).await;
    let account_id: Option<Uuid> = db::query!("SELECT income_account_id FROM shops WHERE id = {shop_id}")
        .scalar()
        .await?;
    let account_id = account_id.expect("an income account");
    // Only the shop holds the account now.
    db::query!("DELETE FROM category_mappings WHERE account_id = {account_id}")
        .delete()
        .await?;
    db::query!("UPDATE accounts SET is_system = false WHERE id = {account_id}")
        .update()
        .await?;
    let deactivate = async || {
        jen.app
            .put(format!("/w/{}/accounts/{account_id}/active", jen.slug))
            .acting_as(&jen.owner)
            .json(json!({ "is_active": false }))
            .await
    };

    let refused = deactivate().await;
    refused.assert_status(422);
    assert!(
        refused
            .text()
            .contains("The shop 'The Carinderia' uses this account for its income, so it stays active"),
        "{}",
        refused.text()
    );

    // A closed shop does not hold its account.
    db::query!("UPDATE shops SET closed_on = '2027-01-31' WHERE id = {shop_id}")
        .update()
        .await?;
    let done = deactivate().await;
    assert!(done.status().as_u16() < 400, "{}", done.text());
    let is_active: Option<bool> = db::query!("SELECT is_active FROM accounts WHERE id = {account_id}")
        .scalar()
        .await?;
    assert_eq!(is_active, Some(false));

    db::query!("UPDATE shops SET closed_on = NULL WHERE id = {shop_id}")
        .update()
        .await?;
    let name: Option<String> = db::query!("SELECT account_number || ' ' || name FROM accounts WHERE id = {account_id}")
        .scalar()
        .await?;
    assert_refused(
        &jen,
        with(shop("The Carinderia"), json!({ "shop": shop_id })),
        &format!(
            "The income account '{}' of the shop is not active. Activate it first.",
            name.expect("a name")
        ),
    )
    .await
}

#[laravel::test]
async fn the_shop_keeps_its_answer_about_gcash(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let shop_id = jen.save_shop("shop-key-1", shop("The Carinderia")).await;
    let gcash = json!(jen.place("10120").await?);
    let without = with(shop("The Carinderia"), json!({ "shop": shop_id, "gcash": false }));

    let mut body = jen.seen("shop.save", "shop-key-2", without).await;
    let look = jen
        .knock(&jen.owner, with(body.clone(), json!({ "save": false })))
        .await
        .json();
    assert_eq!(look["answer"], "ready", "{look}");
    assert_eq!(look["shop_now"]["gcash_place_id"], gcash, "{look}");
    body["save"] = json!(true);
    let saved = jen.knock(&jen.owner, body).await.json();
    assert_eq!(saved["answer"], "done", "{saved}");

    let kept: Option<(Option<Uuid>, Value)> = db::query!(
        "SELECT s.gcash_place_id, r.before
         FROM shops s JOIN action_receipts r ON r.workspace_id = s.workspace_id AND r.repeat_key = 'shop-key-2'
         WHERE s.id = {shop_id}"
    )
    .select_one_as()
    .await?;
    let (now, before) = kept.expect("the shop and its receipt");
    assert_eq!(now, None);
    assert_eq!(before["gcash_place_id"], gcash);
    Ok(())
}

#[laravel::test]
async fn a_drawer_takes_the_new_name_of_its_shop(app: Application) -> laravel::Result<()> {
    let luz = Business::without_vat(&app, "carwash").await?;
    luz.save_shop("shop-key-1", shop("The Carwash")).await;
    let shop_id = luz.save_shop("shop-key-2", shop("Night Wash")).await;
    let drawer = async || -> laravel::Result<Place> {
        let mut found = places(&luz).await?;
        found.retain(|place| place.2 == "10101");
        Ok(found.remove(0))
    };
    let named = |name: &str, account: &str| place(name, "cash", "10101", account, "cash", true);

    let renamed = with(shop("Late Wash"), json!({ "shop": shop_id }));
    let body = luz.seen("shop.save", "shop-key-3", renamed.clone()).await;
    let look = luz.knock(&luz.owner, with(body, json!({ "save": false }))).await.json();
    assert_eq!(look["places"][0]["name"], "Drawer Late Wash", "{look}");
    assert_eq!(drawer().await?, named("Drawer Night Wash", "Drawer Night Wash"));
    luz.save_shop("shop-key-3", renamed).await;
    assert_eq!(drawer().await?, named("Drawer Late Wash", "Drawer Late Wash"));

    // Also while the shop has no drawer.
    let without_a_drawer = json!({ "shop": shop_id, "drawer": false, "stays_in_drawer": "" });
    luz.save_shop("shop-key-4", with(shop("Dawn Wash"), without_a_drawer))
        .await;
    assert_eq!(drawer().await?, named("Drawer Dawn Wash", "Drawer Dawn Wash"));

    // What a person named keeps its name.
    let id = luz.id;
    db::query!("UPDATE accounts SET name = 'Tin can' WHERE workspace_id = {id} AND account_number = '10101'")
        .update()
        .await?;
    luz.save_shop("shop-key-5", with(shop("Noon Wash"), json!({ "shop": shop_id })))
        .await;
    assert_eq!(drawer().await?, named("Drawer Noon Wash", "Tin can"));
    db::query!("UPDATE financial_accounts SET name = 'Red box' WHERE shop_id = {shop_id}")
        .update()
        .await?;
    luz.save_shop("shop-key-6", with(shop("Dusk Wash"), json!({ "shop": shop_id })))
        .await;
    assert_eq!(drawer().await?, named("Red box", "Tin can"));
    Ok(())
}

#[laravel::test]
async fn a_shop_is_not_refused_over_a_place_that_it_does_not_use(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let only_a_drawer = with(shop("The Carinderia"), json!({ "box_at_home": false, "gcash": false }));
    let shop_id = jen.save_shop("shop-key-1", only_a_drawer.clone()).await;
    let bank = jen.place("10200").await?;
    let places_before = places(&jen).await?;
    // The box, which this shop does not have, shares the account of the bank.
    point(&jen, "box_at_home", "10200").await?;
    for (key, closes_at, is_active, currency, kind) in [
        ("shop-key-2", "21:00", false, "PHP", "bank"),
        ("shop-key-3", "21:30", true, "USD", "bank"),
        ("shop-key-4", "22:00", true, "PHP", "cash"),
    ] {
        db::query!(
            "UPDATE financial_accounts SET is_active = {is_active}, currency_code = {currency}, account_kind = {kind}
             WHERE id = {bank}"
        )
        .update()
        .await?;
        let later = json!({ "shop": shop_id, "closes_at": closes_at });
        jen.save_shop(key, with(only_a_drawer.clone(), later)).await;
        let saved: Option<String> = db::query!("SELECT to_char(closes_at, 'HH24:MI') FROM shops WHERE id = {shop_id}")
            .scalar()
            .await?;
        assert_eq!(saved.as_deref(), Some(closes_at));
    }
    assert_eq!(places(&jen).await?.len(), places_before.len());
    Ok(())
}

#[laravel::test]
async fn a_shop_asks_nobody_after_its_closer_is_removed(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let (ana, ben) = (jen.member("bookkeeper").await?, jen.member("viewer").await?);
    let asks = |name: &str, user_id: String| with(shop(name), json!({ "who_closes": user_id }));
    let hers = jen
        .save_shop("shop-key-1", asks("The Carinderia", ana.id.to_string()))
        .await;
    let his = jen
        .save_shop("shop-key-2", asks("Night Food", ben.id.to_string()))
        .await;

    let ana_id = ana.id as i64;
    let member: Option<Uuid> = db::query!("SELECT id FROM workspace_members WHERE user_id = {ana_id}")
        .scalar()
        .await?;
    app.delete(format!("/w/carinderia/members/{}", member.expect("a member")))
        .acting_as(&jen.owner)
        .await
        .assert_ok();
    let who_closes = async |shop_id: Uuid| -> laravel::Result<Option<i64>> {
        let row: Option<(Option<i64>,)> = db::query!("SELECT asks_user_id FROM shops WHERE id = {shop_id}")
            .select_one_as()
            .await?;
        Ok(row.expect("the shop").0)
    };
    assert_eq!(who_closes(hers).await?, None);
    assert_eq!(who_closes(his).await?, Some(ben.id as i64));

    let later = json!({ "shop": hers, "closes_at": "21:00" });
    jen.save_shop("shop-key-3", with(shop("The Carinderia"), later)).await;
    assert_eq!(who_closes(hers).await?, None);
    Ok(())
}

/// A place of money that a person makes on the account with this number.
async fn make_place(business: &Business, number: &str, name: &str, kind: &str) -> laravel::Result<Uuid> {
    let (id, workspace_id) = (str::uuid(), business.id);
    db::query!(
        "INSERT INTO financial_accounts (id, workspace_id, account_id, name, account_kind, currency_code)
         SELECT {id}::uuid, {workspace_id}::uuid, a.id, {name}::text, {kind}::text, 'PHP'
         FROM accounts a WHERE a.workspace_id = {workspace_id} AND a.account_number = {number}"
    )
    .insert()
    .await?;
    Ok(id)
}

fn without_places(name: &str) -> Value {
    let none = json!({ "drawer": false, "box_at_home": false, "gcash": false, "stays_in_drawer": "" });
    with(shop(name), none)
}

/// Saves "Night Food" with a drawer, and expects that the look shows a drawer of its own and that the place on Cash on
/// Hand stays without a shop.
async fn assert_gets_its_own_drawer(jen: &Business, blanks: Value) -> laravel::Result<()> {
    let body = jen.seen("shop.save", "night-key-1", blanks).await;
    let look = jen
        .knock(&jen.owner, with(body.clone(), json!({ "save": false })))
        .await
        .json();
    let shown = look["places"].as_array().expect("the places");
    let drawer = json!({
        "place": "drawer", "name": "Drawer Night Food", "is_new": true, "account_id": null, "account_number": null
    });
    assert!(shown.contains(&drawer), "{look}");
    let saved = jen.knock(&jen.owner, body).await.json();
    assert_eq!(saved["answer"], "done", "{saved}");
    let mut drawers = places(jen).await?;
    drawers.retain(|place| place.5);
    let own = place("Drawer Night Food", "cash", "10101", "Drawer Night Food", "cash", true);
    assert_eq!(drawers, [own]);
    Ok(())
}

#[laravel::test]
async fn cash_that_a_shop_pays_from_is_no_drawer(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    make_place(&jen, "10100", "Cash", "cash").await?;
    let shop_id = jen.save_shop("shop-key-1", without_places("The Carinderia")).await;
    let ice = jen.ice(shop_id).await?;
    let paid = jen.act("cost.save", "ice-key-1", ice.clone()).await;
    assert_eq!(paid["answer"], "done", "{paid}");

    assert_gets_its_own_drawer(&jen, shop("Night Food")).await?;
    let next = jen
        .act("cost.save", "ice-key-2", with(ice, json!({ "day": "2027-01-19" })))
        .await;
    assert_eq!(next["answer"], "done", "{next}");

    // The shop that paid from it gets a drawer of its own too.
    let only_a_drawer = json!({ "shop": shop_id, "drawer": true });
    jen.save_shop("shop-key-2", with(without_places("The Carinderia"), only_a_drawer))
        .await;
    let (name, number) = ("Drawer The Carinderia", "10102");
    let places = places(&jen).await?;
    for expected in [
        place("Cash", "cash", "10100", "Cash on Hand", "cash", false),
        place(name, "cash", number, name, "cash", true),
    ] {
        assert!(places.contains(&expected), "{places:?}");
    }
    Ok(())
}

#[laravel::test]
async fn a_shop_keeps_its_drawer_whatever_moved_there(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let shop_id = jen.save_shop("shop-key-1", shop("The Carinderia")).await;
    jen.cost("ice-key-1", jen.ice(shop_id).await?).await;
    let before = places(&jen).await?;
    let later = json!({ "shop": shop_id, "closes_at": "21:00" });
    jen.save_shop("shop-key-2", with(shop("The Carinderia"), later)).await;
    assert_eq!(places(&jen).await?, before);
    Ok(())
}

#[laravel::test]
async fn cash_that_another_shop_paid_from_is_no_drawer_after_an_undo(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let cash = make_place(&jen, "10100", "Cash", "cash").await?;
    let shop_id = jen.save_shop("shop-key-1", without_places("The Carinderia")).await;
    let ice = jen.cost("ice-key-1", jen.ice(shop_id).await?).await;
    let undone = jen.undo(&ice, json!({})).await?;
    assert_eq!(undone["answer"], "done", "{undone}");
    let states: Vec<String> = db::query!("SELECT state FROM money_lines WHERE place_id = {cash}")
        .select_as()
        .await?;
    assert_eq!(states, ["taken_back"]);

    assert_gets_its_own_drawer(&jen, shop("Night Food")).await
}

#[laravel::test]
async fn the_box_or_the_gcash_of_a_shop_is_no_drawer(app: Application) -> laravel::Result<()> {
    for (slug, role, kind) in [("carinderia", "box_at_home", "cash"), ("carwash", "gcash", "ewallet")] {
        let jen = Business::without_vat(&app, slug).await?;
        make_place(&jen, "10100", "Shared", kind).await?;
        point(&jen, role, "10100").await?;
        let with_it = with(without_places("The Carinderia"), json!({ role: true }));
        jen.save_shop("shop-key-1", with_it).await;
        assert_gets_its_own_drawer(&jen, shop("Night Food")).await?;
    }
    Ok(())
}

#[laravel::test]
async fn a_place_that_can_not_be_used_says_why(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let cash = make_place(&jen, "10100", "Till", "cash").await?;
    let only_a_drawer = with(without_places("The Carinderia"), json!({ "drawer": true }));
    for (is_active, currency, kind, why) in [
        (
            false,
            "PHP",
            "cash",
            "Till is closed. Open it under Financial Accounts first.",
        ),
        (
            true,
            "USD",
            "cash",
            "Till holds USD and the business uses PHP. Change its currency under Financial Accounts first.",
        ),
        (
            true,
            "PHP",
            "bank",
            "Till is of the kind 'Bank Account', not 'Cash on Hand'. Its kind cannot be changed. Point the mapping 'default cash' of the drawer at another account under Category Mappings.",
        ),
    ] {
        db::query!(
            "UPDATE financial_accounts SET is_active = {is_active}, currency_code = {currency}, account_kind = {kind}
             WHERE id = {cash}"
        )
        .update()
        .await?;
        assert_refused(&jen, only_a_drawer.clone(), why).await?;
    }
    Ok(())
}

async fn add_location(business: &Business, code: &str, name: &str, is_active: bool) -> laravel::Result<Uuid> {
    let (id, workspace_id) = (str::uuid(), business.id);
    db::query!(
        "INSERT INTO dimensions (id, workspace_id, dimension_type, code, name, is_active)
         VALUES ({id}, {workspace_id}, 'location', {code}, {name}, {is_active})"
    )
    .insert()
    .await?;
    Ok(id)
}

/// The ID, the code and the name of the location of a shop.
async fn location_of(shop_id: Uuid) -> laravel::Result<(Uuid, String, String)> {
    let location = db::query!(
        "SELECT d.id, d.code, d.name FROM shops s JOIN dimensions d ON d.id = s.dimension_id WHERE s.id = {shop_id}"
    )
    .select_one_as()
    .await?;
    Ok(location.expect("a location"))
}

/// What an import says about a row that names this location.
async fn import_errors(business: &Business, location: &str) -> laravel::Result<Value> {
    let id = business.id;
    let accounts: Option<(Uuid, Uuid)> = db::query!(
        "SELECT bank.id, cost.id FROM accounts bank JOIN accounts cost ON cost.workspace_id = bank.workspace_id
         WHERE bank.workspace_id = {id} AND bank.account_number = '10200' AND cost.account_number = '60100'"
    )
    .select_one_as()
    .await?;
    let (bank, cost) = accounts.expect("two accounts");
    let row = json!({
        "row": 1, "date": "2027-01-18", "amount": "100.00", "description": "Rice", "location": location
    });
    let checked = business
        .app
        .post(format!("/w/{}/transactions/import/bank/validate", business.slug))
        .acting_as(&business.owner)
        .json(json!({
            "bank_account_id": bank,
            "default_category_id": cost,
            "date_format": "YYYY-MM-DD",
            "positive_is_inflow": true,
            "post": false,
            "rows": [row],
        }))
        .await;
    checked.assert_status(200);
    let errors = checked.json()["rows"][0]["errors"].clone();
    assert!(errors.is_array(), "{}", checked.text());
    Ok(errors)
}

async fn look(business: &Business, blanks: Value) -> Value {
    let body = business.seen("shop.save", "look-key-1", blanks).await;
    let look = business
        .knock(&business.owner, with(body, json!({ "save": false })))
        .await;
    look.json()
}

#[laravel::test]
async fn a_new_shop_takes_the_location_that_has_its_name(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let theirs = add_location(&jen, "NF", " night ÑOOD", true).await?;
    // A location that is not active any more does not count.
    add_location(&jen, "OLD", "Night Ñood", false).await?;
    let [_, _, _, locations, _] = jen.setup().await?;
    let seen = look(&jen, shop("Night Ñood")).await;
    assert_eq!(
        seen["location"],
        json!({ "name": "Night Ñood", "is_new": false }),
        "{seen}"
    );

    let shop_id = jen.save_shop("shop-key-1", shop("Night Ñood")).await;
    assert_eq!(location_of(shop_id).await?.0, theirs);
    assert_eq!(jen.setup().await?[3], locations);
    assert_eq!(import_errors(&jen, "Night Ñood").await?, json!([]));

    // A name that no location has gets one of its own.
    let seen = look(&jen, shop("Party Trays")).await;
    assert_eq!(
        seen["location"],
        json!({ "name": "Party Trays", "is_new": true }),
        "{seen}"
    );
    let shop_id = jen.save_shop("shop-key-2", shop("Party Trays")).await;
    let (_, code, name) = location_of(shop_id).await?;
    assert_eq!((code.as_str(), name.as_str()), ("SHOP-1", "Party Trays"));
    assert_eq!(import_errors(&jen, "party trays").await?, json!([]));
    Ok(())
}

#[laravel::test]
async fn a_location_that_is_made_after_the_look_is_asked(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let body = jen.seen("shop.save", "shop-key-1", shop("Night Food")).await;
    add_location(&jen, "NF", "Night Food", true).await?;
    let asked = jen.knock(&jen.owner, body).await.json();
    assert_eq!(asked["question"], "look_again", "{asked}");
    assert_eq!(asked["location"]["is_new"], false, "{asked}");
    assert_eq!(jen.setup().await?[0], 0);
    Ok(())
}

#[laravel::test]
async fn a_shop_is_not_renamed_to_another_location(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let shop_id = jen.save_shop("shop-key-1", shop("The Carinderia")).await;
    let location = location_of(shop_id).await?;
    add_location(&jen, "NF", "Night Food", true).await?;
    assert_refused(
        &jen,
        with(shop("night food"), json!({ "shop": shop_id })),
        "A location called Night Food already exists. Choose another name.",
    )
    .await?;
    assert_eq!(location_of(shop_id).await?, location);
    let name: Option<String> = db::query!("SELECT name FROM shops WHERE id = {shop_id}")
        .scalar()
        .await?;
    assert_eq!(name.as_deref(), Some("The Carinderia"));

    // Its own location is no other one.
    let in_capitals = with(shop("THE CARINDERIA"), json!({ "shop": shop_id }));
    jen.save_shop("shop-key-2", in_capitals).await;
    assert_eq!(
        location_of(shop_id).await?,
        (location.0, location.1, "THE CARINDERIA".into())
    );
    Ok(())
}

#[laravel::test]
async fn a_name_that_does_not_give_one_free_location_is_refused(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    add_location(&jen, "NF", "Night Food", true).await?;
    add_location(&jen, "NF2", "night food", true).await?;
    assert_refused(
        &jen,
        shop("Night Food"),
        "More than one location is called Night Food. Choose another name.",
    )
    .await?;

    let closed = jen.save_shop("shop-key-1", shop("The Carinderia")).await;
    db::query!("UPDATE shops SET closed_on = '2027-01-19' WHERE id = {closed}")
        .update()
        .await?;
    assert_refused(
        &jen,
        shop("The Carinderia"),
        "The location The Carinderia belongs to another shop. Choose another name.",
    )
    .await
}

#[laravel::test]
async fn a_name_with_signs_that_nobody_sees_is_the_same_name(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    jen.save_shop("shop-key-1", shop("Night Food")).await;
    let before = jen.setup().await?;
    let again = jen
        .act("shop.save", "shop-key-2", shop("Night\u{200E} Food\u{200B}"))
        .await;
    assert_eq!(again["answer"], "refused", "{again}");
    let empty = jen.act("shop.save", "shop-key-3", shop("\u{200B}\u{FEFF}")).await;
    assert_eq!(empty["answer"], "needs_blank", "{empty}");
    assert_eq!(empty["blanks"][0]["name"], "name", "{empty}");
    assert_eq!(jen.setup().await?, before);
    Ok(())
}

#[laravel::test]
async fn no_place_is_made_on_the_account_of_another_role(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    // The bank place is made for every shop, also when the shop uses no other role.
    point(&jen, "default_bank", "10100").await?;
    let why = |account: &str, other: &str, role: &str| {
        format!("The account '{account}' is for both {other} and {role}. Give each its own account first.")
    };
    assert_refused(
        &jen,
        without_places("The Carinderia"),
        &why("10100 Cash on Hand", "the drawer", "the bank"),
    )
    .await?;

    point(&jen, "default_bank", "10200").await?;
    for (role, words) in [("box_at_home", "the box at home"), ("gcash", "GCash")] {
        point(&jen, role, "10200").await?;
        assert_refused(
            &jen,
            without_places("The Carinderia"),
            &why("10200 Cash in Bank", "the bank", words),
        )
        .await?;
        point(&jen, role, "10100").await?;
        // This shop has no drawer, but the account is for the drawer of another one.
        assert_refused(
            &jen,
            with(without_places("The Carinderia"), json!({ role: true })),
            &why("10100 Cash on Hand", "the drawer", words),
        )
        .await?;
        let id = jen.id;
        db::query!("DELETE FROM category_mappings WHERE workspace_id = {id} AND source_key = {role}")
            .delete()
            .await?;
    }

    // A place that is there already is not checked when the shop does not use it.
    point(&jen, "default_bank", "10100").await?;
    make_place(&jen, "10100", "Till", "cash").await?;
    jen.save_shop("shop-key-1", without_places("The Carinderia")).await;
    assert_eq!(
        places(&jen).await?,
        [place("Till", "cash", "10100", "Cash on Hand", "cash", false)]
    );
    Ok(())
}

async fn add_account(business: &Business, number: &str, name: &str, account_type: &str) -> laravel::Result<()> {
    let id = business.id;
    db::query!(
        "INSERT INTO accounts (id, workspace_id, account_number, name, account_type, normal_balance, currency_code)
         VALUES (gen_random_uuid(), {id}, {number}, {name}, {account_type}, 'debit', 'PHP')"
    )
    .insert()
    .await?;
    Ok(())
}

/// The number of the account that a role is mapped to.
async fn mapped(business: &Business, role: &str) -> laravel::Result<Option<String>> {
    let id = business.id;
    db::query!(
        "SELECT a.account_number FROM category_mappings m JOIN accounts a ON a.id = m.account_id
         WHERE m.workspace_id = {id} AND m.mapping_type = 'core' AND m.source_key = {role}"
    )
    .scalar()
    .await
}

#[laravel::test]
async fn an_account_that_has_the_name_already_is_taken(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    add_account(&jen, "10900", "gcash ", "asset").await?;
    add_account(&jen, "60900", "Helpers' Pay", "expense").await?;
    // An account of another type does not count.
    add_account(&jen, "60910", "GCash", "expense").await?;
    let id = jen.id;
    db::query!("DELETE FROM category_mappings WHERE workspace_id = {id} AND source_key = 'default_bank'")
        .delete()
        .await?;
    make_place(&jen, "10200", "My Bank", "bank").await?;
    let theirs = make_place(&jen, "10900", "My GCash", "ewallet").await?;
    let accounts = jen.setup().await?[2];

    let seen = look(&jen, shop("The Carinderia")).await;
    let account_id: Option<Uuid> =
        db::query!("SELECT id FROM accounts WHERE workspace_id = {id} AND account_number = '10900'")
            .scalar()
            .await?;
    let gcash = json!({
        "place": "gcash", "name": "My GCash", "is_new": false, "account_id": account_id, "account_number": "10900"
    });
    assert!(
        seen["places"].as_array().expect("the places").contains(&gcash),
        "{seen}"
    );
    let shop_id = jen.save_shop("shop-key-1", shop("The Carinderia")).await;
    let used: Option<Uuid> = db::query!("SELECT gcash_place_id FROM shops WHERE id = {shop_id}")
        .scalar()
        .await?;
    assert_eq!(used, Some(theirs));
    assert_eq!(mapped(&jen, "gcash").await?.as_deref(), Some("10900"));
    assert_eq!(mapped(&jen, "helpers_pay").await?.as_deref(), Some("60900"));
    assert_eq!(mapped(&jen, "default_bank").await?.as_deref(), Some("10200"));
    // Only Box at Home, and Drawer Short or Over.
    assert_eq!(jen.setup().await?[2], accounts + 2);

    // The mapping comes before the name.
    add_account(&jen, "10901", "GCash", "asset").await?;
    jen.save_shop("shop-key-2", shop("Night Food")).await;
    assert_eq!(mapped(&jen, "gcash").await?.as_deref(), Some("10900"));
    Ok(())
}

#[laravel::test]
async fn two_accounts_that_have_the_name_are_refused(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    for (name, number, account_type) in [("GCash", "10900", "asset"), ("Helpers' Pay", "60900", "expense")] {
        add_account(&jen, number, name, account_type).await?;
        add_account(&jen, &format!("{number}1"), &name.to_uppercase(), account_type).await?;
        assert_refused(
            &jen,
            shop("The Carinderia"),
            &format!("More than one account is called {name}. Give all but one of them another name first."),
        )
        .await?;
        let id = jen.id;
        db::query!("UPDATE accounts SET is_active = false WHERE workspace_id = {id} AND account_number = {number}")
            .update()
            .await?;
    }
    // An account that is not active does not count.
    jen.save_shop("shop-key-1", shop("The Carinderia")).await;
    assert_eq!(mapped(&jen, "gcash").await?.as_deref(), Some("109001"));
    Ok(())
}

#[laravel::test]
async fn an_account_with_the_name_and_a_place_of_another_kind_needs_another_name(
    app: Application,
) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    add_account(&jen, "10900", "GCash", "asset").await?;
    make_place(&jen, "10900", "My GCash", "bank").await?;
    assert_refused(
        &jen,
        shop("The Carinderia"),
        "My GCash is of the kind 'Bank Account', not 'E-Wallet'. Its kind cannot be changed. Give the account GCash another name first, then the shop gets a GCash account of its own.",
    )
    .await?;

    let id = jen.id;
    db::query!("UPDATE accounts SET name = 'Savings' WHERE workspace_id = {id} AND account_number = '10900'")
        .update()
        .await?;
    jen.save_shop("shop-key-1", shop("The Carinderia")).await;
    assert_eq!(mapped(&jen, "gcash").await?.as_deref(), Some("10120"));
    assert!(
        places(&jen)
            .await?
            .contains(&place("GCash", "ewallet", "10120", "GCash", "e_wallet", false))
    );
    Ok(())
}

/// The numbers of the accounts that a journal import finds by this name, or its errors.
async fn imported_account(business: &Business, name: &str) -> laravel::Result<Value> {
    let rows = json!([
        { "row": 1, "reference_number": "JE-1", "date": "2027-01-18", "category_name": name, "debit": "10", "credit": "0" },
        { "row": 2, "reference_number": "JE-1", "date": "2027-01-18", "category_number": "60100", "debit": "0", "credit": "10" },
    ]);
    let checked = business
        .app
        .post(format!("/w/{}/transactions/import/journals/validate", business.slug))
        .acting_as(&business.owner)
        .json(json!({ "date_format": "YYYY-MM-DD", "rows": rows }))
        .await;
    checked.assert_status(200);
    let group = checked.json()["groups"][0].clone();
    assert_eq!(group["errors"], json!([]), "{group}");
    Ok(group["lines"][0]["account_number"].clone())
}

#[laravel::test]
async fn the_place_and_the_account_of_a_drawer_take_the_new_name_each_on_its_own(
    app: Application,
) -> laravel::Result<()> {
    let luz = Business::without_vat(&app, "carwash").await?;
    luz.save_shop("shop-key-1", shop("The Carwash")).await;
    let shop_id = luz.save_shop("shop-key-2", shop("Night Wash")).await;
    db::query!("UPDATE financial_accounts SET name = 'Red box' WHERE shop_id = {shop_id}")
        .update()
        .await?;
    luz.save_shop("shop-key-3", with(shop("Late Wash"), json!({ "shop": shop_id })))
        .await;
    luz.save_shop("shop-key-4", shop("Night Wash")).await;

    let mut drawers = places(&luz).await?;
    drawers.retain(|place| place.5 && place.2 != "10100");
    assert_eq!(
        drawers,
        [
            place("Red box", "cash", "10101", "Drawer Late Wash", "cash", true),
            place("Drawer Night Wash", "cash", "10102", "Drawer Night Wash", "cash", true),
        ]
    );
    assert_eq!(imported_account(&luz, "Drawer Late Wash").await?, "10101");
    assert_eq!(imported_account(&luz, "drawer night wash").await?, "10102");
    Ok(())
}

#[laravel::test]
async fn a_drawer_gets_a_name_that_nothing_else_has(app: Application) -> laravel::Result<()> {
    let luz = Business::without_vat(&app, "carwash").await?;
    luz.save_shop("shop-key-1", shop("The Carwash")).await;
    // An account has the first name, and a place has the second one.
    add_account(&luz, "10900", "DRAWER night wash", "asset").await?;
    add_account(&luz, "10901", "Spare", "asset").await?;
    make_place(&luz, "10901", "Drawer Night Wash 2", "cash").await?;
    let seen = look(&luz, shop("Night Wash")).await;
    let shown = seen["places"].as_array().expect("the places");
    assert!(
        shown.iter().any(|place| place["name"] == "Drawer Night Wash 3"),
        "{seen}"
    );
    let shop_id = luz.save_shop("shop-key-2", shop("Night Wash")).await;
    let own = async || -> laravel::Result<Place> {
        let mut drawers = places(&luz).await?;
        drawers.retain(|place| place.2 == "10101");
        Ok(drawers.remove(0))
    };
    let named = |name: &str| place(name, "cash", "10101", name, "cash", true);
    assert_eq!(own().await?, named("Drawer Night Wash 3"));
    assert_eq!(imported_account(&luz, "Drawer Night Wash").await?, "10900");
    assert_eq!(imported_account(&luz, "Drawer Night Wash 3").await?, "10101");

    // The name with a number was given too, so it follows the shop.
    add_account(&luz, "10902", "Drawer Late Wash", "asset").await?;
    let renamed = with(shop("Late Wash"), json!({ "shop": shop_id }));
    let seen = look(&luz, renamed.clone()).await;
    assert_eq!(seen["places"][0]["name"], "Drawer Late Wash 2", "{seen}");
    luz.save_shop("shop-key-3", renamed).await;
    assert_eq!(own().await?, named("Drawer Late Wash 2"));
    Ok(())
}

#[laravel::test]
async fn an_account_that_changes_after_the_look_is_asked(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    add_account(&jen, "10900", "GCash of Jen", "asset").await?;
    add_account(&jen, "10901", "GCash of Ana", "asset").await?;
    point(&jen, "gcash", "10900").await?;
    let body = jen.seen("shop.save", "shop-key-1", shop("The Carinderia")).await;
    point(&jen, "gcash", "10901").await?;
    let asked = jen.knock(&jen.owner, body).await.json();
    assert_eq!(asked["question"], "look_again", "{asked}");
    let shown = asked["places"].as_array().expect("the places");
    assert!(shown.iter().any(|place| place["account_number"] == "10901"), "{asked}");
    assert_eq!(asked["income_account_number"], "40100", "{asked}");

    // The income account moves to another one with the same name.
    let body = jen.seen("shop.save", "shop-key-1", shop("The Carinderia")).await;
    let id = jen.id;
    let name: Option<String> =
        db::query!("SELECT name FROM accounts WHERE workspace_id = {id} AND account_number = '40100'")
            .scalar()
            .await?;
    let name = name.expect("a name");
    add_account(&jen, "40900", &name, "revenue").await?;
    point(&jen, "default_revenue", "40900").await?;
    let asked = jen.knock(&jen.owner, body).await.json();
    assert_eq!(asked["question"], "look_again", "{asked}");
    assert_eq!(asked["income_account_number"], "40900", "{asked}");
    assert_eq!(jen.setup().await?[0], 0);
    Ok(())
}

#[laravel::test]
async fn a_location_that_a_shop_takes_gets_the_spelling_of_the_shop(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let theirs = add_location(&jen, "NF", "NIGHT FOOD", true).await?;
    let seen = look(&jen, shop("Night Food")).await;
    assert_eq!(
        seen["location"],
        json!({ "name": "Night Food", "is_new": false }),
        "{seen}"
    );
    let shop_id = jen.save_shop("shop-key-1", shop("Night Food")).await;
    assert_eq!(location_of(shop_id).await?, (theirs, "NF".into(), "Night Food".into()));

    // A name that a person gives to the location stays until the shop gets another name.
    db::query!("UPDATE dimensions SET name = 'Night stall' WHERE id = {theirs}")
        .update()
        .await?;
    let later = with(shop("Night Food"), json!({ "shop": shop_id, "closes_at": "21:00" }));
    let seen = look(&jen, later.clone()).await;
    assert_eq!(
        seen["location"],
        json!({ "name": "Night stall", "is_new": false }),
        "{seen}"
    );
    jen.save_shop("shop-key-2", later).await;
    assert_eq!(location_of(shop_id).await?.2, "Night stall");
    jen.save_shop("shop-key-3", with(shop("Late Food"), json!({ "shop": shop_id })))
        .await;
    assert_eq!(location_of(shop_id).await?.2, "Late Food");
    Ok(())
}

#[laravel::test]
async fn two_accounts_with_the_name_of_an_unused_role_do_not_stop_a_shop(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let id = jen.id;
    db::query!("DELETE FROM category_mappings WHERE workspace_id = {id} AND source_key = 'default_cash'")
        .delete()
        .await?;
    for (number, name) in [("10900", "GCash"), ("10901", "GCASH"), ("10902", "Box at Home")] {
        add_account(&jen, number, name, "asset").await?;
    }
    add_account(&jen, "10903", "box at home", "asset").await?;
    add_account(&jen, "10904", "CASH ON HAND", "asset").await?;
    let shop_id = jen.save_shop("shop-key-1", without_places("The Carinderia")).await;
    for (role, name) in [("gcash", "GCash"), ("box_at_home", "Box at Home")] {
        assert_refused(
            &jen,
            with(without_places("The Carinderia"), json!({ "shop": shop_id, role: true })),
            &format!("More than one account is called {name}. Give all but one of them another name first."),
        )
        .await?;
    }
    Ok(())
}

#[laravel::test]
async fn a_shop_with_a_drawer_of_its_own_does_not_look_for_cash_on_hand(app: Application) -> laravel::Result<()> {
    let luz = Business::without_vat(&app, "carwash").await?;
    luz.save_shop("shop-key-1", shop("The Carwash")).await;
    let shop_id = luz.save_shop("shop-key-2", shop("Night Wash")).await;
    forget_role(&luz, "default_cash").await?;
    add_account(&luz, "10900", "Cash on Hand", "asset").await?;
    let before = luz.setup().await?;
    luz.save_shop("shop-key-3", with(shop("Night Wash"), json!({ "shop": shop_id })))
        .await;
    assert_eq!(luz.setup().await?[..4], before[..4]);

    // A shop that needs it is told, by the look and by the save.
    assert_refused(
        &luz,
        shop("Party Wash"),
        "More than one account is called Cash on Hand. Give all but one of them another name first.",
    )
    .await
}

async fn forget_role(business: &Business, role: &str) -> laravel::Result<()> {
    let id = business.id;
    db::query!("DELETE FROM category_mappings WHERE workspace_id = {id} AND source_key = {role}")
        .delete()
        .await?;
    Ok(())
}

#[laravel::test]
async fn a_place_that_has_the_name_already_is_used(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    forget_role(&jen, "default_bank").await?;
    let id = jen.id;
    db::query!("UPDATE accounts SET name = 'Savings' WHERE workspace_id = {id} AND account_number = '10200'")
        .update()
        .await?;
    make_place(&jen, "10200", "cash in bank", "bank").await?;
    add_account(&jen, "10900", "E-Wallet Luz", "asset").await?;
    let theirs = make_place(&jen, "10900", "GCash", "ewallet").await?;
    // A place of another kind, and one that is closed, do not count.
    add_account(&jen, "10901", "Spare", "asset").await?;
    make_place(&jen, "10901", "GCash", "bank").await?;
    add_account(&jen, "10902", "Old phone", "asset").await?;
    let closed = make_place(&jen, "10902", "GCash", "ewallet").await?;
    db::query!("UPDATE financial_accounts SET is_active = false WHERE id = {closed}")
        .update()
        .await?;
    let before = places(&jen).await?.len();

    let shop_id = jen.save_shop("shop-key-1", shop("The Carinderia")).await;
    let used: Option<Uuid> = db::query!("SELECT gcash_place_id FROM shops WHERE id = {shop_id}")
        .scalar()
        .await?;
    assert_eq!(used, Some(theirs));
    assert_eq!(mapped(&jen, "gcash").await?.as_deref(), Some("10900"));
    assert_eq!(mapped(&jen, "default_bank").await?.as_deref(), Some("10200"));
    // Only the drawer and the box at home are new.
    assert_eq!(places(&jen).await?.len(), before + 2);
    Ok(())
}

#[laravel::test]
async fn two_places_that_have_the_name_are_refused(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    for (number, account, name) in [("10900", "E-Wallet Luz", "GCash"), ("10901", "E-Wallet Jen", "GCASH")] {
        add_account(&jen, number, account, "asset").await?;
        make_place(&jen, number, name, "ewallet").await?;
    }
    assert_refused(
        &jen,
        shop("The Carinderia"),
        "More than one place of money is called GCash. Give all but one of them another name first.",
    )
    .await?;
    jen.save_shop("shop-key-1", with(shop("The Carinderia"), json!({ "gcash": false })))
        .await;
    Ok(())
}

#[laravel::test]
async fn the_look_shows_the_accounts_that_every_shop_needs(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let new = |role: &str, name: &str| json!({ "account": role, "name": name, "is_new": true, "account_id": null, "account_number": null });
    let seen = look(&jen, shop("The Carinderia")).await;
    assert_eq!(
        seen["accounts"],
        json!([
            new("helpers_pay", "Helpers' Pay"),
            new("drawer_gap", "Drawer Short or Over")
        ]),
        "{seen}"
    );

    for (role, number, account_type) in [
        ("helpers_pay", "60900", "expense"),
        ("drawer_gap", "80900", "other_expense"),
    ] {
        let body = jen.seen("shop.save", "shop-key-1", shop("The Carinderia")).await;
        add_account(&jen, number, "Another one", account_type).await?;
        point(&jen, role, number).await?;
        let asked = jen.knock(&jen.owner, body).await.json();
        assert_eq!(asked["question"], "look_again", "{asked}");
        let shown = asked["accounts"].as_array().expect("the accounts");
        assert!(
            shown.iter().any(|account| account["account"] == role
                && account["account_number"] == number
                && account["is_new"] == false),
            "{asked}"
        );
    }
    assert_eq!(jen.setup().await?[0], 0);
    Ok(())
}

#[laravel::test]
async fn a_stored_name_that_looks_the_same_is_the_same_name(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let theirs = add_location(&jen, "CL", "Cafe\u{301} Luz", true).await?;
    add_account(&jen, "10900", "G\u{200B}Cash", "asset").await?;
    add_account(&jen, "10901", "Box  at Home", "asset").await?;
    let locations = jen.setup().await?[3];
    let shop_id = jen.save_shop("shop-key-1", shop("Caf\u{E9} Luz")).await;
    assert_eq!(
        location_of(shop_id).await?,
        (theirs, "CL".into(), "Caf\u{E9} Luz".into())
    );
    assert_eq!(jen.setup().await?[3], locations);
    assert_eq!(import_errors(&jen, "caf\u{E9} luz").await?, json!([]));
    assert_eq!(mapped(&jen, "gcash").await?.as_deref(), Some("10900"));
    assert_eq!(mapped(&jen, "box_at_home").await?.as_deref(), Some("10901"));

    // The name of a shop, of a drawer and of a place of money.
    db::query!("UPDATE shops SET name = 'Cafe\u{301}  Luz' WHERE id = {shop_id}")
        .update()
        .await?;
    assert_refused(
        &jen,
        shop("Caf\u{E9} Luz"),
        "There is a shop with the name Caf\u{E9} Luz already.",
    )
    .await?;
    add_account(&jen, "10902", "Drawer Cafe\u{301}  Ana", "asset").await?;
    forget_role(&jen, "gcash").await?;
    let id = jen.id;
    db::query!("UPDATE accounts SET name = 'Phone' WHERE workspace_id = {id} AND account_number = '10900'")
        .update()
        .await?;
    db::query!(
        "UPDATE financial_accounts SET name = 'GCash\u{FEFF}'
         WHERE workspace_id = {id} AND account_kind = 'ewallet'"
    )
    .update()
    .await?;
    jen.save_shop("shop-key-2", shop("Caf\u{E9} Ana")).await;
    assert_eq!(mapped(&jen, "gcash").await?.as_deref(), Some("10900"));
    let drawers: Vec<String> = places(&jen)
        .await?
        .into_iter()
        .filter(|place| place.5)
        .map(|place| place.0)
        .collect();
    assert_eq!(drawers, ["Cash on Hand", "Drawer Caf\u{E9} Ana 2"]);
    Ok(())
}

#[laravel::test]
async fn a_curly_apostrophe_is_the_plain_one(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    add_account(&jen, "60900", "Helpers\u{2019} Pay", "expense").await?;
    jen.save_shop("shop-key-1", shop("Jen's Carinderia")).await;
    assert_eq!(mapped(&jen, "helpers_pay").await?.as_deref(), Some("60900"));
    let id = jen.id;
    let accounts: Option<i64> =
        db::query!("SELECT COUNT(*) FROM accounts WHERE workspace_id = {id} AND name LIKE 'Helpers%Pay'")
            .scalar()
            .await?;
    assert_eq!(accounts, Some(1));

    assert_refused(
        &jen,
        shop("Jen\u{2019}s Carinderia"),
        "There is a shop with the name Jen\u{2019}s Carinderia already.",
    )
    .await
}
