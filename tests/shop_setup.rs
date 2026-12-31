//! A shop with its places of money and its accounts.

use laravel::db;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use shop::{Business, shop, with};

#[path = "support/shop.rs"]
mod shop;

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
    let made: Vec<(String, String, String)> = db::query!(
        "SELECT m.source_key, a.name, a.account_type
         FROM category_mappings m JOIN accounts a ON a.id = m.account_id
         WHERE m.workspace_id = {id} AND m.source_key IN ('helpers_pay', 'drawer_gap', 'customer_deposits')
         ORDER BY m.source_key"
    )
    .select_as()
    .await?;
    let row = |key: &str, name: &str, kind: &str| (key.to_string(), name.to_string(), kind.to_string());
    assert_eq!(
        made,
        [
            row("drawer_gap", "Drawer Short or Over", "other_expense"),
            row("helpers_pay", "Helpers' Pay", "expense"),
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
