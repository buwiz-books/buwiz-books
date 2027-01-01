//! "Ice 90", from the card to the books.

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use migration_state::set_migration_state;
use serde_json::{Value, json};
use shop::{Business, NOTHING, ONE_COST, shop, with};

#[path = "support/migration_state.rs"]
mod migration_state;
#[path = "support/shop.rs"]
mod shop;

const TWO_COSTS: shop::Rows = [2; 5];

/// The Carinderia with its shop.
async fn carinderia(app: &Application) -> laravel::Result<(Business, Uuid)> {
    let jen = Business::without_vat(app, "carinderia").await?;
    let shop_id = jen.save_shop("shop-key-1", shop("The Carinderia")).await;
    Ok((jen, shop_id))
}

#[laravel::test]
async fn ice_paid_from_the_drawer(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let answer = jen.act("cost.save", "ice-key-1", jen.ice(shop_id).await?).await;
    assert_eq!(answer["answer"], "done", "{answer}");
    assert_eq!(answer["receipt"]["blanks"]["amount"], "90");
    assert_eq!(answer["receipt"]["records"][0]["entries"], 1);
    assert_eq!(jen.rows().await?, ONE_COST);
    assert_eq!(jen.balance("60100").await?, Decimal::from(90));
    assert_eq!(jen.balance("10100").await?, Decimal::from(-90));

    // The entry is on the location of the shop, and the rows say the same as the books.
    let id = jen.id;
    let same: Option<i64> = db::query!(
        "SELECT COUNT(*)
         FROM costs c
         JOIN money_lines m ON m.cost_id = c.id AND m.direction = 'out' AND m.why = 'cost' AND m.amount = c.total
         JOIN shops s ON s.id = c.shop_id AND m.place_id = s.drawer_place_id
         JOIN entry_sources e ON e.record_id = c.id AND e.record_type = 'cost' AND e.receipt_id = m.group_id
         JOIN journal_lines l ON l.journal_header_id = e.journal_id AND l.location_dimension_id = s.dimension_id
         WHERE c.workspace_id = {id} AND c.total = 90 AND c.currency = 'PHP' AND c.state = 'counted'"
    )
    .scalar()
    .await?;
    assert_eq!(same, Some(2), "both lines of the entry");
    Ok(())
}

#[laravel::test]
async fn save_pressed_twice_gives_one_entry(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let body = jen.seen("cost.save", "ice-key-1", jen.ice(shop_id).await?).await;
    let first = jen.knock(&jen.owner, body.clone()).await.json();
    let second = jen.knock(&jen.owner, body.clone()).await.json();
    assert_eq!(
        (&first["answer"], &second["answer"]),
        (&json!("done"), &json!("already_done"))
    );
    assert_eq!(first["receipt"], second["receipt"]);

    // The hash is made from the checked values.
    let typed_in_another_way = with(
        body,
        json!({ "blanks": with(jen.ice(shop_id).await?, json!({ "amount": " 90.00 " })) }),
    );
    let third = jen.knock(&jen.owner, typed_in_another_way).await.json();
    assert_eq!(third["answer"], "already_done", "{third}");
    assert_eq!(jen.rows().await?, ONE_COST);
    assert_eq!(jen.balance("60100").await?, Decimal::from(90));
    Ok(())
}

#[laravel::test]
async fn the_same_key_with_another_amount_is_refused(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let ice = jen.ice(shop_id).await?;
    jen.act("cost.save", "ice-key-1", ice.clone()).await;
    let answer = jen
        .act("cost.save", "ice-key-1", with(ice, json!({ "amount": "95" })))
        .await;
    assert_eq!(answer["answer"], "refused", "{answer}");
    assert_eq!(answer["receipt"]["blanks"]["amount"], "90");
    assert_eq!(jen.rows().await?, ONE_COST);
    assert_eq!(jen.balance("60100").await?, Decimal::from(90));
    Ok(())
}

