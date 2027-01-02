//! "Fix the day", "We were closed", and one day in simple numbers.

use app::actions::day_show::RowKind;
use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use report_snapshot::{ReportSnapshot, amount};
use serde_json::{Value, json};
use shop::{Business, with};

#[path = "support/act_page.rs"]
mod act_page;
#[path = "support/evening.rs"]
mod evening;
#[path = "support/report_snapshot.rs"]
mod report_snapshot;
#[path = "support/shop.rs"]
mod shop;
#[path = "support/undo.rs"]
mod undo;

const DRAWER: &str = "10100";
const BOX: &str = "10110";
const GCASH: &str = "10120";
const OWED_TO_US: &str = "11000";
const CAPITAL: &str = "30100";
const SOLD: &str = "40100";
const COST_OF_FOOD: &str = "50100";
const COSTS: &str = "60100";

const MONDAY: &str = "2027-01-18";
const NEWER_DAY: &str = "Something newer changed this day. Take that back first.";
const NOTHING_IS_DIFFERENT: &str = "Nothing is different. The day stays as it is saved.";

/// The Carinderia after its evening of January 18, with the receipt of the closing.
async fn closed(app: &Application) -> laravel::Result<(Business, Uuid, String)> {
    let (jen, shop_id) = Business::carinderia_with_numbers(app, "carinderia").await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    let receipt = jen.done("day.close", "day-key-1", evening, json!({})).await?;
    Ok((jen, shop_id, receipt))
}

fn of_monday(shop_id: Uuid, changes: Value) -> Value {
    with(json!({ "shop": shop_id, "day": MONDAY }), changes)
}

/// What `day.show` says about a day. It writes nothing.
async fn show(jen: &Business, shop_id: Uuid, day: &str) -> laravel::Result<Value> {
    let before = jen.everything().await?;
    let body = json!({
        "action": "day.show", "version": 1, "repeat_key": "show-key-1", "save": false,
        "blanks": { "shop": shop_id, "day": day },
    });
    let shown = jen.knock(&jen.owner, body).await;
    shown.assert_status(200);
    let shown = shown.json();
    assert_eq!(shown["answer"], "shown", "{shown}");
    assert_eq!(jen.everything().await?, before);
    Ok(shown)
}

/// The ID of the line with these words, or of this person.
fn line(shown: &Value, list: &str, name: &str) -> Value {
    let mut lines = shown["numbers"][list].as_array().expect("lines").iter();
    let line = lines.find(|line| line["what"] == name || line["person"]["name"] == name);
    line.unwrap_or_else(|| panic!("no {name} in {shown}"))["line"].clone()
}

/// What the answer of the door says to the person.
fn said(answer: &Value) -> &str {
    let words = answer.get("why").or(answer.get("words"));
    let words = words.or(answer.get("blanks").and_then(|blanks| blanks[0].get("why")));
    words.and_then(Value::as_str).unwrap_or("")
}

/// Looks at a fix, and gives the card.
async fn card(jen: &Business, blanks: &Value, answers: Value) -> Value {
    let body = json!({
        "action": "day.fix", "version": 1, "repeat_key": "look-key-1", "save": false, "blanks": blanks,
        "answers": answers,
    });
    jen.knock(&jen.owner, body).await.json()
}

fn debits(lines: &Value) -> Decimal {
    let lines = lines.as_array().expect("lines").iter();
    lines
        .filter(|line| line["side"] == "debit")
        .map(|line| amount(&line["amount"]))
        .sum()
}

/// Every account with what it holds.
async fn accounts(jen: &Business) -> laravel::Result<Vec<(String, Decimal)>> {
    let id = jen.id;
    db::query!(
        "SELECT a.account_number, SUM(l.debit - l.credit) FROM journal_lines l
         JOIN accounts a ON a.id = l.account_id
         WHERE l.workspace_id = {id}
         GROUP BY a.account_number
         HAVING SUM(l.debit - l.credit) <> 0
         ORDER BY 1"
    )
    .select_as()
    .await
}

async fn undone(jen: &Business, receipt: &str) -> laravel::Result<()> {
    let answer = jen.undo(receipt, json!({})).await?;
    assert_eq!(answer["answer"], "done", "{answer}");
    jen.assert_the_evenings_fit().await
}

#[laravel::test]
async fn the_market_was_1400(app: Application) -> laravel::Result<()> {
    let (jen, shop_id, _) = closed(&app).await?;
    let market = line(&show(&jen, shop_id, MONDAY).await?, "costs", "Market");
    let fix = of_monday(shop_id, json!({ "paid_out": [{ "line": market, "amount": "1,400" }] }));
    let look = card(&jen, &fix, json!({})).await;
    assert_eq!(look["answer"], "ready", "{look}");
    for (number, was, will_be) in [
        ("sold", "3850", "3750"),
        ("paid_out", "2090", "1990"),
        ("drawer_now", "3270", "3270"),
    ] {
        assert_eq!(
            (&look["was"][number], &look["will_be"][number]),
            (&json!(was), &json!(will_be))
        );
    }
    assert_eq!(debits(&look["takes_back"]), Decimal::from(3_850 + 2_090));
    assert_eq!(debits(&look["lines"]), Decimal::from(3_750 + 1_990));

    let [entries, _, _, receipts, ..] = jen.everything().await?;
    jen.done("day.fix", "fix-key-1", fix, json!({})).await?;
    let [entries_now, _, _, receipts_now, ..] = jen.everything().await?;
    assert_eq!((entries_now - entries, receipts_now - receipts), (4, 1));
    assert_eq!(
        jen.balances([SOLD, COST_OF_FOOD, DRAWER, BOX]).await?,
        [-3_750, 1_400, 2_700, 6_400]
    );
    let id = jen.id;
    let states: Vec<(String, i32)> =
        db::query!("SELECT state, rev FROM sales WHERE workspace_id = {id} AND kind = 'day_total' ORDER BY rev")
            .select_as()
            .await?;
    assert_eq!(states, [("replaced".to_string(), 1), ("counted".to_string(), 2)]);
    Ok(())
}

#[laravel::test]
async fn a_sale_after_the_total(app: Application) -> laravel::Result<()> {
    let (jen, shop_id, _) = closed(&app).await?;
    let plate = |is_inside| of_monday(shop_id, json!({ "sale_after": "120", "is_inside": is_inside }));
    let inside = jen.press("day.fix", "fix-key-1", plate(true), json!({})).await?;
    assert_eq!(
        (&inside["answer"], said(&inside)),
        (&json!("refused"), NOTHING_IS_DIFFERENT)
    );

    let [entries, ..] = jen.everything().await?;
    jen.done("day.fix", "fix-key-2", plate(false), json!({})).await?;
    let shown = show(&jen, shop_id, MONDAY).await?;
    for (number, expected) in [
        ("drawer_now", "3390"),
        ("stays_for_tomorrow", "2820"),
        ("sold", "3970"),
        ("to_box", "570"),
    ] {
        assert_eq!(shown["numbers"][number], expected, "{number}");
    }
    assert_eq!(jen.everything().await?[0] - entries, 2);
    assert_eq!(jen.balances([DRAWER, BOX, SOLD]).await?, [2_820, 6_400, -3_970]);
    Ok(())
}

#[laravel::test]
async fn the_morning_ice_was_100(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let ice_receipt = jen
        .done("cost.save", "ice-key-1", jen.ice(shop_id).await?, json!({}))
        .await?;
    let mut evening = jen.evening_of_the_carinderia(shop_id).await?;
    evening["paid_out"].as_array_mut().expect("lines").pop();
    let day = jen.done("day.close", "day-key-1", evening, json!({})).await?;
    let before = accounts(&jen).await?;

    let shown = show(&jen, shop_id, MONDAY).await?;
    let ice = line(&shown, "costs", "Ice");
    let elsewhere = json!({ "paid_out": [{ "line": ice, "from": jen.place(BOX).await? }] });
    let refused = jen
        .press("day.fix", "fix-key-1", of_monday(shop_id, elsewhere), json!({}))
        .await?;
    assert_eq!(refused["answer"], "refused", "{refused}");

    let fix_ice = |amount: &str| of_monday(shop_id, json!({ "paid_out": [{ "line": ice, "amount": amount }] }));
    let fix = jen.done("day.fix", "fix-key-2", fix_ice("100"), json!({})).await?;
    assert_eq!(jen.balances([COSTS, SOLD, DRAWER]).await?, [100, -3_860, 2_700]);
    // It is the same row, in its next version.
    let id = jen.id;
    let costs: Vec<(Decimal, i32, String)> =
        db::query!("SELECT total, rev, state FROM costs WHERE workspace_id = {id} AND what = 'Ice'")
            .select_as()
            .await?;
    assert_eq!(costs, [(Decimal::from(100), 2, "counted".to_string())]);
    let refused = jen.undo(&ice_receipt, json!({})).await?;
    assert_eq!(
        said(&refused),
        "Something newer changed this cost. Take that back first."
    );

    undone(&jen, &fix).await?;
    assert_eq!(accounts(&jen).await?, before);
    assert_eq!(show(&jen, shop_id, MONDAY).await?["numbers"], shown["numbers"]);

    // The ice was never bought.
    let fix = jen.done("day.fix", "fix-key-3", fix_ice("0"), json!({})).await?;
    assert_eq!(jen.balances([COSTS, SOLD, DRAWER]).await?, [0, -3_760, 2_700]);
    undone(&jen, &fix).await?;
    assert_eq!(accounts(&jen).await?, before);

    // After the last Undo the older receipts can be taken back again.
    undone(&jen, &day).await?;
    undone(&jen, &ice_receipt).await?;
    assert_eq!(jen.balances([COSTS, SOLD, DRAWER]).await?, [0, 0, 2_700]);
    Ok(())
}

#[laravel::test]
async fn undo_of_a_fix_brings_back_the_day_before_it(app: Application) -> laravel::Result<()> {
    let (jen, shop_id, day) = closed(&app).await?;
    let (before, shown) = (accounts(&jen).await?, show(&jen, shop_id, MONDAY).await?);
    assert_eq!(shown["numbers"]["sold"], "3850");
    let market = line(&shown, "costs", "Market");
    let fix = |amount: &str| of_monday(shop_id, json!({ "paid_out": [{ "line": market, "amount": amount }] }));
    let first = jen.done("day.fix", "fix-key-1", fix("1,400"), json!({})).await?;
    let (after_first, shown_first) = (accounts(&jen).await?, show(&jen, shop_id, MONDAY).await?);
    let second = of_monday(shop_id, json!({ "drawer_now": "3,300", "i_took": "350" }));
    let second = jen.done("day.fix", "fix-key-2", second, json!({})).await?;
    for older in [&first, &day] {
        let refused = jen.undo(older, json!({})).await?;
        assert_eq!((&refused["answer"], said(&refused)), (&json!("refused"), NEWER_DAY));
    }

    undone(&jen, &second).await?;
    assert_eq!(accounts(&jen).await?, after_first);
    assert_eq!(show(&jen, shop_id, MONDAY).await?, shown_first);
    undone(&jen, &first).await?;
    assert_eq!(accounts(&jen).await?, before);
    assert_eq!(show(&jen, shop_id, MONDAY).await?, shown);
    undone(&jen, &day).await?;
    assert_eq!(jen.balances([DRAWER, SOLD, OWED_TO_US]).await?, [2_700, 0, 795]);
    Ok(())
}

