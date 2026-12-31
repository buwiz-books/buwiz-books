//! The first numbers of a shop, from the card to the books.

use app::accounting::{ReportService, TaxExportService};
use app::models::WorkspaceRole;
use app::tenancy::with_workspace_context;
use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::{Value, json};
use shop::{Business, shop, with};

#[path = "support/evening.rs"]
mod evening;
#[path = "support/shop.rs"]
mod shop;
#[path = "support/undo.rs"]
mod undo;

const DRAWER: &str = "10100";
const BOX: &str = "10110";
const GCASH: &str = "10120";
const BANK: &str = "10200";
const OWED_TO_US: &str = "11000";
const WE_OWE: &str = "20100";
const CAPITAL: &str = "30100";

async fn carinderia(app: &Application) -> laravel::Result<(Business, Uuid)> {
    Business::before_the_start(app, "carinderia", "The Carinderia", json!({})).await
}

/// How many costs and sales, with their state.
async fn rows_in_state(jen: &Business, state: &str) -> laravel::Result<[i64; 3]> {
    let id = jen.id;
    let counts: Option<(i64, i64, i64)> = db::query!(
        "SELECT (SELECT COUNT(*) FROM money_lines WHERE workspace_id = {id} AND state = {state}),
                (SELECT COUNT(*) FROM sales WHERE workspace_id = {id} AND state = {state}),
                (SELECT COUNT(*) FROM costs WHERE workspace_id = {id} AND state = {state})"
    )
    .select_one_as()
    .await?;
    let (money_lines, sales, costs) = counts.expect("three counts");
    Ok([money_lines, sales, costs])
}

#[laravel::test]
async fn the_carinderia_starts_with_its_real_money(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let start = jen.start_of_the_carinderia(shop_id).await?;
    jen.done("start.numbers", "start-key-1", start, json!({})).await?;
    let places = jen.balances([DRAWER, BOX, GCASH, BANK]).await?;
    assert_eq!(places, [2_700, 5_830, 13_889, 45_571]);
    assert_eq!(places.iter().sum::<i64>(), 67_990);
    assert_eq!(
        jen.balances([OWED_TO_US, WE_OWE, CAPITAL]).await?,
        [795, -1_150, -67_635]
    );
    assert_eq!(rows_in_state(&jen, "counted").await?, [4, 3, 1]);
    let [entries, ..] = jen.everything().await?;
    assert_eq!(entries, 1);
    Ok(())
}

#[laravel::test]
async fn the_carwash_starts_with_its_real_money(app: Application) -> laravel::Result<()> {
    let (luz, shop_id) = Business::before_the_start(&app, "carwash", "The Carwash", json!({})).await?;
    let start = luz.start_of_the_carwash(shop_id).await?;
    luz.done("start.numbers", "start-key-1", start, json!({})).await?;
    let places = luz.balances([DRAWER, BOX, GCASH, BANK]).await?;
    assert_eq!(places.iter().sum::<i64>(), 113_920);
    assert_eq!(
        luz.balances([OWED_TO_US, WE_OWE, CAPITAL]).await?,
        [980, -4_395, -110_505]
    );
    Ok(())
}

#[laravel::test]
async fn a_deposit_is_not_ours_yet(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let lorna = json!({ "deposits": [{ "person": "Lorna", "amount": "1,000" }] });
    let start = with(jen.start_of_the_carinderia(shop_id).await?, lorna);
    jen.done("start.numbers", "start-key-1", start, json!({})).await?;
    assert_eq!(jen.balances(["20200", CAPITAL]).await?, [-1_000, -66_635]);
    let id = jen.id;
    let name: Option<String> =
        db::query!("SELECT name FROM accounts WHERE workspace_id = {id} AND account_number = '20200'")
            .scalar()
            .await?;
    assert_eq!(name.as_deref(), Some("Customer Deposits"));
    Ok(())
}