#[laravel::test]
async fn the_same_cost_with_a_new_key_is_asked(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let ice = jen.ice(shop_id).await?;
    jen.act("cost.save", "ice-key-1", ice.clone()).await;
    let mut body = jen
        .seen("cost.save", "ice-key-2", with(ice, json!({ "what": "ice" })))
        .await;
    let asked = jen.knock(&jen.owner, body.clone()).await.json();
    assert_eq!(asked["answer"], "question", "{asked}");
    assert_eq!(asked["question"], "another_one", "{asked}");
    assert_eq!(jen.rows().await?, ONE_COST);

    body["answers"] = json!({ "another_one": true });
    let saved = jen.knock(&jen.owner, body).await.json();
    assert_eq!(saved["answer"], "done", "{saved}");
    assert_eq!(jen.rows().await?, TWO_COSTS);
    assert_eq!(jen.balance("60100").await?, Decimal::from(180));
    Ok(())
}

#[laravel::test]
async fn a_day_in_a_closed_month_is_refused(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let id = jen.id;
    let ice = jen.ice(shop_id).await?;
    let body = jen.seen("cost.save", "ice-key-1", ice.clone()).await;
    db::query!("UPDATE workspaces SET books_closed_through = '2027-01-18' WHERE id = {id}")
        .update()
        .await?;
    for save in [false, true] {
        let answer = jen.knock(&jen.owner, with(body.clone(), json!({ "save": save }))).await;
        answer.assert_status(200);
        let answer = answer.json();
        assert_eq!(answer["answer"], "refused", "{answer}");
        assert!(
            answer["why"].as_str().unwrap().contains("closed until 2027-01-18"),
            "{answer}"
        );
    }
    assert_eq!(jen.rows().await?, NOTHING);

    let next_day = with(ice, json!({ "day": "2027-01-19" }));
    assert_eq!(jen.act("cost.save", "ice-key-1", next_day).await["answer"], "done");
    Ok(())
}

#[laravel::test]
async fn a_missing_blank_writes_nothing(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    for blank in ["shop", "day", "what", "amount", "paid_from"] {
        let answer = jen
            .act(
                "cost.save",
                "ice-key-1",
                with(jen.ice(shop_id).await?, json!({ blank: "" })),
            )
            .await;
        assert_eq!(answer["answer"], "needs_blank", "{answer}");
        assert_eq!(answer["blanks"][0]["name"], blank, "{answer}");
    }
    for amount in ["0", "1,50", "-90"] {
        let answer = jen
            .act(
                "cost.save",
                "ice-key-1",
                with(jen.ice(shop_id).await?, json!({ "amount": amount })),
            )
            .await;
        assert_eq!(answer["answer"], "needs_blank", "{answer}");
    }
    assert_eq!(jen.rows().await?, NOTHING);
    Ok(())
}

#[laravel::test]
async fn a_bookkeeper_a_viewer_and_a_stranger_can_not_save(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let body = jen.seen("cost.save", "ice-key-1", jen.ice(shop_id).await?).await;
    let stranger = shop::person("stranger@example.com").await?;
    for user in [jen.member("bookkeeper").await?, jen.member("viewer").await?, stranger] {
        jen.knock(&user, body.clone()).await.assert_status(403);
        jen.knock(&user, with(body.clone(), json!({ "save": false })))
            .await
            .assert_status(403);
    }
    let nobody = jen.app.post("/w/carinderia/act").json(body.clone()).await;
    nobody.assert_status(401);
    assert_eq!(jen.rows().await?, NOTHING);

    let accountant = jen.member("accountant").await?;
    assert_eq!(jen.knock(&accountant, body).await.json()["answer"], "done");
    Ok(())
}