/// Each change runs the whole evening again, and its Undo brings every account and every number back.
#[laravel::test]
async fn every_line_can_be_fixed(app: Application) -> laravel::Result<()> {
    let (jen, shop_id, _) = closed(&app).await?;
    let (before, shown) = (accounts(&jen).await?, show(&jen, shop_id, MONDAY).await?);
    let (helper, ice) = (line(&shown, "costs", "Helper"), line(&shown, "costs", "Ice"));
    let (dodong, tess) = (
        line(&shown, "not_paid", "Dodong"),
        line(&shown, "old_debts_paid", "Tess"),
    );
    let gcash = jen.place(GCASH).await?;
    let owed = json!({ "owed_before": { "romy": true } });
    let table = [
        (
            json!({ "drawer_now": "3,370" }),
            json!({}),
            [3_950, 2_700, 6_500, 14_669, 905],
        ),
        (
            json!({ "stays_for_tomorrow": "2,000" }),
            json!({}),
            [3_850, 2_000, 7_100, 14_669, 905],
        ),
        (
            json!({ "i_took": "400" }),
            json!({}),
            [3_950, 2_700, 6_400, 14_669, 905],
        ),
        (
            json!({ "said_total": "3,800" }),
            json!({}),
            [3_800, 2_700, 6_400, 14_669, 905],
        ),
        (
            json!({ "wallet_in": [{ "place": gcash, "amount": "880" }] }),
            json!({}),
            [3_950, 2_700, 6_400, 14_769, 905],
        ),
        (
            json!({ "paid_out": [{ "line": helper, "amount": "0" }] }),
            json!({}),
            [3_350, 2_700, 6_400, 14_669, 905],
        ),
        (
            json!({ "paid_out": [{ "line": ice, "from": gcash }] }),
            json!({}),
            [3_760, 2_700, 6_400, 14_579, 905],
        ),
        (
            json!({ "paid_out": [{ "what": "Rice", "amount": "60" }] }),
            json!({}),
            [3_910, 2_700, 6_400, 14_669, 905],
        ),
        (
            json!({ "not_paid": [{ "line": dodong, "amount": "0" }] }),
            json!({}),
            [3_590, 2_700, 6_400, 14_669, 645],
        ),
        (
            json!({ "not_paid": [{ "line": dodong, "person": "Lito" }] }),
            json!({}),
            [3_850, 2_700, 6_400, 14_669, 905],
        ),
        (
            json!({ "old_debts_paid": [{ "line": tess, "amount": "100" }] }),
            json!({}),
            [3_900, 2_700, 6_400, 14_669, 955],
        ),
        (
            json!({ "old_debts_paid": [{ "person": "Romy", "amount": "150" }] }),
            owed,
            [3_700, 2_700, 6_400, 14_669, 905],
        ),
        (
            json!({ "money_in_no_sale": [{ "why": "owner_put", "amount": "200" }] }),
            json!({}),
            [3_650, 2_700, 6_400, 14_669, 905],
        ),
        (
            json!({ "money_in_no_sale": [{ "why": "deposit", "person": "Lito", "amount": "200", "place": gcash }] }),
            json!({}),
            [3_650, 2_700, 6_400, 14_669, 905],
        ),
    ];
    for (position, (changes, answers, [sold, drawer, at_home, wallet, owed])) in table.into_iter().enumerate() {
        let key = format!("fix-key-{position}");
        let fix = jen
            .done("day.fix", &key, of_monday(shop_id, changes.clone()), answers)
            .await?;
        assert_eq!(
            jen.balances([SOLD, DRAWER, BOX, GCASH, OWED_TO_US]).await?,
            [-sold, drawer, at_home, wallet, owed],
            "{changes}"
        );
        undone(&jen, &fix).await?;
        assert_eq!(accounts(&jen).await?, before, "{changes}");
        assert_eq!(show(&jen, shop_id, MONDAY).await?, shown, "{changes}");
    }
    Ok(())
}

/// A debt from before that a fix leaves alone keeps its row, and one that changes is written again.
#[laravel::test]
async fn a_debt_from_before_is_fixed_with_its_payment(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let romy = json!({ "old_debts_paid": [{ "person": "Romy", "amount": "150" }] });
    let evening = with(jen.evening_of_the_carinderia(shop_id).await?, romy);
    jen.done(
        "day.close",
        "day-key-1",
        evening,
        json!({ "owed_before": { "romy": true } }),
    )
    .await?;
    let (before, shown) = (accounts(&jen).await?, show(&jen, shop_id, MONDAY).await?);
    let capital = jen.balances([CAPITAL]).await?[0];
    let (romy, market) = (line(&shown, "old_debts_paid", "Romy"), line(&shown, "costs", "Market"));
    let id = jen.id;
    for (changes, sold, owner, debts) in [
        (
            json!({ "paid_out": [{ "line": market, "amount": "1,400" }] }),
            3_750,
            0,
            1,
        ),
        (
            json!({ "old_debts_paid": [{ "line": romy, "amount": "200" }] }),
            3_800,
            -50,
            2,
        ),
        (
            json!({ "old_debts_paid": [{ "line": romy, "amount": "0" }] }),
            4_000,
            150,
            3,
        ),
    ] {
        let key = format!("fix-key-{debts}");
        let fix = jen
            .done("day.fix", &key, of_monday(shop_id, changes.clone()), json!({}))
            .await?;
        assert_eq!(
            jen.balances([SOLD, CAPITAL, OWED_TO_US]).await?,
            [-sold, capital + owner, 1_055],
            "{changes}"
        );
        undone(&jen, &fix).await?;
        assert_eq!(accounts(&jen).await?, before, "{changes}");
        assert_eq!(show(&jen, shop_id, MONDAY).await?, shown, "{changes}");
        let counted: Option<i64> = db::query!(
            "SELECT COUNT(*) FROM sales
             WHERE workspace_id = {id} AND kind = 'old_debt' AND shop_day_id IS NOT NULL AND state = 'counted'"
        )
        .scalar()
        .await?;
        assert_eq!(counted, Some(1), "{changes}");
    }
    Ok(())
}