#[laravel::test]
async fn an_empty_line_is_not_zero(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let start = json!({
        "shop": shop_id,
        "first_day": "2027-01-18",
        "places": jen.places(&[(DRAWER, "0"), (GCASH, ""), (BANK, "45,571")]).await?,
        "owed_to_us": [{ "person": "Tess", "amount": "" }, { "person": "", "amount": "" }],
    });
    let look = json!({
        "action": "start.numbers", "version": 1, "repeat_key": "start-key-1", "save": false, "blanks": start,
    });
    let look = jen.knock(&jen.owner, look).await.json();
    assert_eq!(look["not_known_yet"], json!(["GCash", "Tess"]), "{look}");
    let answer = jen.press("start.numbers", "start-key-1", start, json!({})).await?;
    assert_eq!(answer["answer"], "done", "{answer}");
    let places = &answer["receipt"]["blanks"]["places"];
    assert_eq!((&places[0]["amount"], places[1].get("amount")), (&json!("0"), None));
    assert_eq!(rows_in_state(&jen, "counted").await?, [1, 0, 0]);
    assert_eq!(jen.balances([BANK, CAPITAL]).await?, [45_571, -45_571]);
    // Tess is not added, because nothing about her is known.
    let [.., parties, _, _] = jen.everything().await?;
    assert_eq!(parties, 0);

    let nobody_owes_zero = json!({
        "shop": shop_id, "first_day": "2027-01-18", "owed_to_us": [{ "person": "Tess", "amount": "0" }],
    });
    let answer = jen
        .press("start.numbers", "start-key-2", nobody_owes_zero, json!({}))
        .await?;
    assert_eq!(answer["answer"], "needs_blank", "{answer}");
    Ok(())
}

#[laravel::test]
async fn old_debts_are_not_sales_and_old_bills_are_not_costs(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let start = jen.start_of_the_carinderia(shop_id).await?;
    jen.done("start.numbers", "start-key-1", start, json!({})).await?;
    let (id, owner) = (jen.id, jen.owner.id as i64);
    let (from, to): (Date, Date) = ("2027-01-01".parse()?, "2027-03-31".parse()?);
    let (profit, tax) = with_workspace_context(id, Some(owner), WorkspaceRole::Owner, async move |_| {
        let profit = ReportService::profit_and_loss(id, from, to).await?;
        Ok((json!(profit), json!(TaxExportService::tax_summary(id, from, to).await?)))
    })
    .await?;
    let is_zero = |amount: &Value| {
        let amount = amount.as_str().expect("an amount");
        amount.parse::<Decimal>().expect("an amount").is_zero()
    };
    for name in ["total_revenue", "total_expenses", "net_income"] {
        assert!(is_zero(&profit[name]), "{name}: {profit}");
    }
    let sums = amounts_in(&tax);
    assert!(!sums.is_empty() && sums.iter().all(is_zero), "{tax}");
    Ok(())
}

/// Every amount of a report.
fn amounts_in(report: &Value) -> Vec<Value> {
    match report {
        Value::Object(fields) => fields.values().flat_map(amounts_in).collect(),
        Value::Array(rows) => rows.iter().flat_map(amounts_in).collect(),
        Value::String(text) if text.contains('.') || text == "0" => vec![report.clone()],
        _ => Vec::new(),
    }
}

