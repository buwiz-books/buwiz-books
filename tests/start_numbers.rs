//! The first numbers of a shop, from the card to the books.

use app::accounting::{ReportService, TaxExportService};
use app::models::WorkspaceRole;
use app::tenancy::with_workspace_context;
use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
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

/// The rows about a saved day in the table "What start.numbers answers" in docs/plans/blueprint/steps/step-1.md.
#[laravel::test]
async fn a_saved_day_stands_on_the_first_numbers(app: Application) -> laravel::Result<()> {
    let day_18 = "2027-01-18 is saved with 2700 in the drawer in the morning. Take that day back first.";
    let places = [(BOX, "5,900"), (GCASH, "1"), (BANK, "2")];
    let [with_2700, with_2800, not_known]: [Vec<(&str, &str)>; 3] =
        ["2,700", "2,800", ""].map(|drawer| [&[(DRAWER, drawer)], &places[..]].concat());
    let tess = |amount: &str| json!({ "owed_to_us": [{ "person": "Tess", "amount": amount }] });
    for (slug, places, changes, answer, why) in [
        ("other-places", &with_2700, json!({ "we_owe": [] }), "done", ""),
        ("other-drawer", &with_2800, json!({}), "refused", day_18),
        ("drawer-not-known", &not_known, json!({}), "refused", day_18),
        (
            "earlier-day",
            &with_2700,
            json!({ "first_day": "2027-01-15" }),
            "done",
            "",
        ),
        (
            "later-day",
            &with_2700,
            json!({ "first_day": "2027-01-19" }),
            "refused",
            "2027-01-18 is saved already. The first day can not be after it.",
        ),
        ("tess-owes-what-she-paid", &with_2700, tess("150"), "done", ""),
        (
            "tess-owes-less",
            &with_2700,
            tess("149"),
            "refused",
            "Tess paid this debt already. Take back the day of the payment first.",
        ),
        (
            "tess-is-not-there",
            &with_2700,
            json!({ "owed_to_us": [] }),
            "refused",
            "Tess paid this debt already. Take back the day of the payment first.",
        ),
    ] {
        let (jen, shop_id) = Business::carinderia_with_numbers(&app, slug).await?;
        let evening = jen.evening_of_the_carinderia(shop_id).await?;
        jen.done("day.close", "day-key-1", evening, json!({})).await?;
        let start = with(
            jen.start_of_the_carinderia(shop_id).await?,
            json!({ "places": jen.places(places).await? }),
        );
        let given = jen
            .press("start.numbers", "start-key-2", with(start, changes), json!({}))
            .await?;
        assert_eq!(
            (&given["answer"], given.get("why")),
            (&json!(answer), (!why.is_empty()).then_some(&json!(why))),
            "{slug}"
        );
    }

    // The debt of Tess was written with the day.
    let (jen, shop_id) = Business::before_the_start(&app, "written", "The Carinderia", json!({})).await?;
    let start = jen.start_of_the_carinderia(shop_id).await?;
    let without_her = with(start.clone(), json!({ "owed_to_us": [] }));
    jen.done("start.numbers", "start-key-1", without_her, json!({})).await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    jen.done(
        "day.close",
        "day-key-1",
        evening,
        json!({ "owed_before": { "tess": true } }),
    )
    .await?;
    let refused = jen.press("start.numbers", "start-key-2", start, json!({})).await?;
    assert_eq!(
        refused["why"],
        "What Tess owed from before is saved with 2027-01-18 already. Leave Tess out here, or take that day back first."
    );
    Ok(())
}