#[laravel::test]
async fn a_place_or_supplier_of_another_business_is_refused(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let luz = Business::without_vat(&app, "carwash").await?;
    let her_shop = luz.save_shop("shop-key-1", shop("The Carwash")).await;
    let (supplier, her_id) = (str::uuid(), luz.id);
    db::query!(
        "INSERT INTO parties (id, workspace_id, name, party_type)
         VALUES ({supplier}, {her_id}, 'Sabon Supply', 'vendor')"
    )
    .insert()
    .await?;
    for other in [
        json!({ "shop": her_shop }),
        json!({ "paid_from": luz.place("10100").await? }),
        json!({ "who_got_it": supplier }),
    ] {
        let answer = jen
            .act("cost.save", "ice-key-1", with(jen.ice(shop_id).await?, other))
            .await;
        assert_eq!(answer["answer"], "refused", "{answer}");
    }
    assert_eq!(jen.rows().await?, NOTHING);
    assert_eq!(luz.rows().await?, NOTHING);
    Ok(())
}

#[laravel::test]
async fn the_drawer_of_another_shop_and_a_closed_place_are_refused(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let second = jen.save_shop("shop-key-2", shop("Night Food")).await;
    let ice = jen.ice(shop_id).await?;
    let answer = jen
        .act("cost.save", "ice-key-1", with(ice.clone(), json!({ "shop": second })))
        .await;
    assert_eq!(answer["answer"], "refused", "{answer}");

    let drawer = jen.place("10100").await?;
    db::query!("UPDATE financial_accounts SET is_active = false WHERE id = {drawer}")
        .update()
        .await?;
    let answer = jen.act("cost.save", "ice-key-1", ice).await;
    assert_eq!(answer["answer"], "refused", "{answer}");
    assert_eq!(jen.rows().await?, NOTHING);
    Ok(())
}

#[laravel::test]
async fn a_look_writes_nothing(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let mut body = jen.seen("cost.save", "ice-key-1", jen.ice(shop_id).await?).await;
    body["save"] = json!(false);
    let look = jen.knock(&jen.owner, body).await.json();
    assert_eq!(look["answer"], "ready", "{look}");
    let line = |line: &Value| {
        (
            line["account_number"].clone(),
            line["side"].clone(),
            line["amount"].clone(),
        )
    };
    let lines: Vec<_> = look["lines"].as_array().unwrap().iter().map(line).collect();
    assert_eq!(
        lines,
        [
            (json!("60100"), json!("debit"), json!("90")),
            (json!("10100"), json!("credit"), json!("90")),
        ]
    );
    assert_eq!(jen.rows().await?, NOTHING);
    Ok(())
}

#[laravel::test]
async fn numbers_that_changed_since_the_look_are_asked(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let id = jen.id;
    let mut body = jen.seen("cost.save", "ice-key-1", jen.ice(shop_id).await?).await;
    db::query!(
        "UPDATE category_mappings
         SET account_id = (SELECT id FROM accounts WHERE workspace_id = {id} AND account_number = '60400')
         WHERE workspace_id = {id} AND source_key = 'default_expense'"
    )
    .update()
    .await?;
    let without_a_look = with(body.clone(), json!({ "seen_hash": null }));
    for unseen in [without_a_look, body.clone()] {
        let asked = jen.knock(&jen.owner, unseen).await.json();
        assert_eq!(asked["question"], "look_again", "{asked}");
        assert_eq!(asked["lines"][0]["account_number"], "60400", "{asked}");
        assert_eq!(jen.rows().await?, NOTHING);
        body["seen_hash"] = asked["seen_hash"].clone();
    }
    assert_eq!(jen.knock(&jen.owner, body).await.json()["answer"], "done");
    assert_eq!(jen.balance("60400").await?, Decimal::from(90));
    Ok(())
}

#[laravel::test]
async fn a_receipt_that_can_not_be_written_takes_the_entry_back_too(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let body = jen.seen("cost.save", "ice-key-1", jen.ice(shop_id).await?).await;
    db::query!("REVOKE INSERT ON action_receipts FROM app_runtime")
        .statement()
        .await?;
    jen.knock(&jen.owner, body.clone()).await.assert_status(500);
    assert_eq!(jen.rows().await?, NOTHING);

    db::query!("GRANT INSERT ON action_receipts TO app_runtime")
        .statement()
        .await?;
    assert_eq!(jen.knock(&jen.owner, body).await.json()["answer"], "done");
    assert_eq!(jen.rows().await?, ONE_COST);
    Ok(())
}