#[laravel::test]
async fn changing_a_start_number_takes_back_and_posts_again(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let start = jen.start_of_the_carinderia(shop_id).await?;
    jen.done("start.numbers", "start-key-1", start.clone(), json!({}))
        .await?;
    let journal = jen.journal().await?;

    let places = [(DRAWER, "2,700"), (BOX, "5,900"), (GCASH, "13,889"), (BANK, "45,571")];
    let changed = with(start, json!({ "places": jen.places(&places).await? }));
    let answer = jen
        .press("start.numbers", "start-key-2", changed.clone(), json!({}))
        .await?;
    assert_eq!(answer["answer"], "done", "{answer}");
    assert_eq!(answer["receipt"]["records"][0]["entries"], 2);
    assert_eq!(answer["receipt"]["records"][0]["version"], 2);
    let [entries, _, _, receipts, _, _, _, _, parties, ..] = jen.everything().await?;
    // The shop has a receipt too, and the four people are found by their names.
    assert_eq!((entries, receipts, parties), (3, 3, 4));
    assert_eq!(
        jen.balances([BOX, OWED_TO_US, WE_OWE, CAPITAL]).await?,
        [5_900, 795, -1_150, -67_705]
    );
    assert_eq!(rows_in_state(&jen, "replaced").await?, [4, 3, 1]);
    assert_eq!(rows_in_state(&jen, "counted").await?, [4, 3, 1]);
    jen.assert_lines_stay(&journal).await?;

    // The same numbers again post nothing.
    let answer = jen.press("start.numbers", "start-key-3", changed, json!({})).await?;
    assert_eq!(answer["receipt"]["records"][0]["entries"], 0, "{answer}");
    Ok(())
}