/// Rule 1 of the table "What day.fix answers" in docs/plans/blueprint/steps/step-1.md.
#[laravel::test]
async fn a_fix_with_later_days_leaves_the_drawer(app: Application) -> laravel::Result<()> {
    let (jen, shop_id, _) = closed(&app).await?;
    let stays = json!({ "stays_for_tomorrow": "2,600" });
    let moved = jen
        .done("day.fix", "fix-key-1", of_monday(shop_id, stays), json!({}))
        .await?;
    let tuesday = json!({ "shop": shop_id, "day": "2027-01-19", "drawer_now": "2,600" });
    let tuesday = jen.done("day.close", "day-key-2", tuesday, json!({})).await?;
    let open = "This changes what stays in the drawer, and later days are saved. Take the later days back first, the last one \
                first: 2027-01-19.";
    let in_closed_books = "This changes what stays in the drawer, and later days are saved. The books are closed until \
                           2027-01-19. Open them first, then take the later days back, the last one first: 2027-01-19.";
    let market = line(&show(&jen, shop_id, MONDAY).await?, "costs", "Market");
    for (position, (changes, closed_until, why)) in [
        (json!({ "stays_for_tomorrow": "2,500" }), "2026-12-31", open),
        (json!({ "sale_after": "120", "is_inside": false }), "2026-12-31", open),
        (json!({ "stays_for_tomorrow": "2,500" }), "2027-01-19", in_closed_books),
        (json!({ "drawer_now": "3,300" }), "2026-12-31", ""),
        (
            json!({ "paid_out": [{ "line": market, "amount": "1,450" }] }),
            "2026-12-31",
            "",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        jen.closed_until(closed_until).await?;
        let key = format!("later-key-{position}");
        let answer = jen
            .press("day.fix", &key, of_monday(shop_id, changes.clone()), json!({}))
            .await?;
        assert_eq!(said(&answer), why, "{changes}");
        if why.is_empty() {
            let receipt = answer["receipt"]["id"].as_str().expect("a receipt");
            undone(&jen, receipt).await?;
        }
    }
    assert_eq!(said(&jen.undo(&moved, json!({})).await?), open);
    undone(&jen, &tuesday).await?;
    undone(&jen, &moved).await?;
    assert_eq!(jen.balances([DRAWER, BOX]).await?, [2_700, 6_400]);
    Ok(())
}

/// The rows of "What day.fix answers" that write nothing.
#[laravel::test]
async fn a_fix_that_can_not_be_writes_nothing(app: Application) -> laravel::Result<()> {
    let (jen, shop_id, _) = closed(&app).await?;
    let shown = show(&jen, shop_id, MONDAY).await?;
    let (market, dodong) = (line(&shown, "costs", "Market"), line(&shown, "not_paid", "Dodong"));
    let gcash = jen.place(GCASH).await?;
    for (position, (changes, answer, why)) in [
        (json!({}), "refused", NOTHING_IS_DIFFERENT),
        (json!({ "drawer_now": "3,270" }), "refused", NOTHING_IS_DIFFERENT),
        (json!({ "paid_out": [{ "line": market, "amount": "1,500" }] }), "refused", NOTHING_IS_DIFFERENT),
        (json!({ "day": "2027-01-19" }), "refused", "This day is not saved yet, so there is nothing to fix."),
        (
            json!({ "not_paid": [{ "line": market, "amount": "10" }] }),
            "refused",
            "This line is not in the saved day any more. Look at the day again.",
        ),
        (
            json!({ "not_paid": [{ "line": dodong, "amount": "10" }, { "line": dodong, "amount": "20" }] }),
            "needs_blank",
            "Write each line once.",
        ),
        (json!({ "paid_out": [{ "what": "Rice" }] }), "needs_blank", "A new line needs all its blanks."),
        (
            json!({ "paid_out": [{ "what": "Rice", "amount": "0" }] }),
            "needs_blank",
            "Write an amount above zero, or leave the line out.",
        ),
        (
            json!({ "wallet_in": [{ "place": gcash, "amount": "1" }, { "place": gcash, "amount": "2" }] }),
            "needs_blank",
            "Write each place once.",
        ),
        (json!({ "sale_after": "120" }), "needs_blank", "Is this sale in the total already?"),
        (
            json!({ "sale_after": "120", "is_inside": false, "drawer_now": "3,390" }),
            "needs_blank",
            "Write the sale or the new numbers, not both.",
        ),
        (
            json!({ "money_in_no_sale": [{ "why": "deposit", "amount": "10" }] }),
            "needs_blank",
            "Name the person for a deposit and for borrowed money, and nobody for money of the owner.",
        ),
        (
            json!({ "paid_out": [{ "what": "ice", "amount": "90" }] }),
            "question",
            "ice 90 is saved for 2027-01-18 already. Is this another one? If not, leave it out.",
        ),
        (
            json!({ "old_debts_paid": [{ "person": "Dodong", "amount": "10" }] }),
            "refused",
            "Dodong is in 'not paid' and in 'paid an old debt' today. What they bought and paid today is a normal sale. \
             Write only what they still owe, or only what they paid of their old debt.",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let key = format!("fix-key-{position}");
        let given = jen
            .press("day.fix", &key, of_monday(shop_id, changes.clone()), json!({}))
            .await?;
        assert_eq!((given["answer"].as_str(), said(&given)), (Some(answer), why), "{changes}");
    }
    Ok(())
}

#[laravel::test]
async fn a_debt_that_was_paid_later_stays(app: Application) -> laravel::Result<()> {
    let (jen, shop_id, _) = closed(&app).await?;
    let dodong = line(&show(&jen, shop_id, MONDAY).await?, "not_paid", "Dodong");
    let tuesday = json!({
        "shop": shop_id, "day": "2027-01-19", "drawer_now": "2,960",
        "old_debts_paid": [{ "person": "Dodong", "amount": "260" }],
    });
    jen.done("day.close", "day-key-2", tuesday, json!({})).await?;
    let less = json!({ "not_paid": [{ "line": dodong, "amount": "200" }] });
    let refused = jen
        .press("day.fix", "fix-key-1", of_monday(shop_id, less), json!({}))
        .await?;
    assert_eq!(
        said(&refused),
        "Dodong paid this debt already. Take back the day of the payment first."
    );
    Ok(())
}

#[laravel::test]
async fn a_cost_of_a_saved_day_points_to_the_fix(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let ice = jen
        .done("cost.save", "ice-key-1", jen.ice(shop_id).await?, json!({}))
        .await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    jen.done("day.close", "day-key-1", evening, json!({ "another_one": true }))
        .await?;
    let late = with(jen.ice(shop_id).await?, json!({ "what": "Rice" }));
    let late = jen.press("cost.save", "rice-key-1", late, json!({})).await?;
    for refused in [late, jen.undo(&ice, json!({})).await?] {
        assert_eq!(refused["answer"], "refused", "{refused}");
        assert_eq!(refused["fix_day"], json!({ "shop": shop_id, "day": MONDAY }));
    }
    Ok(())
}

#[laravel::test]
async fn a_fix_in_a_closed_month_keeps_the_tax_day(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::before_the_start(&app, "carinderia", "The Carinderia", json!({})).await?;
    jen.today_is(MONDAY)?;
    let id = jen.id;
    db::query!("UPDATE workspaces SET tax_id = '123-456-789-00000', country_code = 'PH' WHERE id = {id}")
        .update()
        .await?;
    let december = with(
        jen.evening_of_the_carinderia(shop_id).await?,
        json!({ "day": "2026-12-31", "drawer_start": "2,700", "drawer_now": "3,120", "old_debts_paid": [] }),
    );
    jen.done("day.close", "day-key-1", december, json!({})).await?;
    jen.closed_until("2026-12-31").await?;
    let bases = async || {
        let mut bases = Vec::new();
        for [from, to] in [["2026-10-01", "2026-12-31"], ["2027-01-01", "2027-03-31"]] {
            let report = ReportSnapshot::read(id, jen.owner.id as i64, from, to).await?;
            let sources = report.tax_summary["income_sources"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            bases.push(
                sources
                    .iter()
                    .map(|source| amount(&source["gross_amount"]))
                    .sum::<Decimal>(),
            );
        }
        Ok::<_, laravel::Error>(bases)
    };
    assert_eq!(bases().await?, [3_850, 0].map(Decimal::from));
    let before = accounts(&jen).await?;

    let fix = json!({ "shop": shop_id, "day": "2026-12-31", "drawer_now": "3,220" });
    let same = with(fix.clone(), json!({ "drawer_now": "3,120" }));
    assert_eq!(
        said(&jen.press("day.fix", "fix-key-0", same, json!({})).await?),
        NOTHING_IS_DIFFERENT
    );
    let asked = jen.press("day.fix", "fix-key-1", fix.clone(), json!({})).await?;
    let question = "The books are closed until 2026-12-31. Write this today, 2027-01-18? It still counts for tax on \
                    2026-12-31.";
    assert_eq!((&asked["answer"], said(&asked)), (&json!("question"), question));
    let receipt = jen
        .done("day.fix", "fix-key-1", fix, json!({ "write_today": true }))
        .await?;
    assert_eq!(bases().await?, [3_950, 0].map(Decimal::from));
    let entries: Vec<(bool, Decimal, String, String)> = db::query!(
        "SELECT e.takes_back, SUM(l.credit), h.entry_date::text, h.tax_day::text FROM entry_sources e
         JOIN journal_headers h ON h.id = e.journal_id
         JOIN journal_lines l ON l.journal_header_id = h.id
         WHERE e.workspace_id = {id} AND e.receipt_id = {receipt}::text::uuid
         GROUP BY e.id, e.takes_back, h.entry_date, h.tax_day
         ORDER BY e.takes_back DESC, 2 DESC"
    )
    .select_as()
    .await?;
    let on_monday = |takes_back, amount: i64| {
        (
            takes_back,
            Decimal::from(amount),
            MONDAY.to_string(),
            "2026-12-31".to_string(),
        )
    };
    // The box gets 100 more too.
    assert_eq!(
        entries,
        [
            on_monday(true, 3_850),
            on_monday(true, 420),
            on_monday(false, 3_950),
            on_monday(false, 520)
        ]
    );

    // The entries of the fix are in the open month, so its Undo asks nothing.
    undone(&jen, &receipt).await?;
    assert_eq!(accounts(&jen).await?, before);
    assert_eq!(bases().await?, [3_850, 0].map(Decimal::from));

    // The entries of this one are in the month that is closed after it.
    jen.closed_until("2026-11-30").await?;
    let rice = json!({
        "shop": shop_id, "day": "2026-12-31", "paid_out": [{ "what": "Rice", "amount": "60" }],
    });
    let in_december = jen.done("day.fix", "fix-key-2", rice, json!({})).await?;
    jen.closed_until("2026-12-31").await?;
    let asked = jen.undo(&in_december, json!({})).await?;
    assert_eq!(asked["answer"], "question", "{asked}");
    let done = jen.undo(&in_december, json!({ "write_today": true })).await?;
    assert_eq!(done["answer"], "done", "{done}");
    jen.assert_the_evenings_fit().await?;
    assert_eq!(accounts(&jen).await?, before);
    Ok(())
}

async fn state_of(jen: &Business, day: &str) -> laravel::Result<Option<String>> {
    let id = jen.id;
    db::query!("SELECT state FROM shop_days WHERE workspace_id = {id} AND day = {day}::text::date")
        .scalar()
        .await
}

fn rest(shop_id: Uuid, day: &str, how_often: &str) -> Value {
    json!({ "shop": shop_id, "day": day, "how_often": how_often })
}

#[laravel::test]
async fn we_were_closed_today(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let [entries, ..] = jen.everything().await?;
    let receipt = jen
        .done("day.rest", "rest-key-1", rest(shop_id, MONDAY, "once"), json!({}))
        .await?;
    assert_eq!(jen.everything().await?[0], entries);
    assert_eq!(show(&jen, shop_id, MONDAY).await?["state"], "rest");
    let again = jen
        .press("day.rest", "rest-key-2", rest(shop_id, MONDAY, "once"), json!({}))
        .await?;
    assert_eq!(said(&again), "2027-01-18 is a rest day already.");
    let refused = jen.undo(&receipt, json!({})).await?;
    assert_eq!(
        said(&refused),
        "A rest day is not taken back. Close the day, or change the open days of the shop."
    );

    // A cost of that day makes it an open day again, and a closing wins over a rest day.
    jen.done("cost.save", "ice-key-1", jen.ice(shop_id).await?, json!({}))
        .await?;
    assert_eq!(state_of(&jen, MONDAY).await?.as_deref(), Some("open"));
    let tuesday = "2027-01-19";
    jen.done("day.rest", "rest-key-3", rest(shop_id, tuesday, "once"), json!({}))
        .await?;
    let closing = json!({ "shop": shop_id, "day": tuesday, "drawer_now": "2,610" });
    jen.done("day.close", "day-key-1", closing, json!({})).await?;
    assert_eq!(state_of(&jen, tuesday).await?.as_deref(), Some("saved"));
    Ok(())
}

#[laravel::test]
async fn a_closed_sunday_is_never_missing(app: Application) -> laravel::Result<()> {
    let every_day = json!({ "open_days": "1234567" });
    let (jen, shop_id) = Business::before_the_start(&app, "carinderia", "The Carinderia", every_day).await?;
    jen.today_is("2027-01-26")?;
    let start = with(
        jen.start_of_the_carinderia(shop_id).await?,
        json!({ "first_day": "2027-01-15" }),
    );
    jen.done("start.numbers", "start-key-1", start, json!({})).await?;
    let missing = async || {
        let body = json!({
            "action": "day.close", "version": 1, "repeat_key": "look-key-1", "save": false,
            "blanks": { "shop": shop_id, "day": "2027-01-25", "drawer_now": "2,700" },
        });
        let look = jen.knock(&jen.owner, body).await.json();
        assert_eq!(look["answer"], "ready", "{look}");
        let days = look["open_days_before"].as_array().expect("days").clone();
        days.iter()
            .map(|day| day.as_str().expect("a day")[8..].to_string())
            .collect::<Vec<_>>()
            .join(" ")
    };
    // The days before the first day are never in the list.
    assert_eq!(missing().await, "15 16 17 18 19 20 21 22 23 24");
    for (key, day, how_often, left) in [
        ("rest-key-1", "2027-01-20", "once", "15 16 17 18 19 21 22 23 24"),
        ("rest-key-2", "2027-01-17", "every_week", "15 16 18 19 21 22 23"),
    ] {
        jen.done("day.rest", key, rest(shop_id, day, how_often), json!({}))
            .await?;
        assert_eq!(missing().await, left, "{day} {how_often}");
    }
    for day in ["2027-01-17", "2027-01-24"] {
        assert_eq!(show(&jen, shop_id, day).await?["state"], "rest", "{day}");
    }
    Ok(())
}

#[laravel::test]
async fn a_day_with_money_can_not_be_a_rest_day(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let ice = jen
        .done("cost.save", "ice-key-1", jen.ice(shop_id).await?, json!({}))
        .await?;
    let monday = rest(shop_id, MONDAY, "once");
    let refused = jen.press("day.rest", "rest-key-1", monday.clone(), json!({})).await?;
    assert_eq!(
        said(&refused),
        "Ice 90 is saved for 2027-01-18, so it is not a rest day."
    );
    undone(&jen, &ice).await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    let day = jen.done("day.close", "day-key-1", evening, json!({})).await?;
    let refused = jen.press("day.rest", "rest-key-1", monday.clone(), json!({})).await?;
    assert_eq!(said(&refused), "2027-01-18 is saved, so it is not a rest day.");
    assert_eq!(refused["receipt"]["id"], json!(day));
    for (day, why) in [
        ("2027-01-21", "This day is after today."),
        ("1999-12-31", "This day is too long ago. Check the year."),
        (
            "2027-01-17",
            "The first day of this shop is 2027-01-18. Choose that day or a later one.",
        ),
    ] {
        let refused = jen
            .press("day.rest", "rest-key-2", rest(shop_id, day, "once"), json!({}))
            .await?;
        assert_eq!(said(&refused), why, "{day}");
    }
    undone(&jen, &day).await?;
    jen.done("day.rest", "rest-key-3", monday, json!({})).await?;

    let one_day =
        json!({ "open_days": "2", "drawer": false, "box_at_home": false, "gcash": false, "stays_in_drawer": "" });
    let small = jen.save_shop("shop-key-2", with(shop::shop("Small"), one_day)).await;
    let refused = jen
        .press(
            "day.rest",
            "rest-key-4",
            rest(small, "2027-01-19", "every_week"),
            json!({}),
        )
        .await?;
    assert_eq!(said(&refused), "A shop is open on at least one day of the week.");
    Ok(())
}

#[laravel::test]
async fn one_day_never_says_profit(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    jen.done("cost.save", "ice-key-1", jen.ice(shop_id).await?, json!({}))
        .await?;
    let open = show(&jen, shop_id, MONDAY).await?;
    assert_eq!((&open["state"], &open["numbers"]), (&json!("open"), &Value::Null));
    assert_eq!(open["other_costs"], json!([{ "what": "Ice", "amount": "90" }]));
    // Before the count nothing says what was in the drawer, or should be.
    for word in ["drawer", "should", "2700", "2610"] {
        assert!(!open.to_string().contains(word), "{word} in {open}");
    }
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    jen.done("day.close", "day-key-1", evening, json!({ "another_one": true }))
        .await?;

    let viewer = jen.member("viewer").await?;
    let before = jen.everything().await?;
    let body = |action: &str, blanks: Value| json!({ "action": action, "version": 1, "repeat_key": "view-key-1", "save": true, "blanks": blanks });
    let saved = jen
        .knock(&viewer, body("day.show", of_monday(shop_id, json!({}))))
        .await;
    saved.assert_status(200);
    let saved = saved.json();
    assert_eq!((&saved["answer"], &saved["state"]), (&json!("shown"), &json!("saved")));
    assert_eq!(saved["numbers"]["sold"], "3940");
    for shown in [&open, &saved] {
        assert!(!shown.to_string().to_lowercase().contains("profit"), "{shown}");
    }
    for (action, blanks) in [
        ("day.fix", of_monday(shop_id, json!({ "drawer_now": "3,300" }))),
        ("day.rest", rest(shop_id, "2027-01-19", "once")),
    ] {
        jen.knock(&viewer, body(action, blanks)).await.assert_status(403);
    }
    assert_eq!(jen.everything().await?, before);
    Ok(())
}

/// The day of a place, an account or a person is over: it is not active any more.
async fn inactive(jen: &Business, table: &str, name: &str) -> laravel::Result<()> {
    let id = jen.id;
    let sql = format!("UPDATE {table} SET is_active = FALSE WHERE workspace_id = '{id}' AND name = $${name}$$");
    let changed = db::default_connection()?.query(db::AssertSqlSafe(sql)).update().await?;
    assert_eq!(changed, 1, "{table} {name}");
    Ok(())
}

/// A new account of the same kind as the one with this number, for a mapping that moves to it.
async fn map_to_another(jen: &Business, number: &str, name: &str) -> laravel::Result<()> {
    let id = jen.id;
    db::query!(
        "WITH made AS (
             INSERT INTO accounts (
                 id, workspace_id, account_number, name, account_type, subtype, normal_balance, currency_code
             )
             SELECT gen_random_uuid(), workspace_id, '9' || account_number, {name}, account_type, subtype,
                    normal_balance, currency_code
             FROM accounts WHERE workspace_id = {id} AND account_number = {number}
             RETURNING id
         )
         UPDATE category_mappings SET account_id = (SELECT id FROM made)
         WHERE workspace_id = {id}
           AND account_id = (SELECT id FROM accounts WHERE workspace_id = {id} AND account_number = {number})"
    )
    .update()
    .await?;
    Ok(())
}

/// The name of the account with this number.
async fn account_name(jen: &Business, number: &str) -> laravel::Result<String> {
    let id = jen.id;
    let name = db::query!("SELECT name FROM accounts WHERE workspace_id = {id} AND account_number = {number}")
        .scalar()
        .await?;
    Ok(name.expect("an account"))
}

/// The evening with an account of its own for ice, a deposit, borrowed money and a debt from before.
async fn closed_with_everything(app: &Application, slug: &'static str) -> laravel::Result<(Business, Uuid)> {
    let (jen, shop_id) = Business::carinderia_with_numbers(app, slug).await?;
    let id = jen.id;
    db::query!(
        "INSERT INTO accounts (id, workspace_id, account_number, name, account_type, normal_balance, currency_code)
         VALUES (gen_random_uuid(), {id}, '60950', 'Ice', 'expense', 'debit', 'PHP')"
    )
    .insert()
    .await?;
    let more = json!({
        "money_in_no_sale": [
            { "why": "deposit", "person": "Lito", "amount": "200" },
            { "why": "borrowed", "person": "Ana", "amount": "500" },
            { "why": "owner_put", "amount": "100" },
        ],
        "old_debts_paid": [{ "person": "Tess", "amount": "150" }, { "person": "Romy", "amount": "40" }],
        "said_total": "3,100",
    });
    let evening = with(jen.evening_of_the_carinderia(shop_id).await?, more);
    let answers = json!({ "owed_before": { "romy": true }, "gap": "Nobody knows" });
    jen.done("day.close", "day-key-1", evening, answers).await?;
    Ok((jen, shop_id))
}

/// Row 1 of "What a saved day holds stays valid" in docs/plans/blueprint/steps/step-1.md. Each round sets something of the
/// saved day inactive, and then fixes the market cost, the debt from before and the deposit, and takes each fix back.
#[laravel::test]
async fn what_a_saved_day_holds_stays_valid(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = closed_with_everything(&app, "carinderia").await?;
    let shown = show(&jen, shop_id, MONDAY).await?;
    let market = line(&shown, "costs", "Market");
    let (romy, lito) = (
        line(&shown, "old_debts_paid", "Romy"),
        line(&shown, "money_in_no_sale", "Lito"),
    );
    let before = accounts(&jen).await?;
    // A fix that is saved before all this is taken back after it.
    let helper = json!({ "paid_out": [{ "line": line(&shown, "costs", "Helper"), "amount": "450" }] });
    let older = jen
        .done(
            "day.fix",
            "older-key-1",
            of_monday(shop_id, helper),
            json!({ "gap": "Nobody knows" }),
        )
        .await?;

    for (table, name) in [
        ("financial_accounts", "GCash"),
        ("financial_accounts", "Box at Home"),
        ("parties", "Dodong"),
        ("parties", "Lito"),
    ] {
        inactive(&jen, table, name).await?;
    }
    // Every account of the day is over, and the mappings point at new ones.
    for (number, _) in &before {
        map_to_another(&jen, number, &format!("New {number}")).await?;
        let name = account_name(&jen, number).await?;
        inactive(&jen, "accounts", &name).await?;
    }
    undone(&jen, &older).await?;
    assert_eq!(accounts(&jen).await?, before);

    for (position, changes) in [
        json!({ "paid_out": [{ "line": market, "amount": "1,400" }] }),
        json!({ "old_debts_paid": [{ "line": romy, "amount": "60" }] }),
        json!({ "money_in_no_sale": [{ "line": lito, "amount": "250" }] }),
    ]
    .into_iter()
    .enumerate()
    {
        let key = format!("fix-key-{position}");
        let answers = json!({ "gap": "Nobody knows", "owed_before": { "romy": true } });
        let fix = jen
            .done("day.fix", &key, of_monday(shop_id, changes.clone()), answers)
            .await?;
        let now = accounts(&jen).await?;
        assert!(now != before, "{changes}");
        // Only the accounts that the day had before have moved.
        let names =
            |accounts: &[(String, Decimal)]| accounts.iter().map(|(number, _)| number.clone()).collect::<Vec<_>>();
        assert_eq!(names(&now), names(&before), "{changes}");
        undone(&jen, &fix).await?;
        assert_eq!(accounts(&jen).await?, before, "{changes}");
        assert_eq!(show(&jen, shop_id, MONDAY).await?, shown, "{changes}");
    }
    Ok(())
}

/// Row 2 of the same table: what only the fix names has to be active, and the look says its name.
#[laravel::test]
async fn what_a_fix_names_first_has_to_be_active(app: Application) -> laravel::Result<()> {
    let (jen, shop_id, _) = closed(&app).await?;
    let bank = jen.place("10200").await?;
    let bank_name = account_name(&jen, "10200").await?;
    let from_bank = of_monday(
        shop_id,
        json!({ "paid_out": [{ "what": "Rice", "amount": "60", "from": bank }] }),
    );
    let rice = of_monday(shop_id, json!({ "paid_out": [{ "what": "Rice", "amount": "60" }] }));
    inactive(&jen, "accounts", &bank_name).await?;
    let of_account = format!("The account '10200 {bank_name}' of {bank_name} is not active. Activate it first.");
    let refused = jen.press("day.fix", "fix-key-1", from_bank.clone(), json!({})).await?;
    assert_eq!(
        (&refused["answer"], said(&refused)),
        (&json!("refused"), of_account.as_str())
    );
    inactive(&jen, "financial_accounts", &bank_name).await?;
    let of_place = format!("{bank_name} is not active. Activate it first, or choose another place.");
    let refused = jen.press("day.fix", "fix-key-1", from_bank, json!({})).await?;
    assert_eq!(
        (&refused["answer"], said(&refused)),
        (&json!("refused"), of_place.as_str())
    );
    // The day has ice in the account of before, and not in this one.
    map_to_another(&jen, COSTS, "New costs").await?;
    inactive(&jen, "accounts", "New costs").await?;
    let refused = jen.press("day.fix", "fix-key-1", rice, json!({})).await?;
    assert_eq!(refused["answer"], "refused", "{refused}");
    assert!(said(&refused).contains("New costs"), "{refused}");
    Ok(())
}

/// Rule C of section 8 holds for an Undo of a fix too, and each step that its answer names works.
#[laravel::test]
async fn an_undo_of_a_fix_keeps_the_first_day_of_a_place(app: Application) -> laravel::Result<()> {
    for (slug, step) in [("first-numbers", "the first numbers"), ("fix", "a fix")] {
        let (jen, shop_id) = Business::before_the_start(&app, slug, "The Carinderia", json!({})).await?;
        let gcash = jen.place(GCASH).await?;
        let evening = json!({
            "shop": shop_id, "day": MONDAY, "drawer_start": "2,700", "drawer_now": "3,270",
            "paid_out": [{ "what": "Ice", "amount": "90", "from": gcash }],
        });
        jen.done("day.close", "day-key-1", evening, json!({})).await?;
        let shown = show(&jen, shop_id, MONDAY).await?;
        let from_the_drawer = json!({
            "paid_out": [{ "line": line(&shown, "costs", "Ice"), "from": jen.place(DRAWER).await? }],
        });
        let fix = jen
            .done("day.fix", "fix-key-1", of_monday(shop_id, from_the_drawer), json!({}))
            .await?;
        let other = jen.save_shop("shop-key-2", shop::shop("Night Food")).await;
        let numbers = async |first_day: &str| {
            Ok::<_, laravel::Error>(json!({
                "shop": other, "first_day": first_day, "places": jen.places(&[(GCASH, "500")]).await?,
            }))
        };
        jen.done("start.numbers", "start-key-1", numbers("2027-01-20").await?, json!({}))
            .await?;

        let refused = jen.undo(&fix, json!({})).await?;
        assert_eq!(
            (&refused["answer"], said(&refused)),
            (
                &json!("refused"),
                "This is before the first day of GCash, 2027-01-20. Fix the day instead, or change the first numbers of \
                 GCash to 2027-01-18 or earlier."
            )
        );
        if step == "a fix" {
            let other_ice = json!({
                "paid_out": [{ "line": line(&show(&jen, shop_id, MONDAY).await?, "costs", "Ice"), "amount": "0" }],
            });
            jen.done("day.fix", "fix-key-2", of_monday(shop_id, other_ice), json!({}))
                .await?;
        } else {
            jen.done("start.numbers", "start-key-2", numbers(MONDAY).await?, json!({}))
                .await?;
            undone(&jen, &fix).await?;
            assert_eq!(show(&jen, shop_id, MONDAY).await?, shown);
        }
    }
    Ok(())
}

/// A place that holds another currency by now takes no line back either.
#[laravel::test]
async fn an_undo_of_a_fix_looks_at_the_currency_of_a_place(app: Application) -> laravel::Result<()> {
    let (jen, shop_id, _) = closed(&app).await?;
    let ice = line(&show(&jen, shop_id, MONDAY).await?, "costs", "Ice");
    let fix = json!({ "paid_out": [{ "line": ice, "amount": "100" }] });
    let fix = jen
        .done("day.fix", "fix-key-1", of_monday(shop_id, fix), json!({}))
        .await?;
    let id = jen.id;
    db::query!("UPDATE financial_accounts SET currency_code = 'USD' WHERE workspace_id = {id} AND name = 'GCash'")
        .update()
        .await?;
    let refused = jen.undo(&fix, json!({})).await?;
    assert_eq!(
        said(&refused),
        "GCash holds another currency than this business. Choose another place."
    );
    Ok(())
}

/// The open days of a shop change only by the right of `shop.save`.
#[laravel::test]
async fn only_the_owner_closes_a_weekday(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let body = |action: &str, key: &str, blanks: Value, save: bool| json!({ "action": action, "version": 1, "repeat_key": key, "save": save, "blanks": blanks });
    let open_days = async || {
        let days: Option<String> = db::query!("SELECT open_days FROM shops WHERE id = {shop_id}")
            .scalar()
            .await?;
        Ok::<_, laravel::Error>(days.expect("the shop"))
    };
    for (role, day) in [("admin", "2027-01-18"), ("accountant", "2027-01-19")] {
        let member = jen.member(role).await?;
        let before = jen.everything().await?;
        let changed = with(shop::shop("The Carinderia"), json!({ "shop": shop_id }));
        let of_the_shop = jen
            .knock(&member, body("shop.save", "shop-key-9", changed, false))
            .await;
        of_the_shop.assert_status(403);
        let of_the_shop = of_the_shop.text();
        for save in [false, true] {
            let refused = body("day.rest", "rest-key-1", rest(shop_id, day, "every_week"), save);
            let refused = jen.knock(&member, refused).await;
            refused.assert_status(403);
            assert_eq!(refused.text(), of_the_shop, "{role}");
        }
        assert_eq!(jen.everything().await?, before, "{role}");

        let key = format!("rest-key-{role}");
        let look = jen
            .knock(&member, body("day.rest", &key, rest(shop_id, day, "once"), false))
            .await
            .json();
        assert_eq!(look["answer"], "ready", "{role}: {look}");
        let mut save = body("day.rest", &key, rest(shop_id, day, "once"), true);
        save["seen_hash"] = look["seen_hash"].clone();
        let saved = jen.knock(&member, save).await.json();
        assert_eq!(saved["answer"], "done", "{role}: {saved}");
    }
    assert_eq!(open_days().await?, "123456");

    let wednesday = rest(shop_id, "2027-01-20", "every_week");
    jen.done("day.rest", "rest-key-2", wednesday, json!({})).await?;
    assert_eq!(open_days().await?, "12456");
    // The owner puts the weekday back with the shop itself.
    let changed = with(shop::shop("The Carinderia"), json!({ "shop": shop_id }));
    jen.save_shop("shop-key-3", changed).await;
    assert_eq!(open_days().await?, "123456");
    Ok(())
}

/// The accounts for deposits and for borrowed money are made by the save, and the card names each of them before it.
#[laravel::test]
async fn the_card_shows_every_line_under_its_own_account(app: Application) -> laravel::Result<()> {
    for (slug, lender) in [("two-people", "Ana"), ("one-person", "Lito")] {
        let (jen, shop_id) = Business::carinderia_with_numbers(&app, slug).await?;
        let evening = jen.evening_of_the_carinderia(shop_id).await?;
        jen.done("day.close", "day-key-1", evening, json!({})).await?;
        let money_in = json!({ "money_in_no_sale": [
            { "why": "deposit", "person": "Lito", "amount": "200" },
            { "why": "borrowed", "person": lender, "amount": "500" },
        ] });
        let fix = of_monday(shop_id, money_in);
        let look = card(&jen, &fix, json!({})).await;
        let lines = look["lines"].as_array().expect("lines").iter();
        let credits: Vec<(&str, &str)> = lines
            .filter(|line| line["part"] == "other_in" && line["side"] == "credit")
            .map(|line| {
                (
                    line["account"].as_str().expect("a name"),
                    line["amount"].as_str().expect("an amount"),
                )
            })
            .collect();
        assert_eq!(
            credits,
            [("Customer Deposits", "200"), ("Borrowed Money", "500")],
            "{lender}"
        );
        let fix = jen.done("day.fix", "fix-key-1", fix, json!({})).await?;
        undone(&jen, &fix).await?;
    }
    Ok(())
}

/// The software business has no drawer, so its fix is about its places.
#[laravel::test]
async fn a_shop_without_a_drawer_is_fixed_too(app: Application) -> laravel::Result<()> {
    let no_drawer = json!({ "drawer": false, "box_at_home": false, "stays_in_drawer": "" });
    let (keeper, shop_id) = Business::before_the_start(&app, "software", "The Software", no_drawer).await?;
    let bank = keeper.place("10200").await?;
    let start = json!({
        "shop": shop_id,
        "first_day": MONDAY,
        "places": keeper.places(&[(GCASH, "22,540"), ("10200", "65,720")]).await?,
        "owed_to_us": [{ "person": "Green Gate School", "amount": "30,000" }],
    });
    keeper.done("start.numbers", "start-key-1", start, json!({})).await?;
    let evening = json!({
        "shop": shop_id,
        "day": MONDAY,
        "wallet_in": keeper.places(&[(GCASH, "5,000")]).await?,
        "old_debts_paid": [{ "person": "Green Gate School", "amount": "29,400", "place": bank }],
    });
    keeper.done("day.close", "day-key-1", evening, json!({})).await?;
    let (before, shown) = (accounts(&keeper).await?, show(&keeper, shop_id, MONDAY).await?);
    let school = line(&shown, "old_debts_paid", "Green Gate School");
    for (position, (changes, why, balances)) in [
        (
            json!({ "wallet_in": keeper.places(&[(GCASH, "5,500")]).await? }),
            "",
            [28_040, 95_120, 600, -5_500],
        ),
        (
            json!({ "old_debts_paid": [{ "line": school, "amount": "29,000" }] }),
            "",
            [27_540, 94_720, 1_000, -5_000],
        ),
        (
            json!({ "paid_out": [{ "what": "Server", "amount": "1,200", "from": bank }] }),
            "",
            [27_540, 93_920, 600, -5_000],
        ),
        (
            json!({ "drawer_now": "100" }),
            "Leave this empty: this shop has no drawer.",
            [27_540, 95_120, 600, -5_000],
        ),
        (
            json!({ "sale_after": "100", "is_inside": false }),
            "No drawer was counted on this day. Change the number of the place instead.",
            [27_540, 95_120, 600, -5_000],
        ),
        (
            json!({ "paid_out": [{ "what": "Server", "amount": "1,200" }] }),
            "This shop has no drawer. Choose a place in each line.",
            [27_540, 95_120, 600, -5_000],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let key = format!("fix-key-{position}");
        let answer = keeper
            .press("day.fix", &key, of_monday(shop_id, changes.clone()), json!({}))
            .await?;
        assert_eq!(said(&answer), why, "{changes}");
        assert_eq!(
            keeper.balances([GCASH, "10200", OWED_TO_US, SOLD]).await?,
            balances,
            "{changes}"
        );
        if let Some(receipt) = answer["receipt"]["id"].as_str() {
            undone(&keeper, receipt).await?;
            assert_eq!(accounts(&keeper).await?, before, "{changes}");
            assert_eq!(show(&keeper, shop_id, MONDAY).await?, shown, "{changes}");
        }
    }
    Ok(())
}

/// A line is found by its own row, so a deposit and borrowed money of one person with the same amount stay apart.
#[laravel::test]
async fn two_equal_lines_of_one_person_keep_their_accounts(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let lito = json!({ "money_in_no_sale": [
        { "why": "deposit", "person": "Lito", "amount": "200" },
        { "why": "borrowed", "person": "Lito", "amount": "200" },
    ] });
    let evening = with(jen.evening_of_the_carinderia(shop_id).await?, lito);
    jen.done("day.close", "day-key-1", evening, json!({})).await?;
    let (before, shown) = (accounts(&jen).await?, show(&jen, shop_id, MONDAY).await?);
    assert_eq!(jen.balances(["20200", "20300"]).await?, [-200, -200]);
    for number in ["20200", "20300"] {
        let market = json!({ "paid_out": [{ "line": line(&shown, "costs", "Market"), "amount": "1,400" }] });
        let key = format!("fix-key-{number}");
        let fix = jen.done("day.fix", &key, of_monday(shop_id, market), json!({})).await?;
        let parts: Vec<String> =
            db::query!("SELECT DISTINCT part FROM entry_sources WHERE receipt_id = {fix}::text::uuid ORDER BY 1")
                .select_as()
                .await?;
        assert_eq!(parts, ["costs", "sales"]);
        assert_eq!(jen.balances(["20200", "20300"]).await?, [-200, -200]);
        undone(&jen, &fix).await?;
        assert_eq!(accounts(&jen).await?, before);
        // The second round has two other accounts behind the mappings.
        map_to_another(&jen, number, &format!("New {number}")).await?;
    }
    Ok(())
}

/// A line that stands keeps the account of the day, and a line that a fix adds takes the account of today.
#[laravel::test]
async fn an_added_line_takes_the_account_of_today(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let romy = json!({ "old_debts_paid": [{ "person": "Romy", "amount": "150" }] });
    let monday = with(jen.evening_of_the_carinderia(shop_id).await?, romy);
    let owed = json!({ "owed_before": { "romy": true } });
    jen.done("day.close", "day-key-1", monday, owed).await?;
    let tuesday = json!({
        "shop": shop_id, "day": "2027-01-19", "drawer_now": "3,500",
        "money_in_no_sale": [
            { "why": "owner_put", "amount": "100" },
            { "why": "deposit", "person": "Lito", "amount": "200" },
        ],
    });
    jen.done("day.close", "day-key-2", tuesday, json!({})).await?;
    let shown = show(&jen, shop_id, "2027-01-19").await?;
    let lines = shown["numbers"]["money_in_no_sale"].as_array().expect("lines").clone();
    let of_why = |why: &str| lines.iter().find(|line| line["why"] == why).expect("a line")["line"].clone();
    for number in [CAPITAL, "20200"] {
        let name = account_name(&jen, number).await?;
        map_to_another(&jen, number, &format!("New {number}")).await?;
        inactive(&jen, "accounts", &name).await?;
    }
    let before = accounts(&jen).await?;
    let [capital, deposits] = jen.balances([CAPITAL, "20200"]).await?;
    for (position, (day, money, [old_capital, new_capital, old_deposits, new_deposits])) in [
        (MONDAY, json!({ "why": "owner_put", "amount": "200" }), [0, -200, 0, 0]),
        (
            "2027-01-19",
            json!({ "line": of_why("owner_put"), "amount": "150" }),
            [-50, 0, 0, 0],
        ),
        (
            "2027-01-19",
            json!({ "line": of_why("deposit"), "amount": "250" }),
            [0, 0, -50, 0],
        ),
        (
            "2027-01-19",
            json!({ "why": "deposit", "person": "Lito", "amount": "70" }),
            [0, 0, 0, -70],
        ),
        // It is another kind of money now.
        (
            "2027-01-19",
            json!({ "line": of_why("deposit"), "why": "owner_put" }),
            [0, -200, 200, 0],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let key = format!("fix-key-{position}");
        let fix = json!({ "shop": shop_id, "day": day, "money_in_no_sale": [money] });
        let receipt = jen.done("day.fix", &key, fix.clone(), json!({})).await?;
        assert_eq!(
            jen.balances([CAPITAL, "930100", "20200", "920200"]).await?,
            [
                capital + old_capital,
                new_capital,
                deposits + old_deposits,
                new_deposits
            ],
            "{fix}"
        );
        undone(&jen, &receipt).await?;
        assert_eq!(accounts(&jen).await?, before, "{fix}");
    }
    Ok(())
}

/// A row of the evening, and the two fixes that touch it.
struct HeldRow {
    person: Option<&'static str>,
    /// The number of the account of its place.
    place: Option<&'static str>,
    /// The number of its account, or the key of its mapping.
    account: Option<&'static str>,
    change: Value,
    /// A second line with the same person and place.
    second: Option<Value>,
}

/// The evening with every kind of row. A typed morning stands for the first numbers of the shop.
async fn evening_with_every_row(
    app: &Application,
    slug: &'static str,
    types_the_morning: bool,
) -> laravel::Result<(Business, Uuid)> {
    let (jen, shop_id) = Business::before_the_start(app, slug, "The Carinderia", json!({})).await?;
    let start = jen.start_of_the_carinderia(shop_id).await?;
    if !types_the_morning {
        jen.done("start.numbers", "start-key-1", start, json!({})).await?;
    }
    let id = jen.id;
    db::query!(
        "INSERT INTO parties (id, workspace_id, name, party_type) VALUES (gen_random_uuid(), {id}, 'Ice man', 'other')"
    )
    .insert()
    .await?;
    let ice = with(
        jen.ice(shop_id).await?,
        json!({ "who_got_it": person_id(&jen, "Ice man").await? }),
    );
    jen.done("cost.save", "ice-key-1", ice, json!({})).await?;
    let mut evening = with(
        jen.evening_of_the_carinderia(shop_id).await?,
        json!({
            "paid_out": [{ "what": "Market", "amount": "1,500", "person": "Nena" }],
            "money_in_no_sale": [
                { "why": "deposit", "person": "Lito", "amount": "200" },
                { "why": "borrowed", "person": "Ana", "amount": "500" },
                { "why": "owner_put", "amount": "100" },
            ],
            "old_debts_paid": [{ "person": "Tess", "amount": "150" }, { "person": "Romy", "amount": "40" }],
            "said_total": "2,700",
        }),
    );
    if types_the_morning {
        evening["drawer_start"] = json!("2,700");
    }
    let answers = json!({ "owed_before": { "romy": true, "tess": true }, "gap": "Nobody knows" });
    jen.done("day.close", "day-key-1", evening, answers).await?;
    Ok((jen, shop_id))
}

async fn person_id(jen: &Business, name: &str) -> laravel::Result<Uuid> {
    let id = jen.id;
    let person = db::query!("SELECT id FROM parties WHERE workspace_id = {id} AND name = {name}")
        .scalar()
        .await?;
    Ok(person.expect("a person"))
}

async fn held_row(jen: &Business, shown: &Value, kind: RowKind) -> laravel::Result<HeldRow> {
    let why = |why: &str| {
        let mut lines = shown["numbers"]["money_in_no_sale"].as_array().expect("lines").iter();
        lines.find(|line| line["why"] == why).expect("a line")["line"].clone()
    };
    let (receivable, equity) = (Some("accounts_receivable"), Some("owner_equity"));
    Ok(match kind {
        RowKind::Cost => HeldRow {
            person: Some("Nena"),
            place: Some(DRAWER),
            account: Some(COST_OF_FOOD),
            change: json!({ "paid_out": [{ "line": line(shown, "costs", "Market"), "amount": "1,450" }] }),
            second: Some(json!({ "paid_out": [
                { "what": "Market", "amount": "20", "person": person_id(jen, "Nena").await? },
            ] })),
        },
        RowKind::EarlierCost => HeldRow {
            person: Some("Ice man"),
            place: Some(DRAWER),
            account: Some(COSTS),
            change: json!({ "paid_out": [{ "line": line(shown, "costs", "Ice"), "amount": "100" }] }),
            second: Some(json!({ "paid_out": [
                { "what": "Ice", "amount": "20", "person": person_id(jen, "Ice man").await? },
            ] })),
        },
        RowKind::NotPaid => HeldRow {
            person: Some("Dodong"),
            place: None,
            account: receivable,
            change: json!({ "not_paid": [{ "line": line(shown, "not_paid", "Dodong"), "amount": "250" }] }),
            second: Some(json!({ "not_paid": [{ "person": person_id(jen, "Dodong").await?, "amount": "20" }] })),
        },
        RowKind::OldDebtPaid => HeldRow {
            person: Some("Tess"),
            place: Some(DRAWER),
            account: receivable,
            change: json!({ "old_debts_paid": [{ "line": line(shown, "old_debts_paid", "Tess"), "amount": "140" }] }),
            second: Some(json!({ "old_debts_paid": [{ "person": person_id(jen, "Tess").await?, "amount": "20" }] })),
        },
        RowKind::OwnerPut => HeldRow {
            person: None,
            place: Some(DRAWER),
            account: equity,
            change: json!({ "money_in_no_sale": [{ "line": why("owner_put"), "amount": "150" }] }),
            second: Some(json!({ "money_in_no_sale": [{ "why": "owner_put", "amount": "20" }] })),
        },
        RowKind::Deposit => HeldRow {
            person: Some("Lito"),
            place: Some(DRAWER),
            account: Some("customer_deposits"),
            change: json!({ "money_in_no_sale": [{ "line": why("deposit"), "amount": "250" }] }),
            second: Some(json!({ "money_in_no_sale": [
                { "why": "deposit", "person": person_id(jen, "Lito").await?, "amount": "20" },
            ] })),
        },
        RowKind::Borrowed => HeldRow {
            person: Some("Ana"),
            place: Some(DRAWER),
            account: Some("borrowed"),
            change: json!({ "money_in_no_sale": [{ "line": why("borrowed"), "amount": "450" }] }),
            second: Some(json!({ "money_in_no_sale": [
                { "why": "borrowed", "person": person_id(jen, "Ana").await?, "amount": "20" },
            ] })),
        },
        RowKind::OwnerTook => HeldRow {
            person: None,
            place: Some(DRAWER),
            account: Some("owner_draw"),
            change: json!({ "i_took": "250" }),
            second: None,
        },
        RowKind::Sale => HeldRow {
            person: None,
            place: Some(GCASH),
            account: Some(SOLD),
            change: json!({ "wallet_in": jen.places(&[(GCASH, "800")]).await? }),
            second: None,
        },
        RowKind::Moved => HeldRow {
            person: None,
            place: Some(BOX),
            account: None,
            change: json!({ "stays_for_tomorrow": "2,600" }),
            second: None,
        },
        RowKind::Gap => HeldRow {
            person: None,
            place: None,
            account: Some("drawer_gap"),
            change: json!({ "said_total": "2,600" }),
            second: None,
        },
        RowKind::DebtFromBefore => HeldRow {
            person: Some("Romy"),
            place: None,
            account: equity,
            change: json!({ "old_debts_paid": [{ "line": line(shown, "old_debts_paid", "Romy"), "amount": "60" }] }),
            second: Some(json!({ "old_debts_paid": [{ "person": person_id(jen, "Romy").await?, "amount": "20" }] })),
        },
        // No blank changes the morning, so this fix changes the count beside it.
        RowKind::TypedMorning => HeldRow {
            person: None,
            place: Some(DRAWER),
            account: equity,
            change: json!({ "drawer_now": "3,300" }),
            second: None,
        },
    })
}

/// What a saved day holds is one list, over every kind of row. The person and the place of the row are not active any more,
/// and a second line like it is done. Then its account is not active either, and a fix of the row is done.
#[laravel::test]
async fn every_row_of_a_saved_day_stays_valid(app: Application) -> laravel::Result<()> {
    for kind in RowKind::all() {
        let slug = format!("{kind:?}").to_lowercase().leak();
        let (jen, shop_id) = evening_with_every_row(&app, slug, kind == RowKind::TypedMorning).await?;
        let shown = show(&jen, shop_id, MONDAY).await?;
        let row = held_row(&jen, &shown, kind).await?;
        let id = jen.id;
        if let Some(name) = row.person {
            inactive(&jen, "parties", name).await?;
        }
        if let Some(number) = row.place {
            let places = db::query!(
                "UPDATE financial_accounts SET is_active = FALSE
                 WHERE workspace_id = {id}
                   AND account_id = (SELECT id FROM accounts WHERE workspace_id = {id} AND account_number = {number})"
            )
            .update()
            .await?;
            assert_eq!(places, 1, "{kind:?}");
        }
        let set_inactive = async |account: &str| -> laravel::Result<()> {
            let accounts = db::query!(
                "UPDATE accounts SET is_active = FALSE
                 WHERE workspace_id = {id} AND (
                     account_number = {account}
                     OR id = (SELECT account_id FROM category_mappings
                              WHERE workspace_id = {id} AND mapping_type = 'core' AND source_key = {account})
                 )"
            )
            .update()
            .await?;
            assert_eq!(accounts, 1, "{kind:?} {account}");
            Ok(())
        };
        if let Some(number) = row.place {
            set_inactive(number).await?;
        }
        let before = accounts(&jen).await?;
        for (position, changes) in [row.second, Some(row.change)].into_iter().enumerate() {
            let Some(changes) = changes else {
                continue;
            };
            if position == 1
                && let Some(account) = row.account
            {
                set_inactive(account).await?;
            }
            let key = format!("fix-key-{position}");
            let answers = json!({ "gap": "Nobody knows" });
            let fix = jen
                .press("day.fix", &key, of_monday(shop_id, changes.clone()), answers)
                .await?;
            assert_eq!(fix["answer"], "done", "{kind:?} {changes}: {fix}");
            let now = accounts(&jen).await?;
            let numbers =
                |accounts: &[(String, Decimal)]| accounts.iter().map(|(number, _)| number.clone()).collect::<Vec<_>>();
            assert_eq!(numbers(&now), numbers(&before), "{kind:?} {changes}");
            undone(&jen, fix["receipt"]["id"].as_str().expect("a receipt")).await?;
            assert_eq!(accounts(&jen).await?, before, "{kind:?} {changes}");
        }
    }
    Ok(())
}

/// Each line moves into the drawer that the day names, also after the shop gave it up.
#[laravel::test]
async fn a_fix_names_the_drawer_that_its_day_counted(app: Application) -> laravel::Result<()> {
    let (jen, shop_id, _) = closed(&app).await?;
    let without_a_drawer = json!({ "shop": shop_id, "drawer": false, "stays_in_drawer": "" });
    jen.save_shop("shop-key-2", with(shop::shop("The Carinderia"), without_a_drawer))
        .await;
    let (drawer, gcash) = (jen.place(DRAWER).await?, jen.place(GCASH).await?);
    let shown = show(&jen, shop_id, MONDAY).await?;
    assert_eq!(shown["drawer_id"], json!(drawer));
    for (position, (list, blank, new)) in [
        ("paid_out", "from", json!({ "what": "Water", "amount": "40" })),
        (
            "money_in_no_sale",
            "place",
            json!({ "why": "owner_put", "amount": "40" }),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let before = accounts(&jen).await?;
        let in_gcash = of_monday(shop_id, json!({ list: [with(new, json!({ blank: gcash }))] }));
        let first = jen
            .done("day.fix", &format!("gcash-key-{position}"), in_gcash, json!({}))
            .await?;
        let day = show(&jen, shop_id, MONDAY).await?;
        let shown_as = if list == "paid_out" { "costs" } else { list };
        let mut lines = day["numbers"][shown_as].as_array().expect("lines").iter();
        let line = lines.find(|line| line["place"]["id"] == json!(gcash) && line["amount"] == "40");
        let line = &line.expect("the new line")["line"];
        let moved = of_monday(shop_id, json!({ list: [{ "line": line, blank: day["drawer_id"] }] }));
        let second = jen
            .done("day.fix", &format!("drawer-key-{position}"), moved, json!({}))
            .await?;
        let day = show(&jen, shop_id, MONDAY).await?;
        let mut lines = day["numbers"][shown_as].as_array().expect("lines").iter();
        assert!(
            lines.any(|line| line["place"]["id"] == json!(drawer) && line["amount"] == "40"),
            "{day}"
        );
        undone(&jen, &second).await?;
        undone(&jen, &first).await?;
        assert_eq!(accounts(&jen).await?, before, "{list}");
    }
    Ok(())
}

/// Rule B of section 8 for a fix: a day that did not count the drawer lies under a later day that did.
#[laravel::test]
async fn a_fix_never_moves_a_drawer_under_a_later_day(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::before_the_start(&app, "carinderia", "The Carinderia", json!({})).await?;
    let start = json!({
        "shop": shop_id, "first_day": "2027-01-14", "places": jen.places(&[(DRAWER, "1,000"), (GCASH, "500")]).await?,
    });
    jen.done("start.numbers", "start-key-1", start, json!({})).await?;
    let thursday =
        json!({ "shop": shop_id, "day": "2027-01-14", "drawer_now": "1,200", "stays_for_tomorrow": "1,000" });
    jen.done("day.close", "day-key-14", thursday, json!({})).await?;
    let without_a_drawer = json!({ "shop": shop_id, "drawer": false, "stays_in_drawer": "" });
    jen.save_shop("shop-key-2", with(shop::shop("The Carinderia"), without_a_drawer))
        .await;
    let gcash = jen.places(&[(GCASH, "780")]).await?;
    let friday = json!({ "shop": shop_id, "day": "2027-01-15", "wallet_in": gcash });
    jen.done("day.close", "day-key-15", friday, json!({})).await?;
    let with_a_drawer = json!({ "shop": shop_id });
    jen.save_shop("shop-key-3", with(shop::shop("The Carinderia"), with_a_drawer))
        .await;
    // The day names the drawer that it counted, whatever the shop has now.
    for (day, drawer) in [("2027-01-14", Some(jen.place(DRAWER).await?)), ("2027-01-15", None)] {
        assert_eq!(show(&jen, shop_id, day).await?["drawer_id"], json!(drawer), "{day}");
    }
    let ice_from = async |number: &str| -> laravel::Result<Value> {
        let from = jen.place(number).await?;
        Ok(json!({
            "shop": shop_id, "day": "2027-01-15", "paid_out": [{ "what": "Ice", "amount": "90", "from": from }],
        }))
    };
    let saturday = json!({ "shop": shop_id, "day": "2027-01-16", "drawer_now": "1,500" });
    let later = "This changes what stays in the drawer, and later days are saved. Take the later days back first, the \
                 last one first: 2027-01-16.";

    let saved = jen.done("day.close", "day-key-16", saturday.clone(), json!({})).await?;
    let mornings = async || -> laravel::Result<Option<Decimal>> {
        db::query!("SELECT start_amount FROM shop_days WHERE shop_id = {shop_id} AND day = '2027-01-16'")
            .scalar()
            .await
    };
    assert_eq!(mornings().await?, Some(Decimal::from(1_000)));
    let refused = jen
        .press("day.fix", "fix-key-1", ice_from(DRAWER).await?, json!({}))
        .await?;
    assert_eq!((&refused["answer"], said(&refused)), (&json!("refused"), later));
    let from_gcash = jen
        .done("day.fix", "fix-key-2", ice_from(GCASH).await?, json!({}))
        .await?;
    undone(&jen, &from_gcash).await?;

    // While no later day counted the drawer, it can pay. The Undo of that fix is under the same rule.
    undone(&jen, &saved).await?;
    let from_drawer = jen
        .done("day.fix", "fix-key-3", ice_from(DRAWER).await?, json!({}))
        .await?;
    jen.done("day.close", "day-key-17", saturday, json!({})).await?;
    assert_eq!(mornings().await?, Some(Decimal::from(910)));
    assert_eq!(said(&jen.undo(&from_drawer, json!({})).await?), later);
    Ok(())
}

/// The part, the words and the ID of each entry of the cards that stands for Monday and for its debts from before.
async fn entries_of_monday(jen: &Business) -> laravel::Result<Vec<(String, String, String)>> {
    let id = jen.id;
    db::query!(
        "SELECT s.part, h.description, h.id::text FROM entry_sources s
         JOIN journal_headers h ON h.id = s.journal_id
         WHERE s.workspace_id = {id} AND s.record_type IN ('shop_day', 'sale') AND NOT s.takes_back
           AND h.reversed_by_journal_id IS NULL
         ORDER BY 1, 2"
    )
    .select_as()
    .await
}

/// An entry that comes back reads as the entry it was. The title of the card is for the card only.
#[laravel::test]
async fn an_entry_that_comes_back_has_its_words(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = closed_with_everything(&app, "carinderia").await?;
    let shown = show(&jen, shop_id, MONDAY).await?;
    let words = async || -> laravel::Result<Vec<(String, String)>> {
        let entries = entries_of_monday(&jen).await?;
        Ok(entries.into_iter().map(|(part, words, _)| (part, words)).collect())
    };
    let before = words().await?;
    assert!(before.contains(&("sales".into(), "The day of The Carinderia".into())));
    assert!(before.contains(&("old_debt".into(), "Romy owed this from before".into())));
    for (key, changes) in [
        (
            "fix-key-1",
            json!({ "paid_out": [{ "line": line(&shown, "costs", "Market"), "amount": "1,400" }] }),
        ),
        (
            "fix-key-2",
            json!({ "old_debts_paid": [{ "line": line(&shown, "old_debts_paid", "Romy"), "amount": "0" }] }),
        ),
    ] {
        let fix = of_monday(shop_id, changes);
        let receipt = jen.done("day.fix", key, fix, json!({ "gap": "Nobody knows" })).await?;
        assert!(words().await?.iter().all(|entry| before.contains(entry)), "{key}");
        let look = jen.knock(&jen.owner, undo::undo_body(&receipt, json!({}))).await.json();
        assert_eq!(look["what"], "The fix of The day of The Carinderia", "{look}");
        undone(&jen, &receipt).await?;
        assert_eq!(words().await?, before, "{key}");
    }
    Ok(())
}

/// A line that the fix adds gets the account that `cost.save` gives these words today, also when the day holds an account of
/// the same name and the same kind that is not active any more.
#[laravel::test]
async fn an_added_cost_gets_the_account_of_cost_save(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let paid = ["Water", "Light bill", "Rent", "Charcoal"];
    let lines: Vec<Value> = paid
        .iter()
        .map(|what| json!({ "what": what, "amount": "50" }))
        .collect();
    let evening = with(
        jen.evening_of_the_carinderia(shop_id).await?,
        json!({ "paid_out": lines }),
    );
    jen.done("day.close", "day-key-1", evening, json!({})).await?;
    let id = jen.id;
    for number in ["60400", "60200", COSTS] {
        let name = account_name(&jen, number).await?;
        map_to_another(&jen, number, &name).await?;
        db::query!("UPDATE accounts SET is_active = FALSE WHERE workspace_id = {id} AND account_number = {number}")
            .update()
            .await?;
    }
    let account_of = async |what: &str, amount: i32| -> laravel::Result<String> {
        let number = db::query!(
            "SELECT a.account_number FROM costs c JOIN accounts a ON a.id = c.account_id
             WHERE c.workspace_id = {id} AND c.what = {what} AND c.total = {amount} AND c.state = 'counted'"
        )
        .scalar()
        .await?;
        Ok(number.expect("a cost"))
    };
    let gcash = jen.place(GCASH).await?;
    let shown = show(&jen, shop_id, MONDAY).await?;
    for (what, was, today) in [
        ("Water", "60400", "960400"),
        ("Light bill", "60400", "960400"),
        ("Rent", "60200", "960200"),
        ("Charcoal", COSTS, "960100"),
    ] {
        let cost = json!({ "what": what, "amount": "77", "paid_from": gcash });
        let look = json!({
            "action": "cost.save", "version": 1, "repeat_key": "look-key-1", "save": false,
            "blanks": with(jen.ice(shop_id).await?, cost),
        });
        let look = jen.knock(&jen.owner, look).await.json();
        assert_eq!(look["lines"][0]["account_number"], today, "{look}");

        let added = json!({ "paid_out": [{ "what": what, "amount": "77", "from": gcash }] });
        let key = format!("add {what}").replace(' ', "-");
        let fix = jen.done("day.fix", &key, of_monday(shop_id, added), json!({})).await?;
        assert_eq!(account_of(what, 77).await?, today, "{what}");
        undone(&jen, &fix).await?;

        let changed = json!({ "paid_out": [{ "line": line(&shown, "costs", what), "amount": "60" }] });
        let key = format!("change {what}").replace(' ', "-");
        let fix = jen
            .done("day.fix", &key, of_monday(shop_id, changed), json!({}))
            .await?;
        assert_eq!(account_of(what, 60).await?, was, "{what}");
        undone(&jen, &fix).await?;
    }
    Ok(())
}

/// The page of an entry gives the receipt that an Undo takes now, and never the one of an Undo.
#[laravel::test]
async fn the_entry_page_gives_the_receipt_that_stands(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = closed_with_everything(&app, "carinderia").await?;
    let id = jen.id;
    let closing: Option<String> =
        db::query!("SELECT id::text FROM action_receipts WHERE workspace_id = {id} AND action = 'day.close'")
            .scalar()
            .await?;
    let closing = closing.expect("the closing");
    let shown = show(&jen, shop_id, MONDAY).await?;
    let gap = json!({ "gap": "Nobody knows" });
    let market =
        |line: &Value, amount: &str| of_monday(shop_id, json!({ "paid_out": [{ "line": line, "amount": amount }] }));
    // Every entry that stands has one receipt, also one that the last fix did not post.
    let pages_give = async |receipt: &str| -> laravel::Result<()> {
        for (part, _, entry) in entries_of_monday(&jen).await? {
            let page = jen.card_page(&jen.owner, &format!("transactions/{entry}")).await?;
            assert_eq!(page["receiptId"], receipt, "{part}");
        }
        let look = jen.knock(&jen.owner, undo::undo_body(receipt, json!({}))).await.json();
        assert_eq!(look["answer"], "ready", "{look}");
        Ok(())
    };
    pages_give(&closing).await?;

    let without_romy = json!({ "old_debts_paid": [{ "line": line(&shown, "old_debts_paid", "Romy"), "amount": "0" }] });
    let fix = jen
        .done("day.fix", "fix-key-1", of_monday(shop_id, without_romy), gap.clone())
        .await?;
    pages_give(&fix).await?;
    undone(&jen, &fix).await?;
    pages_give(&closing).await?;

    let first = market(&line(&show(&jen, shop_id, MONDAY).await?, "costs", "Market"), "1,400");
    let first = jen.done("day.fix", "fix-key-2", first, gap.clone()).await?;
    let second = market(&line(&show(&jen, shop_id, MONDAY).await?, "costs", "Market"), "1,300");
    let second = jen.done("day.fix", "fix-key-3", second, gap).await?;
    pages_give(&second).await?;
    undone(&jen, &second).await?;
    pages_give(&first).await?;

    // An entry that was taken back, and the one that took it back, have no button.
    let gone: Vec<String> = db::query!(
        "SELECT h.id::text FROM journal_headers h JOIN entry_sources s ON s.journal_id = h.id
         WHERE h.workspace_id = {id} AND (s.takes_back OR h.reversed_by_journal_id IS NOT NULL)"
    )
    .select_as()
    .await?;
    assert!(!gone.is_empty());
    for entry in gone {
        let page = jen.card_page(&jen.owner, &format!("transactions/{entry}")).await?;
        assert_eq!(page["receiptId"], Value::Null);
    }
    Ok(())
}

/// The same for a cost from before the closing, which has a receipt of its own. Under a newer fix its fix does not count.
#[laravel::test]
async fn the_page_of_an_earlier_cost_gives_the_receipt_that_stands(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let ice = jen
        .done("cost.save", "ice-key-1", jen.ice(shop_id).await?, json!({}))
        .await?;
    let mut evening = jen.evening_of_the_carinderia(shop_id).await?;
    evening["paid_out"].as_array_mut().expect("lines").pop();
    jen.done("day.close", "day-key-1", evening, json!({})).await?;
    let id = jen.id;
    let page_gives = async |receipt: Option<&str>| -> laravel::Result<()> {
        let entry: Option<String> = db::query!(
            "SELECT h.id::text FROM journal_headers h JOIN entry_sources s ON s.journal_id = h.id
             WHERE h.workspace_id = {id} AND s.record_type = 'cost' AND NOT s.takes_back
               AND h.reversed_by_journal_id IS NULL"
        )
        .scalar()
        .await?;
        let page = format!("transactions/{}", entry.expect("the entry of the ice"));
        assert_eq!(jen.card_page(&jen.owner, &page).await?["receiptId"], json!(receipt));
        Ok(())
    };
    page_gives(Some(&ice)).await?;
    let change = async |key: &str, what: &str, amount: &str| -> laravel::Result<String> {
        let cost = line(&show(&jen, shop_id, MONDAY).await?, "costs", what);
        let changes = json!({ "paid_out": [{ "line": cost, "amount": amount }] });
        jen.done(
            "day.fix",
            key,
            of_monday(shop_id, changes),
            json!({ "gap": "Nobody knows" }),
        )
        .await
    };
    let first = change("fix-key-1", "Ice", "100").await?;
    page_gives(Some(&first)).await?;
    let second = change("fix-key-2", "Market", "1,400").await?;
    page_gives(None).await?;
    undone(&jen, &second).await?;
    page_gives(Some(&first)).await?;
    undone(&jen, &first).await?;
    page_gives(Some(&ice)).await
}

/// What each account holds by the entries of each month.
async fn months(jen: &Business) -> laravel::Result<Vec<(String, String, Decimal)>> {
    let id = jen.id;
    db::query!(
        "SELECT to_char(h.entry_date, 'YYYY-MM'), a.account_number, SUM(l.debit - l.credit) FROM journal_lines l
         JOIN journal_headers h ON h.id = l.journal_header_id
         JOIN accounts a ON a.id = l.account_id
         WHERE l.workspace_id = {id}
         GROUP BY 1, 2
         HAVING SUM(l.debit - l.credit) <> 0
         ORDER BY 1, 2"
    )
    .select_as()
    .await
}

/// What a fix does to a part of December 31.
#[derive(Clone, Copy, Debug)]
enum FixOf {
    ChangesWhatITook,
    RemovesWhatITook,
    AddsWhatITook,
    RemovesAnEarlierCost,
    RemovesAnOldDebt,
    AddsAnOldDebt,
}

/// Every entry of an Undo is on the day on which the fix wrote that part. Only when that day is in closed books by now, it
/// asks, and then the entries are on the day of the Undo.
#[laravel::test]
async fn an_undo_of_a_fix_writes_where_the_fix_wrote(app: Application) -> laravel::Result<()> {
    use FixOf::{
        AddsAnOldDebt, AddsWhatITook, ChangesWhatITook, RemovesAnEarlierCost, RemovesAnOldDebt, RemovesWhatITook,
    };
    const DAY: &str = "2026-12-31";
    for fix_of in [
        ChangesWhatITook,
        RemovesWhatITook,
        AddsWhatITook,
        RemovesAnEarlierCost,
        RemovesAnOldDebt,
        AddsAnOldDebt,
    ] {
        // The books are closed until this day at the fix, and until this one at the Undo.
        for (position, (at_the_fix, today, at_the_undo, written_on, asks)) in [
            ("2026-11-30", "2027-01-25", "2026-11-30", DAY, false),
            ("2026-11-30", "2027-02-03", "2026-11-30", DAY, false),
            ("2026-11-30", "2027-02-03", "2027-01-31", "2027-02-03", true),
            (DAY, "2027-01-25", DAY, MONDAY, false),
            (DAY, "2027-02-03", DAY, MONDAY, false),
            (DAY, "2027-02-03", "2027-01-31", "2027-02-03", true),
        ]
        .into_iter()
        .enumerate()
        {
            let case = format!("{fix_of:?} {at_the_fix} {today} {at_the_undo}");
            let slug = format!("{fix_of:?}-{position}").to_lowercase().leak();
            let (jen, shop_id) = Business::before_the_start(&app, slug, "The Carinderia", json!({})).await?;
            jen.today_is(MONDAY)?;
            let romy = json!([{ "person": "Romy", "amount": "150" }]);
            let (old_debts, i_took) = match fix_of {
                RemovesAnOldDebt => (romy.clone(), "500"),
                AddsWhatITook => (json!([]), "0"),
                ChangesWhatITook | RemovesWhatITook | RemovesAnEarlierCost | AddsAnOldDebt => (json!([]), "500"),
            };
            let ice = with(jen.ice(shop_id).await?, json!({ "day": DAY }));
            jen.done("cost.save", "ice-key-1", ice, json!({})).await?;
            let evening = with(
                jen.evening_of_the_carinderia(shop_id).await?,
                json!({
                    "day": DAY, "drawer_start": "2,700", "paid_out": [{ "what": "Market", "amount": "1,500" }],
                    "old_debts_paid": old_debts, "i_took": i_took,
                }),
            );
            let owed = json!({ "owed_before": { "romy": true } });
            jen.done("day.close", "day-key-1", evening, owed.clone()).await?;
            jen.closed_until(at_the_fix).await?;

            let shown = show(&jen, shop_id, DAY).await?;
            let changes = match fix_of {
                ChangesWhatITook => json!({ "i_took": "300" }),
                RemovesWhatITook => json!({ "i_took": "0" }),
                AddsWhatITook => json!({ "i_took": "500" }),
                RemovesAnEarlierCost => {
                    json!({ "paid_out": [{ "line": line(&shown, "costs", "Ice"), "amount": "0" }] })
                }
                RemovesAnOldDebt => {
                    json!({ "old_debts_paid": [{ "line": line(&shown, "old_debts_paid", "Romy"), "amount": "0" }] })
                }
                AddsAnOldDebt => json!({ "old_debts_paid": romy }),
            };
            let (before, months_before) = (accounts(&jen).await?, months(&jen).await?);
            let fix = with(json!({ "shop": shop_id, "day": DAY }), changes);
            let answers = with(owed, json!({ "write_today": true }));
            let fix = jen.done("day.fix", "fix-key-1", fix, answers).await?;
            let months_of_the_fix = months(&jen).await?;

            jen.today_is(today)?;
            jen.closed_until(at_the_undo).await?;
            let mut answer = jen.undo(&fix, json!({})).await?;
            if asks {
                assert_eq!(answer["answer"], "question", "{case}: {answer}");
                assert!(
                    said(&answer).contains("Write this today, 2027-02-03?"),
                    "{case}: {answer}"
                );
                answer = jen.undo(&fix, json!({ "write_today": true })).await?;
            }
            assert_eq!(answer["answer"], "done", "{case}: {answer}");
            jen.assert_the_evenings_fit().await?;
            let receipt = answer["receipt"]["id"].as_str().expect("a receipt");
            let days: Vec<(String, String)> = db::query!(
                "SELECT DISTINCT h.entry_date::text, COALESCE(h.tax_day, h.entry_date)::text FROM entry_sources e
                 JOIN journal_headers h ON h.id = e.journal_id
                 WHERE e.receipt_id = {receipt}::text::uuid"
            )
            .select_as()
            .await?;
            assert_eq!(days, [(written_on.to_string(), DAY.to_string())], "{case}");

            assert_eq!(accounts(&jen).await?, before, "{case}");
            let mut months_now = months(&jen).await?;
            if asks {
                months_now.retain(|(month, ..)| month != "2027-02");
                assert_eq!(months_now, months_of_the_fix, "{case}");
            } else {
                assert_eq!(months_now, months_before, "{case}");
            }
        }
    }
    Ok(())
}

/// A debt from before that the day wrote follows its payment, and never touches a debt of another day.
#[laravel::test]
async fn a_debt_from_before_stays_in_step_with_its_payment(app: Application) -> laravel::Result<()> {
    const TUESDAY: &str = "2027-01-19";
    let too_much = "Romy owes 150 and can not pay 200. The rest is a sale of today.";
    // What Romy owes after the payment of 150 becomes each of these, or why it does not.
    for (position, (wrote_a_debt, owes_100_more, owed, after)) in [
        (true, false, 0, [Ok(0), Ok(0), Ok(0), Ok(0)]),
        (true, true, 100, [Ok(100), Ok(100), Ok(100), Ok(100)]),
        (false, false, 0, [Ok(60), Ok(30), Ok(150), Err(too_much)]),
        (false, true, 100, [Ok(160), Ok(130), Ok(250), Ok(50)]),
    ]
    .into_iter()
    .enumerate()
    {
        let slug = format!("carinderia-{position}").leak();
        let (jen, shop_id) = Business::carinderia_with_numbers(&app, slug).await?;
        let mut monday = jen.evening_of_the_carinderia(shop_id).await?;
        if !wrote_a_debt {
            let lines = monday["not_paid"].as_array_mut().expect("lines");
            lines.push(json!({ "person": "Romy", "amount": "150" }));
        }
        jen.done("day.close", "day-key-1", monday, json!({})).await?;
        let tuesday = json!({
            "shop": shop_id, "day": TUESDAY, "drawer_now": "4,000",
            "old_debts_paid": [{ "person": "Romy", "amount": "150" }],
        });
        let owed_before = json!({ "owed_before": { "romy": true } });
        let answers = if wrote_a_debt { owed_before } else { json!({}) };
        jen.done("day.close", "day-key-2", tuesday, answers).await?;
        if owes_100_more {
            let more = json!({ "not_paid": [{ "person": "Romy", "amount": "100" }] });
            jen.done("day.fix", "fix-key-0", of_monday(shop_id, more), json!({}))
                .await?;
        }
        let romy = person_id(&jen, "Romy").await?;
        let owes = async || -> laravel::Result<i64> {
            let owed: Option<Decimal> = db::query!(
                "SELECT SUM(l.debit - l.credit) FROM journal_lines l JOIN accounts a ON a.id = l.account_id
                 WHERE l.party_id = {romy} AND a.account_number = {OWED_TO_US}"
            )
            .scalar()
            .await?;
            Ok(owed.expect("a balance").to_i64().expect("whole pesos"))
        };
        assert_eq!(owes().await?, owed);
        let (shown, before) = (show(&jen, shop_id, TUESDAY).await?, accounts(&jen).await?);
        let payment = line(&shown, "old_debts_paid", "Romy");
        // The last one is a second payment of 50, which is also 200 together.
        for (number, (changes, after)) in [
            (json!({ "line": payment, "amount": "90" }), after[0]),
            (json!({ "line": payment, "amount": "120" }), after[1]),
            (json!({ "line": payment, "amount": "0" }), after[2]),
            (json!({ "line": payment, "amount": "200" }), after[3]),
            (json!({ "person": "Romy", "amount": "50" }), after[3]),
        ]
        .into_iter()
        .enumerate()
        {
            let case = format!("{wrote_a_debt} {owes_100_more} {changes}");
            let fix = json!({ "shop": shop_id, "day": TUESDAY, "old_debts_paid": [changes] });
            let key = format!("fix-key-{}", number + 1);
            let answer = jen.press("day.fix", &key, fix, json!({})).await?;
            match after {
                Ok(after) => {
                    assert_eq!(answer["answer"], "done", "{case}: {answer}");
                    assert_eq!(owes().await?, after, "{case}");
                    undone(&jen, answer["receipt"]["id"].as_str().expect("a receipt")).await?;
                }
                Err(why) => assert_eq!(said(&answer), why, "{case}: {answer}"),
            }
            assert_eq!(owes().await?, owed, "{case}");
            assert_eq!(accounts(&jen).await?, before, "{case}");
            assert_eq!(show(&jen, shop_id, TUESDAY).await?, shown, "{case}");
        }
        if !wrote_a_debt && !owes_100_more {
            // What the answer says to write is taken.
            let fix = |payment: &Value, amount: &str| {
                let line = json!({ "line": payment, "amount": amount });
                json!({ "shop": shop_id, "day": TUESDAY, "old_debts_paid": [line] })
            };
            jen.done("day.fix", "fix-key-8", fix(&payment, "90"), json!({})).await?;
            let payment = line(&show(&jen, shop_id, TUESDAY).await?, "old_debts_paid", "Romy");
            let refused = jen
                .press("day.fix", "fix-key-9", fix(&payment, "200"), json!({}))
                .await?;
            assert_eq!(
                said(&refused),
                "Romy owes 150 and can not pay 200. Write at most 150: the rest is a sale of today."
            );
            jen.done("day.fix", "fix-key-9", fix(&payment, "150"), json!({}))
                .await?;
        }
    }
    Ok(())
}