#[laravel::test]
async fn a_late_repeat_of_a_cost_that_was_taken_back_says_so(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let body = jen.seen("cost.save", "ice-key-1", jen.ice(shop_id).await?).await;
    jen.knock(&jen.owner, body.clone()).await.assert_status(200);
    let (undo, id, hash, owner) = (str::uuid(), jen.id, "a".repeat(64), jen.owner.id as i64);
    db::query!(
        "INSERT INTO action_receipts (
             id, workspace_id, action, action_version, effect, repeat_key, request_hash, blanks, actor_id,
             undoes_receipt_id
         )
         SELECT {undo}::uuid, workspace_id, 'undo', 1, 'book', 'undo-key-1', {hash}::text, '{{}}', {owner}::bigint, id
         FROM action_receipts WHERE workspace_id = {id} AND action = 'cost.save'"
    )
    .insert()
    .await?;
    assert_eq!(jen.knock(&jen.owner, body).await.json()["answer"], "already_taken_back");
    assert_eq!(jen.rows().await?, ONE_COST);
    Ok(())
}

#[laravel::test]
async fn the_words_say_which_account(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    for (what, account) in [
        ("Market", "50100"),
        ("palengke", "50100"),
        ("Market\u{200B}", "50100"),
        ("Sweldo", "60500"),
        ("washers", "60500"),
        ("light", "60400"),
        ("Water bill", "60400"),
        ("Rent", "60200"),
        ("rent expense", "60200"),
        ("Ice", "60100"),
        ("water bottles to sell", "60100"),
    ] {
        let body = jen
            .seen(
                "cost.save",
                "words-key",
                with(jen.ice(shop_id).await?, json!({ "what": what })),
            )
            .await;
        let look = jen.knock(&jen.owner, with(body, json!({ "save": false }))).await.json();
        assert_eq!(look["lines"][0]["account_number"], account, "{what}: {look}");
    }

    // With two accounts for it, nobody knows which one was meant.
    let id = jen.id;
    db::query!("UPDATE accounts SET subtype = 'utilities' WHERE workspace_id = {id} AND account_number = '60300'")
        .update()
        .await?;
    let look = jen
        .knock(
            &jen.owner,
            json!({
                "action": "cost.save", "version": 1, "repeat_key": "words-key", "save": false,
                "blanks": with(jen.ice(shop_id).await?, json!({ "what": "light" })),
            }),
        )
        .await
        .json();
    assert_eq!(look["lines"][0]["account_number"], "60100", "{look}");

    // Then an account with the word as its name decides.
    db::query!(
        "UPDATE accounts SET name = CASE account_number WHEN '60300' THEN 'Water' ELSE 'Light' END
         WHERE workspace_id = {id} AND account_number IN ('60300', '60400')"
    )
    .update()
    .await?;
    let water = with(jen.ice(shop_id).await?, json!({ "what": "Water", "amount": "500" }));
    assert_eq!(jen.act("cost.save", "water-key-1", water).await["answer"], "done");
    assert_eq!(jen.balance("60300").await?, Decimal::from(500));

    // A mapping to a closed account gives nothing either.
    db::query!(
        "UPDATE accounts SET is_active = false
         WHERE id = (SELECT account_id FROM category_mappings WHERE workspace_id = {id} AND source_key = 'default_cogs')"
    )
    .update()
    .await?;
    db::query!("UPDATE accounts SET name = 'Market' WHERE workspace_id = {id} AND account_number = '60200'")
        .update()
        .await?;
    let market = with(jen.ice(shop_id).await?, json!({ "what": "Market" }));
    assert_eq!(jen.act("cost.save", "market-key-1", market).await["answer"], "done");
    assert_eq!(jen.balance("60200").await?, Decimal::from(90));
    Ok(())
}