/// The table in docs/plans/blueprint/steps/step-1.md, "What start.numbers answers", without its rows about a saved day.
#[laravel::test]
async fn every_row_of_the_table_of_the_first_numbers(app: Application) -> laravel::Result<()> {
    let first = json!({ "first_day": "2026-12-20" });
    let december = Some("2026-12-31");
    let closed = "The books are closed until 2026-12-31. Choose a later day, or ask the person who closed them.";
    let ask = "The books are closed until 2026-12-31. Write this change today, 2027-01-20?";
    let today_closed = "The books are closed until today. Open them first, or do this tomorrow.";
    let yes = json!({ "write_today": true });
    for (slug, has_start, closed_until, changes, answers, answer, words) in [
        ("first", false, None, first.clone(), json!({}), "done", ""),
        (
            "first-closed",
            false,
            december,
            first.clone(),
            json!({}),
            "refused",
            closed,
        ),
        (
            "first-closed-yes",
            false,
            december,
            first.clone(),
            yes.clone(),
            "refused",
            closed,
        ),
        ("change", true, None, first.clone(), json!({}), "done", ""),
        (
            "change-closed",
            true,
            december,
            first.clone(),
            json!({}),
            "question",
            ask,
        ),
        (
            "change-closed-yes",
            true,
            december,
            first.clone(),
            yes.clone(),
            "done",
            "",
        ),
        (
            "out-of-closed",
            true,
            december,
            json!({ "first_day": "2027-01-02" }),
            json!({}),
            "question",
            ask,
        ),
        (
            "closed-today",
            true,
            Some("2027-01-20"),
            first.clone(),
            yes.clone(),
            "refused",
            today_closed,
        ),
        (
            "tomorrow",
            false,
            None,
            json!({ "first_day": "2027-01-21" }),
            json!({}),
            "refused",
            "This day is after today.",
        ),
        (
            "long-ago",
            false,
            None,
            json!({ "first_day": "1927-01-18" }),
            json!({}),
            "refused",
            "This day is too long ago. Check the year.",
        ),
    ] {
        let (jen, shop_id) = Business::before_the_start(&app, slug, "The Carinderia", json!({})).await?;
        let start = with(
            jen.start_of_the_carinderia(shop_id).await?,
            json!({ "first_day": "2026-12-20" }),
        );
        if has_start {
            jen.done("start.numbers", "start-key-1", start.clone(), json!({}))
                .await?;
        }
        if let Some(day) = closed_until {
            jen.closed_until(day).await?;
        }
        let more = json!({ "deposits": [{ "person": "Lorna", "amount": "1,000" }] });
        let changed = with(with(start, changes), more);
        let given = jen.press("start.numbers", "start-key-2", changed, answers).await?;
        assert_eq!(given["answer"], answer, "{slug}: {given}");
        let said = given.get("why").or(given.get("words")).and_then(Value::as_str);
        assert_eq!(said.unwrap_or(""), words, "{slug}");
        if slug == "change-closed-yes" {
            let id = jen.id;
            let written: Vec<(String, Option<String>)> = db::query!(
                "SELECT entry_date::text, tax_day::text FROM journal_headers WHERE workspace_id = {id}
                 ORDER BY entry_date"
            )
            .select_as()
            .await?;
            let today = ("2027-01-20".to_string(), Some("2026-12-20".to_string()));
            assert_eq!(written, [("2026-12-20".to_string(), None), today.clone(), today]);
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_shared_place_has_one_first_number(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let start = jen.start_of_the_carinderia(shop_id).await?;
    jen.done("start.numbers", "start-key-1", start, json!({})).await?;
    let second = jen.save_shop("shop-key-2", shop("Party Trays")).await;
    for (places, why) in [
        (
            jen.places(&[(GCASH, "100")]).await?,
            "GCash has its first number already, with The Carinderia. Leave it out here.",
        ),
        (
            jen.places(&[(DRAWER, "100")]).await?,
            "Cash on Hand is the drawer of another shop.",
        ),
    ] {
        let start = json!({ "shop": second, "first_day": "2027-01-18", "places": places });
        let answer = jen.press("start.numbers", "start-key-2", start, json!({})).await?;
        assert_eq!((&answer["answer"], &answer["why"]), (&json!("refused"), &json!(why)));
    }
    Ok(())
}

#[laravel::test]
async fn only_a_person_who_may_book_writes_the_first_numbers(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let start = jen.start_of_the_carinderia(shop_id).await?;
    let body = jen.seen("start.numbers", "start-key-1", start).await;
    let before = jen.everything().await?;
    for role in ["bookkeeper", "viewer"] {
        let person = jen.member(role).await?;
        jen.knock(&person, body.clone()).await.assert_status(403);
    }
    assert_eq!(jen.everything().await?, before);
    let accountant = jen.member("accountant").await?;
    let answer = jen.knock(&accountant, body.clone()).await.json();
    assert_eq!(answer["answer"], "done", "{answer}");
    let again = jen.knock(&jen.owner, body).await.json();
    assert_eq!(again["answer"], "already_done", "{again}");
    jen.assert_the_evenings_fit().await
}

#[laravel::test]
async fn undo_of_the_start_waits_for_saved_days(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let start = jen.start_of_the_carinderia(shop_id).await?;
    let first = jen
        .done("start.numbers", "start-key-1", start.clone(), json!({}))
        .await?;
    let more = with(start, json!({ "deposits": [{ "person": "Lorna", "amount": "1,000" }] }));
    let second = jen.done("start.numbers", "start-key-2", more, json!({})).await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    let day = jen.done("day.close", "day-key-1", evening, json!({})).await?;

    let refused = jen.undo(&second, json!({})).await?;
    assert_eq!(
        refused["why"],
        "2027-01-18 is saved, and it stands on the first numbers. Take that day back first."
    );
    assert_eq!(jen.undo(&day, json!({})).await?["answer"], "done");
    let refused = jen.undo(&first, json!({})).await?;
    assert_eq!(
        refused["why"],
        "Something newer changed the first numbers. Take that back first."
    );
    // Tess pays in the other shop what these first numbers say.
    let trays = jen.save_shop("shop-key-2", shop("Party Trays")).await;
    let paid = json!({
        "shop": trays, "day": "2027-01-18", "drawer_start": "0", "drawer_now": "350",
        "old_debts_paid": [{ "person": "Tess", "amount": "350" }],
    });
    let payment = jen.done("day.close", "day-key-2", paid, json!({})).await?;
    let refused = jen.undo(&second, json!({})).await?;
    assert_eq!(
        refused["why"],
        "Tess paid this debt already. Take back the day of the payment first."
    );
    assert_eq!(jen.undo(&payment, json!({})).await?["answer"], "done");
    assert_eq!(jen.undo(&second, json!({})).await?["answer"], "done");
    let all = [DRAWER, BOX, GCASH, BANK, OWED_TO_US, WE_OWE, CAPITAL, "20200"];
    assert_eq!(jen.balances(all).await?, [0; 8]);
    assert_eq!(rows_in_state(&jen, "counted").await?, [0, 0, 0]);
    jen.assert_the_evenings_fit().await?;

    // They can be written again.
    let start = jen.start_of_the_carinderia(shop_id).await?;
    let answer = jen.press("start.numbers", "start-key-3", start, json!({})).await?;
    assert_eq!(answer["receipt"]["records"][0]["version"], 4, "{answer}");
    assert_eq!(jen.balances([CAPITAL]).await?, [-67_635]);
    Ok(())
}

const DAYS_ARE_SAVED: &str = "Days are saved with these numbers. Take the days back first, last one first.";

/// Rule A in the table "What a saved day locks" in docs/plans/blueprint/steps/step-1.md.
#[laravel::test]
async fn under_a_saved_day_only_the_other_places_change(app: Application) -> laravel::Result<()> {
    let tess = |amount: &str| json!({ "owed_to_us": [{ "person": "tess", "amount": amount }] });
    let tank = |amount: &str| json!({ "we_owe": [{ "person": "The Carwash", "what": "gas tank", "amount": amount }] });
    let twice = json!([{ "person": "Tess", "amount": "350" }, { "person": "Tess", "amount": "350" }]);
    let none = json!({});
    // The places that are sent, the other changes, whether it is saved, and then the box, GCash and the bank.
    for (slug, places, changes, others) in [
        ("nothing", vec![], none.clone(), Some([6_400, 14_669, 45_571])),
        ("box", vec![(BOX, "5,900")], none.clone(), Some([6_470, 14_669, 45_571])),
        (
            "all",
            vec![(BOX, "1"), (GCASH, "2"), (BANK, "3")],
            none.clone(),
            Some([571, 782, 3]),
        ),
        ("not-known", vec![(BANK, "")], none.clone(), Some([6_400, 14_669, 0])),
        (
            "same-drawer",
            vec![(DRAWER, "2,700.00")],
            none.clone(),
            Some([6_400, 14_669, 45_571]),
        ),
        ("other-drawer", vec![(DRAWER, "2,800")], none.clone(), None),
        ("drawer-not-known", vec![(DRAWER, "")], none.clone(), None),
        ("earlier-day", vec![], json!({ "first_day": "2027-01-15" }), None),
        ("later-day", vec![], json!({ "first_day": "2027-01-19" }), None),
        ("same-tess", vec![(BANK, "3")], tess("350"), Some([6_400, 14_669, 3])),
        ("tess-owes-what-she-paid", vec![], tess("150"), None),
        ("tess-not-known", vec![], tess(""), None),
        ("tess-twice", vec![], json!({ "owed_to_us": twice }), None),
        (
            "somebody-new",
            vec![],
            json!({ "owed_to_us": [{ "person": "Ana", "amount": "1" }] }),
            None,
        ),
        ("same-tank", vec![(BANK, "3")], tank("1,150"), Some([6_400, 14_669, 3])),
        ("other-tank", vec![], tank("1,100"), None),
        (
            "new-deposit",
            vec![],
            json!({ "deposits": [{ "person": "Lorna", "amount": "1" }] }),
            None,
        ),
    ] {
        let (jen, shop_id) = Business::carinderia_with_numbers(&app, slug).await?;
        let evening = jen.evening_of_the_carinderia(shop_id).await?;
        jen.done("day.close", "day-key-1", evening, json!({})).await?;
        let change = json!({ "shop": shop_id, "first_day": "2027-01-18", "places": jen.places(&places).await? });
        let given = jen
            .press("start.numbers", "start-key-2", with(change, changes), json!({}))
            .await?;
        match others {
            Some(others) => {
                assert_eq!(given["answer"], "done", "{slug}: {given}");
                assert_eq!(jen.balances([BOX, GCASH, BANK]).await?, others, "{slug}");
            }
            None => assert_eq!(given["why"], DAYS_ARE_SAVED, "{slug}: {given}"),
        }
        assert_eq!(
            jen.balances([DRAWER, OWED_TO_US, WE_OWE]).await?,
            [2_700, 905, -1_150],
            "{slug}"
        );
    }
    Ok(())
}

#[laravel::test]
async fn a_change_that_leaves_lines_out_carries_them_over(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let ana = json!({ "deposits": [{ "person": "Ana", "amount": "" }] });
    let start = with(jen.start_of_the_carinderia(shop_id).await?, ana);
    jen.done("start.numbers", "start-key-1", start, json!({})).await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    let day = jen.done("day.close", "day-key-1", evening, json!({})).await?;
    // Kiko can not be chosen any more, and his debt stands.
    let id = jen.id;
    db::query!("UPDATE parties SET is_active = FALSE WHERE workspace_id = {id} AND name = 'Kiko'")
        .update()
        .await?;
    for (key, amount) in [("start-key-2", "5,900"), ("start-key-3", "5,910")] {
        let change = json!({
            "shop": shop_id, "first_day": "2027-01-18", "places": jen.places(&[(BOX, amount)]).await?,
            "deposits": [{ "person": "Ana", "amount": "" }],
        });
        let answer = jen.press("start.numbers", key, change, json!({})).await?;
        assert_eq!(answer["answer"], "done", "{answer}");
    }
    assert_eq!(
        jen.balances([DRAWER, BOX, OWED_TO_US, WE_OWE]).await?,
        [2_700, 6_480, 905, -1_150]
    );
    // Without the day the next morning still knows the drawer.
    assert_eq!(jen.undo(&day, json!({})).await?["answer"], "done");
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    jen.done("day.close", "day-key-2", evening, json!({})).await?;
    Ok(())
}

#[laravel::test]
async fn a_drawer_that_came_later_stands_too(app: Application) -> laravel::Result<()> {
    let without = json!({ "drawer": false, "stays_in_drawer": "" });
    let (jen, shop_id) = Business::before_the_start(&app, "carinderia", "The Carinderia", without).await?;
    let first = json!({ "shop": shop_id, "day": "2027-01-18", "wallet_in": jen.places(&[(GCASH, "500")]).await? });
    jen.done("day.close", "day-key-1", first, json!({})).await?;
    jen.save_shop("shop-key-2", with(shop("The Carinderia"), json!({ "shop": shop_id })))
        .await;
    let start = async |first_day: &str, drawer: &str| -> laravel::Result<Value> {
        let places = jen.places(&[(DRAWER, drawer)]).await?;
        Ok(json!({ "shop": shop_id, "first_day": first_day, "places": places }))
    };
    let later = jen
        .press(
            "start.numbers",
            "start-key-1",
            start("2027-01-19", "1,000").await?,
            json!({}),
        )
        .await?;
    assert_eq!(
        later["why"],
        "2027-01-18 is saved already. The first day can not be after it."
    );
    jen.done(
        "start.numbers",
        "start-key-1",
        start("2027-01-18", "1,000").await?,
        json!({}),
    )
    .await?;
    let second = json!({ "shop": shop_id, "day": "2027-01-19", "drawer_now": "1,200" });
    jen.done("day.close", "day-key-2", second, json!({})).await?;
    let refused = jen
        .press(
            "start.numbers",
            "start-key-2",
            start("2027-01-18", "2,000").await?,
            json!({}),
        )
        .await?;
    assert_eq!(refused["why"], DAYS_ARE_SAVED);
    assert_eq!(jen.balances([DRAWER]).await?, [1_200]);
    Ok(())
}

#[laravel::test]
async fn first_numbers_after_a_counted_day_leave_the_drawer_out(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let day = json!({ "shop": shop_id, "day": "2027-01-18", "drawer_start": "2,000", "drawer_now": "2,700" });
    jen.done("day.close", "day-key-1", day, json!({})).await?;
    for (places, answer) in [
        ([(DRAWER, "2,000"), (BOX, "10")], "refused"),
        ([(DRAWER, ""), (BOX, "10")], "done"),
    ] {
        let start = json!({
            "shop": shop_id, "first_day": "2027-01-18", "places": jen.places(&places).await?,
        });
        let given = jen.press("start.numbers", "start-key-1", start, json!({})).await?;
        assert_eq!(given["answer"], answer, "{given}");
        if answer == "refused" {
            assert_eq!(given["why"], DAYS_ARE_SAVED);
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_drawer_that_is_turned_off_keeps_its_first_number(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    jen.done("day.close", "day-key-1", evening, json!({})).await?;
    let off = json!({ "shop": shop_id, "drawer": false, "stays_in_drawer": "" });
    jen.save_shop("shop-key-2", with(shop("The Carinderia"), off)).await;
    let cases: [(&str, &[(&str, &str)]); 2] = [
        ("start-key-2", &[(BOX, "5,900")]),
        ("start-key-3", &[(BOX, "5,910"), (DRAWER, "2,700")]),
    ];
    for (key, places) in cases {
        let change = with(
            jen.start_of_the_carinderia(shop_id).await?,
            json!({ "places": jen.places(places).await? }),
        );
        jen.done("start.numbers", key, change, json!({})).await?;
        assert_eq!(jen.balances([DRAWER]).await?, [2_700]);
    }
    assert_eq!(jen.balances([BOX]).await?, [6_480]);
    Ok(())
}

#[laravel::test]
async fn a_debt_that_was_paid_and_written_again_stands(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let day = |day: &str, paid: &str| {
        json!({
            "shop": shop_id, "day": day, "drawer_now": "3,500",
            "old_debts_paid": [{ "person": "Tess", "amount": paid }],
        })
    };
    jen.done("day.close", "day-key-1", day("2027-01-18", "350"), json!({}))
        .await?;
    let second = with(day("2027-01-19", "100"), json!({ "drawer_now": "3,700" }));
    let asked = jen.press("day.close", "day-key-2", second.clone(), json!({})).await?;
    let yes = json!({ "owed_before": { asked["person"].as_str().expect("Tess"): true } });
    jen.done("day.close", "day-key-2", second, yes).await?;
    let change = with(
        jen.start_of_the_carinderia(shop_id).await?,
        json!({
            "places": jen.places(&[(BOX, "5,900")]).await?,
            "owed_to_us": [{ "person": "Tess", "amount": "350" }],
        }),
    );
    jen.done("start.numbers", "start-key-2", change, json!({})).await?;
    assert_eq!(jen.balances([BOX, OWED_TO_US]).await?, [5_900, 445]);
    Ok(())
}

/// Rule C in the table "What a saved day locks" in docs/plans/blueprint/steps/step-1.md.
#[laravel::test]
async fn nothing_is_before_the_first_day(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    // Without first numbers a cost of any day is saved.
    for (key, what, day, from) in [
        ("cost-key-1", "Rice", "2027-01-12", BOX),
        ("cost-key-2", "Ice", "2027-01-10", DRAWER),
    ] {
        let cost = json!({ "what": what, "day": day, "paid_from": jen.place(from).await? });
        let cost = with(jen.ice(shop_id).await?, cost);
        jen.done("cost.save", key, cost, json!({})).await?;
    }
    let start = jen.start_of_the_carinderia(shop_id).await?;
    let ice = "Ice 90 on 2027-01-10 is before this first day. Pick an earlier first day, or take that back first.";
    let rice = "Rice 90 on 2027-01-12 is before this first day. Pick an earlier first day, or take that back first.";
    let bank = jen.places(&[(BANK, "45,571")]).await?;
    let a_box = jen.places(&[(BOX, "")]).await?;
    for (changes, why) in [
        (json!({}), Some(ice)),
        (json!({ "first_day": "2027-01-11" }), Some(ice)),
        (json!({ "places": a_box }), Some(rice)),
        (json!({ "places": bank }), None),
        (json!({ "first_day": "2027-01-10" }), None),
    ] {
        let given = jen
            .press(
                "start.numbers",
                &format!("start-{changes}").replace(['"', ' '], ""),
                with(start.clone(), changes),
                json!({}),
            )
            .await?;
        assert_eq!(given.get("why").and_then(Value::as_str), why, "{given}");
        assert_eq!(given["answer"], if why.is_some() { "refused" } else { "done" });
    }

    for (key, day, from, answer) in [
        ("cost-key-3", "2027-01-09", DRAWER, "refused"),
        ("cost-key-4", "2027-01-09", BANK, "refused"),
        ("cost-key-5", "2027-01-10", BANK, "done"),
    ] {
        let cost = json!({ "what": "Gas", "day": day, "paid_from": jen.place(from).await? });
        let cost = with(jen.ice(shop_id).await?, cost);
        let given = jen.press("cost.save", key, cost, json!({})).await?;
        assert_eq!(given["answer"], answer, "{given}");
        if answer == "refused" {
            assert_eq!(given["why"], "This is before the first day of the shop.");
        }
    }
    Ok(())
}

/// Rule D in the table "What a saved day locks" in docs/plans/blueprint/steps/step-1.md.
#[laravel::test]
async fn every_card_of_a_shop_has_the_same_today(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let start = jen.start_of_the_carinderia(shop_id).await?;
    let ice = jen.ice(shop_id).await?;
    let evening = json!({ "shop": shop_id, "drawer_start": "2,700", "drawer_now": "2,700" });
    // 00:40 on January 19 in Manila. The day of the shop ends at four.
    app.travel_to("2027-01-18T16:40:00Z".parse::<Timestamp>()?);
    for (action, blanks, name) in [
        ("start.numbers", &start, "first_day"),
        ("cost.save", &ice, "day"),
        ("day.close", &evening, "day"),
    ] {
        let on = |day: &str| with(blanks.clone(), json!({ name: day }));
        let refused = jen.press(action, "a-key-of-19", on("2027-01-19"), json!({})).await?;
        assert_eq!(refused["why"], "This day is after today.", "{action}: {refused}");
        jen.done(action, "a-key-of-18", on("2027-01-18"), json!({})).await?;
    }
    Ok(())
}

#[laravel::test]
async fn a_first_number_of_0_is_the_only_one_too(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let start = async |shop_id: Uuid, places: &[(&str, &str)]| -> laravel::Result<Value> {
        Ok(json!({ "shop": shop_id, "first_day": "2027-01-18", "places": jen.places(places).await? }))
    };
    let first = start(shop_id, &[(GCASH, "0")]).await?;
    jen.done("start.numbers", "start-key-1", first, json!({})).await?;
    let second = jen.save_shop("shop-key-2", shop("Party Trays")).await;
    for (amount, answer) in [("500", "refused"), ("0", "refused"), ("", "done")] {
        let other = start(second, &[(GCASH, amount)]).await?;
        let given = jen.press("start.numbers", "start-key-2", other, json!({})).await?;
        assert_eq!(given["answer"], answer, "{given}");
        if answer == "refused" {
            let why = "GCash has its first number already, with The Carinderia. Leave it out here.";
            assert_eq!(given["why"], why);
        }
    }
    let changed = start(shop_id, &[(GCASH, "0"), (BOX, "10")]).await?;
    jen.done("start.numbers", "start-key-3", changed, json!({})).await?;
    assert_eq!(jen.balances([BOX, GCASH]).await?, [10, 0]);
    Ok(())
}
