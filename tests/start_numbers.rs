//! The first numbers of a shop, from the card to the books.

use app::accounting::{ReportService, TaxExportService};
use app::models::WorkspaceRole;
use app::tenancy::with_workspace_context;
use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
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
    let before: Option<Value> = db::query!("SELECT before FROM action_receipts WHERE repeat_key = 'start-key-2'")
        .scalar()
        .await?;
    let before = before.expect("the first numbers as they were");
    assert_eq!(
        (
            &before["version"],
            &before["first_day"],
            &before["blanks"]["places"][1]["amount"]
        ),
        (&json!(1), &json!("2027-01-18"), &json!("5830"))
    );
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

    // The same numbers again post nothing, and nobody is asked about closed books.
    for (key, closed_until) in [
        ("start-key-3", "2026-12-31"),
        ("start-key-4", "2027-01-18"),
        ("start-key-5", "2027-01-20"),
    ] {
        jen.closed_until(closed_until).await?;
        let body = json!({
            "action": "start.numbers", "version": 1, "repeat_key": key, "save": false, "blanks": changed,
        });
        let look = jen.knock(&jen.owner, body).await.json();
        assert_eq!(look["answer"], "ready", "{look}");
        assert_eq!(
            (&look["lines"], &look["takes_back"]),
            (&json!([]), &json!([])),
            "{look}"
        );
        let answer = jen.press("start.numbers", key, changed.clone(), json!({})).await?;
        assert_eq!(answer["receipt"]["records"][0]["entries"], 0, "{answer}");
    }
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

/// The table in docs/plans/blueprint/steps/step-1.md, "The card of the first numbers": the page and the door name the
/// same save, and the numbers on the page are the ones that stand.
#[laravel::test]
async fn the_page_and_the_door_name_the_first_numbers_that_stand(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let start = jen.start_of_the_carinderia(shop_id).await?;
    let more = with(
        start.clone(),
        json!({ "deposits": [{ "person": "Lorna", "amount": "1,000" }] }),
    );
    let mut standing = None;
    for (step, blanks) in [
        ("nothing saved", None),
        ("a first save", Some(&start)),
        ("a change", Some(&more)),
        ("its Undo", None),
        ("a save after the Undo", Some(&start)),
    ] {
        standing = match (blanks, standing) {
            (Some(blanks), _) => {
                let key = format!("key of {step}").replace(' ', "-");
                Some(jen.done("start.numbers", &key, blanks.clone(), json!({})).await?)
            }
            (None, Some(receipt)) => {
                assert_eq!(jen.undo(&receipt, json!({})).await?["answer"], "done", "{step}");
                None
            }
            (None, None) => None,
        };
        let page = jen.card_page(&jen.owner, "shop").await?;
        let on_page = &page["first"]["starts"][0];
        assert_eq!(
            (&on_page["shop"], &on_page["shop_today"]),
            (&json!(shop_id), &json!("2027-01-20"))
        );
        assert_eq!(on_page["receipt"], json!(standing), "{step}");
        assert_eq!(on_page["blanks"].is_null(), standing.is_none(), "{step}");

        let blanks = if standing.is_some() { &on_page["blanks"] } else { &start };
        let look = json!({
            "action": "start.numbers", "version": 1, "repeat_key": "look-key-1", "save": false, "blanks": blanks,
        });
        let look = jen.knock(&jen.owner, look).await.json();
        let start_now = standing.as_ref().map(|receipt| json!({ "receipt": receipt }));
        assert_eq!(look["start_now"], json!(start_now), "{step}: {look}");
        // The numbers of the page, as they are, change nothing.
        assert_eq!(look["lines"] == json!([]), standing.is_some(), "{step}: {look}");
    }
    Ok(())
}