#[laravel::test]
async fn an_account_with_the_typed_name_comes_first(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let id = jen.id;
    let account_of = async |what: &str| -> laravel::Result<Value> {
        let cost = with(jen.ice(shop_id).await?, json!({ "what": what, "amount": "91" }));
        let body = jen.seen("cost.save", "words-key", cost).await;
        let look = jen.knock(&jen.owner, with(body, json!({ "save": false }))).await.json();
        Ok(look["lines"][0]["account_number"].clone())
    };
    let add = async |number: &str, name: &str| {
        db::query!(
            "INSERT INTO accounts (id, workspace_id, account_number, name, account_type, normal_balance, currency_code)
             VALUES (gen_random_uuid(), {id}, {number}, {name}, 'expense', 'debit', 'PHP')"
        )
        .insert()
        .await
    };
    db::query!("UPDATE accounts SET name = 'Electricity' WHERE workspace_id = {id} AND account_number = '60400'")
        .update()
        .await?;
    assert_eq!(account_of("Water").await?, "60400");
    add("60910", "Water").await?;
    add("60911", "Market").await?;
    add("60912", "rent").await?;
    for (what, account) in [
        ("Water", "60910"),
        ("water bill", "60400"),
        ("light", "60400"),
        ("market", "60911"),
        ("palengke", "50100"),
        // The name itself comes before the name with "Expense".
        ("Rent", "60912"),
        ("Rent Expense", "60200"),
    ] {
        assert_eq!(account_of(what).await?, account, "{what}");
    }
    let water = with(jen.ice(shop_id).await?, json!({ "what": "Water" }));
    assert_eq!(jen.act("cost.save", "water-key-1", water).await["answer"], "done");
    assert_eq!(jen.balance("60910").await?, Decimal::from(90));

    // With two accounts of that name the table decides.
    add("60913", "WATER").await?;
    assert_eq!(account_of("Water").await?, "60400");
    Ok(())
}

#[laravel::test]
async fn a_stored_name_that_looks_the_same_is_found(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let id = jen.id;
    for (key, stored) in [
        ("cafe-key-1", "Cafe\u{301} Luz"),
        ("cafe-key-2", "Caf\u{E9}  Luz\u{200B}"),
    ] {
        db::query!("UPDATE accounts SET name = {stored} WHERE workspace_id = {id} AND account_number = '60300'")
            .update()
            .await?;
        let day = if key == "cafe-key-1" {
            "2027-01-18"
        } else {
            "2027-01-19"
        };
        let cost = with(jen.ice(shop_id).await?, json!({ "what": "caf\u{E9} luz", "day": day }));
        assert_eq!(jen.act("cost.save", key, cost).await["answer"], "done");
    }
    assert_eq!(jen.balance("60300").await?, Decimal::from(180));

    // The same cost again is asked, too.
    db::query!("UPDATE costs SET what = 'Cafe\u{301}  Luz' WHERE workspace_id = {id}")
        .update()
        .await?;
    let again = with(jen.ice(shop_id).await?, json!({ "what": "Caf\u{E9} Luz" }));
    let asked = jen.act("cost.save", "cafe-key-3", again).await;
    assert_eq!(asked["question"], "another_one", "{asked}");
    Ok(())
}

#[laravel::test]
async fn a_curly_apostrophe_finds_the_plain_one(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let cost = with(jen.ice(shop_id).await?, json!({ "what": "Helpers\u{2019} Pay" }));
    assert_eq!(jen.act("cost.save", "pay-key-1", cost).await["answer"], "done");
    let id = jen.id;
    let account: Option<String> =
        db::query!("SELECT a.name FROM costs c JOIN accounts a ON a.id = c.account_id WHERE c.workspace_id = {id}")
            .scalar()
            .await?;
    assert_eq!(account.as_deref(), Some("Helpers' Pay"));
    Ok(())
}

#[laravel::test]
async fn a_broken_body_is_not_an_answer(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let body = jen.seen("cost.save", "ice-key-1", jen.ice(shop_id).await?).await;
    for broken in [
        json!({ "action": "cost.erase" }),
        json!({ "version": 2 }),
        json!({ "repeat_key": "short" }),
        json!({ "repeat_key": "ice key 1" }),
        json!({ "save": "yes" }),
        json!({ "blanks": [] }),
        json!({ "blanks": { "amuont": "90" } }),
        json!({ "answers": { "sure": true } }),
    ] {
        let answer = jen.knock(&jen.owner, with(body.clone(), broken.clone())).await;
        assert_eq!(answer.status(), 422, "{broken}: {}", answer.text());
    }
    let cut_off = jen
        .app
        .post("/w/carinderia/act")
        .acting_as(&jen.owner)
        .header("X-Books-Person", jen.owner.id.to_string())
        .header("content-type", "application/json")
        .body(r#"{"action": "cost.save""#)
        .await;
    // The framework refuses what is not JSON before the handler, as at every address.
    assert_eq!(cut_off.status(), 400, "{}", cut_off.text());
    assert_eq!(jen.rows().await?, NOTHING);
    Ok(())
}

#[laravel::test]
async fn a_business_that_is_being_moved_saves_nothing(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let body = jen.seen("cost.save", "ice-key-1", jen.ice(shop_id).await?).await;
    set_migration_state(jen.id, "migration_trial", None).await?;
    jen.knock(&jen.owner, body).await.assert_status(409);
    assert_eq!(jen.rows().await?, NOTHING);
    Ok(())
}

/// The places of the Carinderia, and why each keeps its account and its currency. The bank paid a cost.
const KEPT_PLACES: [(&str, &str); 4] = [
    ("10100", "it is the drawer of a shop"),
    ("10110", "a shop uses it as its box at home"),
    ("10120", "a shop uses it as its GCash"),
    ("10200", "the money of a shop is recorded on it"),
];

async fn change_place(jen: &Business, place: Uuid, change: Value) -> laravel::Result<TestResponse> {
    let name: Option<String> = db::query!("SELECT name FROM financial_accounts WHERE id = {place}")
        .scalar()
        .await?;
    Ok(jen
        .app
        .put(format!("/w/{}/financial-accounts/{place}", jen.slug))
        .acting_as(&jen.owner)
        .json(with(json!({ "name": name }), change))
        .await)
}

/// Expects the refusal of `change` for each place. After that the shop gives its GCash up, and the place of it is given
/// back.
async fn assert_places_are_kept(app: &Application, change: Value, refusal: &str) -> laravel::Result<(Business, Uuid)> {
    let (jen, shop_id) = carinderia(app).await?;
    let from_the_bank = json!({ "what": "Rent", "paid_from": jen.place("10200").await? });
    let paid = jen
        .act("cost.save", "rent-key-1", with(jen.ice(shop_id).await?, from_the_bank))
        .await;
    assert_eq!(paid["answer"], "done", "{paid}");
    for (number, reason) in KEPT_PLACES {
        let place = jen.place(number).await?;
        let refused = change_place(&jen, place, change.clone()).await?;
        assert_eq!(refused.status(), 422, "{number}: {}", refused.text());
        assert_eq!(refused.json()["message"], format!("{refusal} while {reason}"));
        let kept: Option<String> = db::query!(
            "SELECT p.currency_code FROM financial_accounts p JOIN accounts a ON a.id = p.account_id
             WHERE p.id = {place} AND a.account_number = {number}"
        )
        .scalar()
        .await?;
        assert_eq!(kept.as_deref(), Some("PHP"));
    }
    let gcash = jen.place("10120").await?;
    let without_gcash = json!({ "shop": shop_id, "gcash": false });
    jen.save_shop("shop-key-2", with(shop("The Carinderia"), without_gcash))
        .await;
    Ok((jen, gcash))
}

#[laravel::test]
async fn a_place_that_a_shop_uses_stays_on_its_account(app: Application) -> laravel::Result<()> {
    let spare = str::uuid();
    let refusal = "Cannot repoint financial account";
    let (jen, gcash) = assert_places_are_kept(&app, json!({ "account_id": spare }), refusal).await?;
    let id = jen.id;
    db::query!(
        "INSERT INTO accounts (id, workspace_id, account_number, name, account_type, normal_balance, currency_code)
         VALUES ({spare}, {id}, '10950', 'Spare', 'asset', 'debit', 'PHP')"
    )
    .insert()
    .await?;
    // No open shop has it, and no money is on it.
    change_place(&jen, gcash, json!({ "account_id": spare }))
        .await?
        .assert_status(200);
    assert_eq!(jen.place("10950").await?, gcash);
    Ok(())
}

#[laravel::test]
async fn a_place_that_a_shop_uses_keeps_its_currency(app: Application) -> laravel::Result<()> {
    let in_dollars = json!({ "currency_code": "USD" });
    let refusal = "Cannot change the currency of a financial account";
    let (jen, gcash) = assert_places_are_kept(&app, in_dollars.clone(), refusal).await?;
    let changed = change_place(&jen, gcash, in_dollars).await?;
    changed.assert_status(200);
    assert_eq!(changed.json()["financial_account"]["currency_code"], "USD");
    Ok(())
}

#[laravel::test]
async fn a_drawer_that_no_open_shop_names_can_change_without_money(app: Application) -> laravel::Result<()> {
    for (slug, is_closed, has_cost) in [
        ("given-up", false, false),
        ("given-up-with-money", false, true),
        ("closed", true, false),
        ("closed-with-money", true, true),
    ] {
        let jen = Business::without_vat(&app, slug).await?;
        let shop_id = jen.save_shop("shop-key-1", shop("The Carinderia")).await;
        let drawer = jen.place("10100").await?;
        if has_cost {
            let paid = jen.act("cost.save", "ice-key-1", jen.ice(shop_id).await?).await;
            assert_eq!(paid["answer"], "done", "{paid}");
        }
        if is_closed {
            db::query!("UPDATE shops SET closed_on = '2027-01-19' WHERE id = {shop_id}")
                .update()
                .await?;
        } else {
            let without_a_drawer = json!({ "shop": shop_id, "drawer": false, "stays_in_drawer": "" });
            jen.save_shop("shop-key-2", with(shop("The Carinderia"), without_a_drawer))
                .await;
        }
        let (spare, id) = (str::uuid(), jen.id);
        db::query!(
            "INSERT INTO accounts (id, workspace_id, account_number, name, account_type, normal_balance, currency_code)
             VALUES ({spare}, {id}, '10950', 'Spare', 'asset', 'debit', 'PHP')"
        )
        .insert()
        .await?;
        for (change, refusal) in [
            (json!({ "account_id": spare }), "Cannot repoint financial account"),
            (
                json!({ "currency_code": "USD" }),
                "Cannot change the currency of a financial account",
            ),
        ] {
            let changed = change_place(&jen, drawer, change).await?;
            if has_cost {
                assert_eq!(changed.status(), 422, "{slug}: {}", changed.text());
                let why = format!("{refusal} while the money of a shop is recorded on it");
                assert_eq!(changed.json()["message"], why, "{slug}");
            } else {
                assert_eq!(changed.status(), 200, "{slug}: {}", changed.text());
            }
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_drawer_that_the_shop_gave_up_pays_nothing(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let without_a_drawer = json!({ "shop": shop_id, "drawer": false, "stays_in_drawer": "" });
    jen.save_shop("shop-key-2", with(shop("The Carinderia"), without_a_drawer))
        .await;
    let ice = jen.ice(shop_id).await?;
    let answer = jen.act("cost.save", "ice-key-1", ice.clone()).await;
    assert_eq!(answer["answer"], "refused", "{answer}");
    assert_eq!(answer["why"], "Cash on Hand is not the drawer of this shop now.");
    assert_eq!(jen.rows().await?, NOTHING);

    jen.save_shop("shop-key-3", with(shop("The Carinderia"), json!({ "shop": shop_id })))
        .await;
    assert_eq!(jen.act("cost.save", "ice-key-1", ice).await["answer"], "done");
    Ok(())
}

#[laravel::test]
async fn a_place_that_a_shop_uses_stays_active(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let from_the_bank = json!({ "what": "Rent", "paid_from": jen.place("10200").await? });
    let paid = jen
        .act("cost.save", "rent-key-1", with(jen.ice(shop_id).await?, from_the_bank))
        .await;
    assert_eq!(paid["answer"], "done", "{paid}");
    let close = json!({ "is_active": false });
    for (number, reason) in &KEPT_PLACES[..3] {
        let refused = change_place(&jen, jen.place(number).await?, close.clone()).await?;
        assert_eq!(refused.status(), 422, "{number}: {}", refused.text());
        let why = format!("Cannot deactivate financial account while {reason}");
        assert_eq!(refused.json()["message"], why);
    }
    // Money lines alone do not keep a place active.
    let closed = change_place(&jen, jen.place("10200").await?, close.clone()).await?;
    closed.assert_status(200);
    assert_eq!(closed.json()["financial_account"]["is_active"], false);

    // A closed shop names no place any more.
    db::query!("UPDATE shops SET closed_on = '2027-01-19' WHERE id = {shop_id}")
        .update()
        .await?;
    for (number, _) in &KEPT_PLACES[..3] {
        change_place(&jen, jen.place(number).await?, close.clone())
            .await?
            .assert_status(200);
    }
    Ok(())
}

#[laravel::test]
async fn a_day_before_the_year_2000_is_refused(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    for day in ["0027-01-18", "1999-12-31"] {
        let mut body = jen
            .seen(
                "cost.save",
                "ice-key-1",
                with(jen.ice(shop_id).await?, json!({ "day": day })),
            )
            .await;
        for save in [false, true] {
            body["save"] = json!(save);
            let answer = jen.knock(&jen.owner, body.clone()).await.json();
            assert_eq!(answer["answer"], "refused", "{answer}");
            assert_eq!(answer["why"], "This day is too long ago. Check the year.");
        }
    }
    assert_eq!(jen.rows().await?, NOTHING);
    let first = with(jen.ice(shop_id).await?, json!({ "day": "2000-01-01" }));
    assert_eq!(jen.act("cost.save", "ice-key-1", first).await["answer"], "done");
    Ok(())
}

#[laravel::test]
async fn a_day_after_today_is_refused(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let id = jen.id;
    db::query!("UPDATE workspaces SET timezone = 'Asia/Manila' WHERE id = {id}")
        .update()
        .await?;
    // It is one o'clock on January 21 in Manila, and the day of the shop ends at four.
    app.travel_to("2027-01-20T17:00:00Z".parse::<Timestamp>()?);
    for day in ["2028-01-18", "2027-01-21"] {
        let ahead = with(jen.ice(shop_id).await?, json!({ "day": day }));
        let mut body = jen.seen("cost.save", "ice-key-1", ahead).await;
        for save in [false, true] {
            body["save"] = json!(save);
            let answer = jen.knock(&jen.owner, body.clone()).await.json();
            assert_eq!(answer["answer"], "refused", "{answer}");
            assert_eq!(answer["why"], "This day is after today.");
        }
    }
    assert_eq!(jen.rows().await?, NOTHING);
    let today = with(jen.ice(shop_id).await?, json!({ "day": "2027-01-20" }));
    assert_eq!(jen.act("cost.save", "ice-key-1", today).await["answer"], "done");
    app.travel_to("2027-01-20T20:00:00Z".parse::<Timestamp>()?);
    let next = with(jen.ice(shop_id).await?, json!({ "day": "2027-01-21" }));
    assert_eq!(jen.act("cost.save", "ice-key-2", next).await["answer"], "done");
    Ok(())
}