/// Somebody else saves after this person looked: the answer names their save.
#[laravel::test]
async fn first_numbers_that_changed_after_the_look_are_shown_again(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let start = jen.start_of_the_carinderia(shop_id).await?;
    let body = |save: bool, hash: Value| {
        json!({
            "action": "start.numbers", "version": 1, "repeat_key": "a-start-key", "save": save, "seen_hash": hash,
            "blanks": start,
        })
    };
    let look = jen.knock(&jen.owner, body(false, json!(null))).await.json();
    let other = jen
        .done("start.numbers", "other-key-1", start.clone(), json!({}))
        .await?;
    let before = jen.everything().await?;
    let answer = jen
        .knock(&jen.owner, body(true, look["seen_hash"].clone()))
        .await
        .json();
    assert_eq!(answer["question"], "look_again", "{answer}");
    assert_eq!(answer["start_now"]["receipt"], other);
    assert_eq!(jen.everything().await?, before);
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
    assert_eq!(refused["why"], DAYS_ARE_SAVED);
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

#[laravel::test]
async fn first_numbers_in_the_closed_books_are_not_taken_back(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::before_the_start(&app, "carinderia", "The Carinderia", json!({})).await?;
    let start = with(
        jen.start_of_the_carinderia(shop_id).await?,
        json!({ "first_day": "2026-12-20" }),
    );
    let receipt = jen
        .done("start.numbers", "start-key-1", start.clone(), json!({}))
        .await?;
    jen.closed_until("2026-12-31").await?;
    for answers in [json!({}), json!({ "write_today": true })] {
        let before = jen.everything().await?;
        let refused = jen.undo(&receipt, answers).await?;
        assert_eq!(
            (&refused["answer"], &refused["why"]),
            (
                &json!("refused"),
                &json!("The books are closed until 2026-12-31. Open them first, then take the first numbers back.")
            )
        );
        assert_eq!(jen.everything().await?, before);
    }
    jen.closed_until("2026-12-19").await?;
    assert_eq!(jen.undo(&receipt, json!({})).await?["answer"], "done");
    jen.done("start.numbers", "start-key-2", start, json!({})).await?;
    assert_eq!(jen.balances([CAPITAL]).await?, [-67_635]);
    Ok(())
}

const DAYS_ARE_SAVED: &str = "Days are saved with these numbers. Take the days back first, last one first.";

/// Rule A in the table "What a saved day locks" in docs/plans/blueprint/steps/step-1.md.
#[laravel::test]
async fn first_numbers_are_open_while_no_day_is_saved(app: Application) -> laravel::Result<()> {
    let day = json!({ "day": "2027-01-18", "drawer_start": "2,700", "drawer_now": "2,700" });
    let tess = json!({ "owed_to_us": [{ "person": "Tess", "amount": "300" }] });
    // What stands before the day, and what is sent after it. The last one is the Undo of what stands.
    for (slug, has_numbers, sent) in [
        ("first-save", false, Some((vec![(DRAWER, "2,700")], json!({})))),
        (
            "same-numbers",
            true,
            Some((vec![(DRAWER, "2,700"), (BOX, "5,830")], json!({}))),
        ),
        ("drawer", true, Some((vec![(DRAWER, "2,800")], json!({})))),
        ("box", true, Some((vec![(DRAWER, "2,700"), (BOX, "5,900")], json!({})))),
        ("person", true, Some((vec![(DRAWER, "2,700")], tess))),
        ("undo", true, None),
    ] {
        let (jen, shop_id) = Business::before_the_start(&app, slug, "The Carinderia", json!({})).await?;
        let start = jen.start_of_the_carinderia(shop_id).await?;
        let mut standing = String::new();
        if has_numbers {
            standing = jen
                .done("start.numbers", "start-key-1", start.clone(), json!({}))
                .await?;
        }
        let closing = with(day.clone(), json!({ "shop": shop_id }));
        let closed = jen.done("day.close", "day-key-1", closing, json!({})).await?;
        let before = jen.everything().await?;
        let request = async || -> laravel::Result<Value> {
            match &sent {
                Some((places, changes)) => {
                    let places = json!({ "places": jen.places(places).await? });
                    let blanks = with(with(start.clone(), places), changes.clone());
                    jen.press("start.numbers", "start-key-2", blanks, json!({})).await
                }
                None => jen.undo(&standing, json!({})).await,
            }
        };
        let refused = request().await?;
        assert_eq!(
            (&refused["answer"], &refused["why"]),
            (&json!("refused"), &json!(DAYS_ARE_SAVED)),
            "{slug}"
        );
        assert_eq!(jen.everything().await?, before, "{slug}");
        assert_eq!(jen.undo(&closed, json!({})).await?["answer"], "done");
        let done = request().await?;
        assert_eq!(done["answer"], "done", "{slug}: {done}");
        jen.assert_the_evenings_fit().await?;
    }
    Ok(())
}

#[laravel::test]
async fn a_name_or_an_account_that_can_not_be_used_is_said_in_words(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let start = jen.start_of_the_carinderia(shop_id).await?;
    let id = jen.id;
    db::query!("UPDATE accounts SET is_active = FALSE WHERE workspace_id = {id} AND account_number = '10120'")
        .update()
        .await?;
    let refused = jen
        .press("start.numbers", "start-key-1", start.clone(), json!({}))
        .await?;
    assert_eq!(
        refused["why"],
        "The account '10120 GCash' of GCash is not active. Activate it first."
    );
    db::query!("UPDATE accounts SET is_active = TRUE WHERE workspace_id = {id}")
        .update()
        .await?;
    db::query!(
        "INSERT INTO parties (id, workspace_id, name, party_type)
         SELECT gen_random_uuid(), {id}, name, 'other' FROM (VALUES ('Tess'), ('TESS')) people(name)"
    )
    .insert()
    .await?;
    let refused = jen.press("start.numbers", "start-key-1", start, json!({})).await?;
    assert_eq!(
        refused["why"],
        "More than one person is called Tess. Choose one from the list."
    );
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
    let ice = "Ice 90 on 2027-01-10 in Cash on Hand is before this first day. Pick an earlier first day, or take that back first.";
    let rice = "Rice 90 on 2027-01-12 in Box at Home is before this first day. Pick an earlier first day, or take that back first.";
    let bank = jen.places(&[(BANK, "45,571")]).await?;
    let a_box = jen.places(&[(BOX, "1")]).await?;
    let not_known = jen.places(&[(BOX, "")]).await?;
    for (changes, why) in [
        (json!({}), Some(ice)),
        (json!({ "first_day": "2027-01-11" }), Some(ice)),
        (json!({ "places": a_box }), Some(rice)),
        (json!({ "places": not_known }), None),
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

    for (key, day, from, why) in [
        (
            "cost-key-3",
            "2027-01-09",
            DRAWER,
            Some("This is before the first day of Cash on Hand, 2027-01-10."),
        ),
        ("cost-key-4", "2027-01-10", BANK, None),
    ] {
        let cost = json!({ "what": "Gas", "day": day, "paid_from": jen.place(from).await? });
        let cost = with(jen.ice(shop_id).await?, cost);
        let given = jen.press("cost.save", key, cost, json!({})).await?;
        assert_eq!(given.get("why").and_then(Value::as_str), why, "{given}");
        assert_eq!(given["answer"], if why.is_some() { "refused" } else { "done" });
    }
    Ok(())
}

#[laravel::test]
async fn no_shop_writes_in_a_place_before_its_first_day(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let trays = jen.save_shop("shop-key-2", shop("Party Trays")).await;
    let numbers = json!({
        "shop": shop_id, "first_day": "2027-01-10", "places": jen.places(&[(GCASH, "1,000")]).await?,
    });
    let first = jen
        .done("start.numbers", "start-key-1", numbers.clone(), json!({}))
        .await?;
    let gcash = jen.place(GCASH).await?;
    let evening = |changes: Value| {
        let evening = json!({ "shop": trays, "day": "2027-01-05", "drawer_start": "0", "drawer_now": "0" });
        with(evening, changes)
    };
    let wallet_in = evening(json!({ "wallet_in": [{ "place": gcash, "amount": "500" }] }));
    let cost = json!({ "shop": trays, "day": "2027-01-05", "what": "Ice", "amount": "90", "paid_from": gcash });
    let not_owed = json!({ "owed_before": { "ana": false } });
    for (action, blanks, answers) in [
        ("day.close", wallet_in.clone(), json!({})),
        (
            "day.close",
            evening(json!({ "paid_out": [{ "what": "Ice", "amount": "90", "from": gcash }] })),
            json!({}),
        ),
        (
            "day.close",
            evening(json!({ "old_debts_paid": [{ "person": "Ana", "amount": "5", "place": gcash }] })),
            not_owed,
        ),
        (
            "day.close",
            evening(json!({ "money_in_no_sale": [{ "why": "owner_put", "amount": "5", "place": gcash }] })),
            json!({}),
        ),
        ("cost.save", cost.clone(), json!({})),
    ] {
        let refused = jen.press(action, "a-key-of-trays", blanks, answers).await?;
        assert_eq!(
            refused["why"], "This is before the first day of GCash, 2027-01-10.",
            "{refused}"
        );
    }
    // A place without a first number takes any day, and GCash takes its own first day.
    let from_the_bank = json!({ "paid_from": jen.place(BANK).await? });
    for (key, blanks) in [
        ("cost-key-1", with(cost.clone(), from_the_bank)),
        ("cost-key-2", with(cost.clone(), json!({ "day": "2027-01-10" }))),
    ] {
        jen.done("cost.save", key, blanks, json!({})).await?;
    }

    // The other order.
    assert_eq!(jen.undo(&first, json!({})).await?["answer"], "done");
    jen.done("cost.save", "cost-key-3", cost, json!({ "another_one": true }))
        .await?;
    let refused = jen.press("start.numbers", "start-key-2", numbers, json!({})).await?;
    assert_eq!(
        refused["why"],
        "Ice 90 on 2027-01-05 in GCash is before this first day. Pick an earlier first day, or take that back first."
    );
    jen.done("day.close", "day-key-1", wallet_in, json!({})).await?;
    Ok(())
}

#[laravel::test]
async fn an_old_bill_is_not_the_same_cost_again(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let tank = with(
        jen.ice(shop_id).await?,
        json!({ "what": "Gas tank", "amount": "1,150" }),
    );
    jen.done("cost.save", "tank-key-1", tank.clone(), json!({})).await?;
    let asked = jen.press("cost.save", "tank-key-2", tank, json!({})).await?;
    assert_eq!(asked["question"], "another_one", "{asked}");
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

/// Rule G in the table "What a saved day locks" in docs/plans/blueprint/steps/step-1.md.
#[laravel::test]
async fn first_numbers_are_for_accounts_that_the_books_have_not_used(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    jen.imported("2027-01-17", BANK, CAPITAL, 45_571).await?;
    jen.imported("2027-01-10", OWED_TO_US, CAPITAL, 12_000).await?;
    jen.imported("2027-01-10", CAPITAL, WE_OWE, 800).await?;
    // It is not before the first day.
    jen.imported("2027-01-18", BOX, CAPITAL, 5).await?;
    let start = jen.start_of_the_carinderia(shop_id).await?;
    let nobody = json!({ "owed_to_us": [], "we_owe": [] });
    let without = async |bank: &str| -> laravel::Result<Value> {
        let places = [(DRAWER, "2,700"), (BOX, "5,830"), (BANK, bank)];
        Ok(with(nobody.clone(), json!({ "places": jen.places(&places).await? })))
    };
    let no_places = json!({ "places": [] });
    for (key, changes, why) in [
        (
            "start-key-1",
            without("45,571").await?,
            Some(
                "Cash in Bank has 45,571.00 in the books already before 2027-01-18. Leave it out of the first numbers.",
            ),
        ),
        (
            "start-key-2",
            with(no_places.clone(), json!({ "we_owe": [] })),
            Some(
                "Accounts Receivable has 12,000.00 in the books already before 2027-01-18. Leave it out of the first numbers.",
            ),
        ),
        (
            "start-key-3",
            with(no_places, json!({ "owed_to_us": [] })),
            Some(
                "Accounts Payable has 800.00 in the books already before 2027-01-18. Leave it out of the first numbers.",
            ),
        ),
        ("start-key-4", without("0").await?, None),
        ("start-key-5", without("").await?, None),
    ] {
        let given = jen
            .press("start.numbers", key, with(start.clone(), changes), json!({}))
            .await?;
        assert_eq!(given.get("why").and_then(Value::as_str), why, "{given}");
        assert_eq!(given["answer"], if why.is_some() { "refused" } else { "done" });
    }
    assert_eq!(jen.balances([DRAWER, BOX, BANK]).await?, [2_700, 5_835, 45_571]);
    Ok(())
}

/// Rule G again: a line that stands unchanged is not asked about.
#[laravel::test]
async fn an_entry_that_comes_later_leaves_the_first_numbers_open(app: Application) -> laravel::Result<()> {
    for (slug, day, debit, credit, amount, in_the_bank) in [
        ("withdrawal", "2027-01-18", CAPITAL, BANK, 500, 45_071),
        ("import", "2027-01-10", BANK, CAPITAL, 1_000, 46_571),
    ] {
        let (jen, shop_id) = Business::before_the_start(&app, slug, "The Carinderia", json!({})).await?;
        let start = jen.start_of_the_carinderia(shop_id).await?;
        jen.done("start.numbers", "start-key-1", start.clone(), json!({}))
            .await?;
        jen.imported(day, debit, credit, amount).await?;
        let changed = async |a_box: &str, bank: &str| -> laravel::Result<Value> {
            let places = [(DRAWER, "2,700"), (BOX, a_box), (GCASH, "13,889"), (BANK, bank)];
            Ok(with(start.clone(), json!({ "places": jen.places(&places).await? })))
        };
        let corrected = changed("5,900", "45,571").await?;
        jen.done("start.numbers", "start-key-2", corrected.clone(), json!({}))
            .await?;
        assert_eq!(jen.balances([BOX, BANK]).await?, [5_900, in_the_bank], "{slug}");

        let again = json!({
            "action": "start.numbers", "version": 1, "repeat_key": "start-key-3", "save": false, "blanks": corrected,
        });
        let look = jen.knock(&jen.owner, again).await.json();
        assert_eq!(
            (&look["answer"], &look["lines"], &look["takes_back"]),
            (&json!("ready"), &json!([]), &json!([])),
            "{slug}: {look}"
        );
        let same = jen.press("start.numbers", "start-key-3", corrected, json!({})).await?;
        assert_eq!(same["receipt"]["records"][0]["entries"], 0, "{slug}: {same}");

        let other_bank = changed("5,900", "45,000").await?;
        let given = jen.press("start.numbers", "start-key-4", other_bank, json!({})).await?;
        let why = (slug == "import").then_some(
            "Cash in Bank has 1,000.00 in the books already before 2027-01-18. Leave it out of the first numbers.",
        );
        assert_eq!(given.get("why").and_then(Value::as_str), why, "{slug}: {given}");
        assert_eq!(given["answer"], if why.is_some() { "refused" } else { "done" });
    }
    Ok(())
}

#[laravel::test]
async fn a_place_with_a_first_number_of_0_is_no_new_drawer(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let (id, cash) = (jen.id, str::uuid());
    db::query!(
        "INSERT INTO financial_accounts (id, workspace_id, account_id, name, account_kind, currency_code)
         SELECT {cash}::uuid, {id}::uuid, a.id, 'Cash', 'cash', 'PHP'
         FROM accounts a WHERE a.workspace_id = {id} AND a.account_number = {DRAWER}"
    )
    .insert()
    .await?;
    let none = json!({ "drawer": false, "box_at_home": false, "gcash": false, "stays_in_drawer": "" });
    let none = with(shop("The Carinderia"), none);
    let first = jen.save_shop("shop-key-1", none.clone()).await;
    let numbers = |shop_id: Uuid, place: Uuid, amount: &str| {
        json!({
            "shop": shop_id, "first_day": "2027-01-18", "places": [{ "place": place, "amount": amount }],
        })
    };
    jen.done("start.numbers", "start-key-1", numbers(first, cash, "0"), json!({}))
        .await?;
    let second = jen.save_shop("shop-key-2", shop("Night Food")).await;
    let drawer: Option<Uuid> = db::query!("SELECT drawer_place_id FROM shops WHERE id = {second}")
        .scalar()
        .await?;
    let drawer = drawer.expect("a drawer");
    assert_ne!(drawer, cash);
    jen.done(
        "start.numbers",
        "start-key-2",
        numbers(second, drawer, "2,000"),
        json!({}),
    )
    .await?;
    assert_eq!(jen.balances([DRAWER, "10101"]).await?, [0, 2_000]);

    // Its own shop gets another drawer too.
    jen.save_shop("shop-key-3", with(none, json!({ "shop": first, "drawer": true })))
        .await;
    let drawer: Option<Uuid> = db::query!("SELECT drawer_place_id FROM shops WHERE id = {first}")
        .scalar()
        .await?;
    assert_eq!(drawer, Some(jen.place("10102").await?));
    Ok(())
}

/// Rule H in the table "What a saved day locks" in docs/plans/blueprint/steps/step-1.md.
#[laravel::test]
async fn first_numbers_are_only_for_places_that_hold_money(app: Application) -> laravel::Result<()> {
    for (kind, why) in [
        ("bank", None),
        ("cash", None),
        ("ewallet", None),
        (
            "credit_card",
            Some("BPI Credit Card is a debt, not a place of money. Leave it out."),
        ),
        (
            "other",
            Some("BPI Credit Card is not cash, a wallet or a bank account. Leave it out."),
        ),
    ] {
        let slug = if kind == "credit_card" { "card" } else { kind };
        let (jen, shop_id) = Business::before_the_start(&app, slug, "The Carinderia", json!({})).await?;
        let place = jen.place_of_kind(kind, "BPI Credit Card").await?;
        let start = json!({
            "shop": shop_id, "first_day": "2027-01-18", "places": [{ "place": place, "amount": "5,000" }],
        });
        let given = jen.press("start.numbers", "start-key-1", start, json!({})).await?;
        assert_eq!(given.get("why").and_then(Value::as_str), why, "{kind}: {given}");
        assert_eq!(given["answer"], if why.is_some() { "refused" } else { "done" });
    }
    Ok(())
}

#[laravel::test]
async fn a_hand_made_account_for_deposits_stays_the_one(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    jen.liability("29901", "Customer Deposits").await?;
    let lorna = json!({
        "shop": shop_id, "first_day": "2027-01-18", "deposits": [{ "person": "Lorna", "amount": "1,000" }],
    });
    jen.done("start.numbers", "start-key-1", lorna, json!({})).await?;
    let id = jen.id;
    db::query!("UPDATE accounts SET name = 'Advance Payments' WHERE workspace_id = {id} AND account_number = '29901'")
        .update()
        .await?;
    let evening = json!({
        "shop": shop_id, "day": "2027-01-18", "drawer_start": "0", "drawer_now": "500",
        "money_in_no_sale": [{ "why": "deposit", "amount": "500", "person": "Lorna" }],
    });
    jen.done("day.close", "day-key-1", evening, json!({})).await?;
    assert_eq!(jen.balances(["29901"]).await?, [-1_500]);
    let named: Option<i64> = db::query!(
        "SELECT COUNT(*) FROM accounts
         WHERE workspace_id = {id} AND name IN ('Customer Deposits', 'Advance Payments')"
    )
    .scalar()
    .await?;
    assert_eq!(named, Some(1));
    Ok(())
}
