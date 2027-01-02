//! The closing of a day, from the card to the books.

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use shop::{Business, with};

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
const CAPITAL: &str = "30100";
const OWNER_TOOK: &str = "30300";
const SOLD: &str = "40100";
const COST_OF_FOOD: &str = "50100";
const COSTS: &str = "60100";
const HELPERS: &str = "60500";
const GAP: &str = "80200";

async fn carinderia(app: &Application) -> laravel::Result<(Business, Uuid)> {
    Business::carinderia_with_numbers(app, "carinderia").await
}

async fn close(jen: &Business, key: &str, evening: Value, answers: Value) -> laravel::Result<Value> {
    jen.press("day.close", key, evening, answers).await
}

/// What the answer of the door says to the person.
fn said(answer: &Value) -> &str {
    let words = answer.get("why").or(answer.get("words"));
    let words = words.or(answer.get("blanks").and_then(|blanks| blanks[0].get("why")));
    words.and_then(Value::as_str).unwrap_or("")
}

#[laravel::test]
async fn jen_closes_her_day(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let [entries, _, _, receipts, ..] = jen.everything().await?;
    let answer = close(
        &jen,
        "day-key-1",
        jen.evening_of_the_carinderia(shop_id).await?,
        json!({}),
    )
    .await?;
    assert_eq!(answer["answer"], "done", "{answer}");
    assert_eq!(answer["receipt"]["records"][0]["entries"], 5);
    let [entries_now, _, _, receipts_now, days, sales, costs, ..] = jen.everything().await?;
    assert_eq!((entries_now - entries, receipts_now - receipts), (5, 1));
    // Three people owed from before, then the total and Dodong. The bill of the first day is a row in costs too.
    assert_eq!((days, sales, costs), (1, 5, 4));

    assert_eq!(
        jen.balances([DRAWER, BOX, GCASH, BANK]).await?,
        [2_700, 6_400, 14_669, 45_571]
    );
    assert_eq!(jen.balances([OWED_TO_US, SOLD]).await?, [905, -3_850]);
    // The 300 is not a cost.
    assert_eq!(
        jen.balances([COST_OF_FOOD, HELPERS, COSTS, OWNER_TOOK]).await?,
        [1_500, 500, 90, 300]
    );

    let id = jen.id;
    let sides: Vec<Decimal> = db::query!(
        "SELECT SUM(l.debit) FROM entry_sources e JOIN journal_lines l ON l.journal_header_id = e.journal_id
         WHERE e.workspace_id = {id} AND e.record_type = 'shop_day'
         GROUP BY e.journal_id ORDER BY 1 DESC"
    )
    .select_as()
    .await?;
    assert_eq!(sides, [3_850, 2_090, 570, 300, 150].map(Decimal::from));
    let day: Option<(Decimal, Decimal, Decimal, Option<Decimal>, i32, i64)> = db::query!(
        "SELECT start_amount, counted_amount, stays_for_tomorrow, should_be, rev, saved_by FROM shop_days
         WHERE workspace_id = {id} AND state = 'saved' AND saved_at = '2027-01-20T04:00:00Z'"
    )
    .select_one_as()
    .await?;
    let [morning, counted, stays] = [2_700, 3_270, 2_700].map(Decimal::from);
    assert_eq!(day, Some((morning, counted, stays, None, 1, jen.owner.id as i64)));
    Ok(())
}

#[laravel::test]
async fn the_carwash_and_software_close_too(app: Application) -> laravel::Result<()> {
    let (luz, shop_id) = Business::before_the_start(&app, "carwash", "The Carwash", json!({})).await?;
    let start = luz.start_of_the_carwash(shop_id).await?;
    luz.done("start.numbers", "start-key-1", start, json!({})).await?;
    let evening = luz.evening_of_the_carwash(shop_id).await?;
    luz.done("day.close", "day-key-1", evening, json!({})).await?;
    assert_eq!(
        luz.balances([DRAWER, BOX, GCASH, BANK]).await?,
        [1_000, 14_650, 16_890, 83_580]
    );
    assert_eq!(
        luz.balances([OWED_TO_US, SOLD, HELPERS, COSTS]).await?,
        [1_030, -4_200, 1_200, 250]
    );

    let no_drawer = json!({ "drawer": false, "box_at_home": false, "stays_in_drawer": "" });
    let (keeper, shop_id) = Business::before_the_start(&app, "software", "The Software", no_drawer).await?;
    let start = json!({
        "shop": shop_id,
        "first_day": "2027-01-18",
        "places": keeper.places(&[(GCASH, "22,540"), (BANK, "65,720")]).await?,
        "owed_to_us": [
            { "person": "Green Gate School", "amount": "30,000" },
            { "person": "Blue Door Hardware", "amount": "20,000" },
            { "person": "Corner Dental Clinic", "amount": "1,500" },
            { "person": "Corner Dental Clinic", "amount": "1,500" },
            { "person": "River Print Shop", "amount": "1,500" },
        ],
    });
    keeper.done("start.numbers", "start-key-1", start, json!({})).await?;
    assert_eq!(keeper.balances([OWED_TO_US, CAPITAL]).await?, [54_500, -142_760]);
    let evening = json!({
        "shop": shop_id,
        "day": "2027-01-18",
        "wallet_in": keeper.places(&[(GCASH, "5,000")]).await?,
        "old_debts_paid": [
            { "person": "Green Gate School", "amount": "29,400", "place": keeper.place(BANK).await? },
        ],
    });
    keeper.done("day.close", "day-key-1", evening, json!({})).await?;
    assert_eq!(
        keeper.balances([GCASH, BANK, OWED_TO_US, SOLD]).await?,
        [27_540, 95_120, 25_100, -5_000]
    );
    Ok(())
}

#[laravel::test]
async fn a_day_has_one_total(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    let first = jen.done("day.close", "day-key-1", evening.clone(), json!({})).await?;
    let other = with(evening.clone(), json!({ "drawer_now": "3,300" }));
    let refused = close(&jen, "day-key-2", other, json!({})).await?;
    assert_eq!(refused["answer"], "refused", "{refused}");
    assert_eq!(said(&refused), "2027-01-18 is saved already. Nothing was changed.");
    assert_eq!(refused["receipt"]["id"], json!(first));
    assert_eq!(refused["receipt"]["blanks"]["drawer_now"], "3270");
    let again = close(&jen, "day-key-1", evening, json!({})).await?;
    assert_eq!(again["answer"], "already_done", "{again}");

    let (id, new_id) = (jen.id, str::uuid());
    let second = db::query!(
        "INSERT INTO sales (id, workspace_id, shop_id, kind, day, total, currency)
         VALUES ({new_id}, {id}, {shop_id}, 'day_total', '2027-01-18', 1, 'PHP')"
    )
    .insert()
    .await
    .expect_err("the day has its total");
    assert!(db::is_unique_violation(&second), "{second:?}");
    Ok(())
}

#[laravel::test]
async fn an_unpaid_plate_is_inside_the_total(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    jen.done("day.close", "day-key-1", evening, json!({})).await?;
    let id = jen.id;
    let sales: Vec<(String, Decimal, Option<String>, bool)> = db::query!(
        "SELECT s.kind, s.total, p.name, s.inside_sale_id = t.id
         FROM sales s
         LEFT JOIN parties p ON p.id = s.person_id
         JOIN sales t ON t.workspace_id = s.workspace_id AND t.kind = 'day_total'
         WHERE s.workspace_id = {id} AND s.kind <> 'old_debt'
         ORDER BY s.kind"
    )
    .select_as::<(String, Decimal, Option<String>, Option<bool>)>()
    .await?
    .into_iter()
    .map(|(kind, total, name, is_inside)| (kind, total, name, is_inside == Some(true)))
    .collect();
    let total = ("day_total".to_string(), Decimal::from(3_850), None, false);
    let plate = (
        "unpaid".to_string(),
        Decimal::from(260),
        Some("Dodong".to_string()),
        true,
    );
    assert_eq!(sales, [total, plate]);
    assert_eq!(jen.balances([SOLD]).await?, [-3_850]);
    Ok(())
}

#[laravel::test]
async fn ice_said_again_is_asked_once(app: Application) -> laravel::Result<()> {
    for (slug, is_another_one, costs, sold) in [("same", false, 90, -3_850), ("another", true, 180, -3_940)] {
        let (jen, shop_id) = Business::carinderia_with_numbers(&app, slug).await?;
        jen.done("cost.save", "ice-key-1", jen.ice(shop_id).await?, json!({}))
            .await?;
        let mut evening = jen.evening_of_the_carinderia(shop_id).await?;
        let asked = close(&jen, "day-key-1", evening.clone(), json!({})).await?;
        assert_eq!(asked["question"], "another_one", "{asked}");
        assert_eq!(
            said(&asked),
            "Ice 90 is saved for 2027-01-18 already. Is this another one? If not, leave it out."
        );
        if !is_another_one {
            evening["paid_out"].as_array_mut().expect("lines").pop();
        }
        let answers = json!({ "another_one": is_another_one });
        jen.done("day.close", "day-key-1", evening, answers).await?;
        assert_eq!(
            jen.balances([COSTS, SOLD, DRAWER]).await?,
            [costs, sold, 2_700],
            "{slug}"
        );
    }
    Ok(())
}

#[laravel::test]
async fn a_person_can_not_pay_more_than_owed(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let evening = with(
        jen.evening_of_the_carinderia(shop_id).await?,
        json!({ "old_debts_paid": [{ "person": "Tess", "amount": "250" }, { "person": "tess", "amount": "150" }] }),
    );
    let asked = close(&jen, "day-key-1", evening.clone(), json!({})).await?;
    assert_eq!(asked["question"], "check_numbers", "{asked}");
    assert_eq!(
        said(&asked),
        "Tess owes 350 and can not pay 400. Write at most 350: the rest is a sale of today."
    );
    // Her other debt is of a later day, so it was not there to pay on January 18.
    let later = json!({
        "shop": shop_id, "day": "2027-01-19", "drawer_start": "", "drawer_now": "2,700",
        "not_paid": [{ "person": "Tess", "amount": "50" }],
    });
    jen.done("day.close", "day-key-2", later, json!({})).await?;
    let asked = close(&jen, "day-key-1", evening, json!({})).await?;
    assert_eq!(asked["question"], "check_numbers", "{asked}");
    Ok(())
}

#[laravel::test]
async fn a_person_is_in_one_list_of_an_evening(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    jen.done("cost.save", "ice-key-1", jen.ice(shop_id).await?, json!({}))
        .await?;
    let id = jen.id;
    let tess: Option<Uuid> = db::query!("SELECT id FROM parties WHERE workspace_id = {id} AND name = 'Tess'")
        .scalar()
        .await?;
    let tess = tess.expect("Tess");
    let evening = json!({ "shop": shop_id, "day": "2027-01-18", "drawer_now": "3,010" });
    for (owes, pays, amount) in [
        (json!("Tess"), json!("Tess"), "50"),
        (json!("Tess"), json!("tess"), "400"),
        (json!(tess), json!("Tess"), "50"),
        (json!("Tess"), json!(tess), "50"),
    ] {
        // The ice is saved already, and nobody is asked about it first.
        let both = json!({
            "paid_out": [{ "what": "Ice", "amount": "90" }],
            "not_paid": [{ "person": owes, "amount": "50" }],
            "old_debts_paid": [{ "person": pays, "amount": amount }],
        });
        let refused = close(&jen, "day-key-1", with(evening.clone(), both), json!({})).await?;
        assert_eq!(
            (&refused["answer"], said(&refused)),
            (
                &json!("refused"),
                "Tess is in 'not paid' and in 'paid an old debt' today. What they bought and paid today is a normal sale. Write only what they still owe, or only what they paid of their old debt."
            )
        );
    }
    let paid = json!({ "old_debts_paid": [{ "person": "Tess", "amount": "350" }] });
    jen.done("day.close", "day-key-1", with(evening, paid), json!({}))
        .await?;
    // Kiko and Nene owe 445. The drawer has 50 more than it began with, the ice and the old debt.
    assert_eq!(jen.balances([OWED_TO_US, SOLD]).await?, [445, -50]);
    Ok(())
}

/// The Carinderia whose first numbers know the places and nothing about Tess.
async fn without_debts(app: &Application, slug: &'static str) -> laravel::Result<(Business, Uuid)> {
    let (jen, shop_id) = Business::before_the_start(app, slug, "The Carinderia", json!({})).await?;
    let start = with(
        jen.start_of_the_carinderia(shop_id).await?,
        json!({ "first_day": "2027-01-15", "owed_to_us": [{ "person": "Tess", "amount": "" }] }),
    );
    jen.done("start.numbers", "start-key-1", start, json!({})).await?;
    Ok((jen, shop_id))
}

#[laravel::test]
async fn a_debt_we_did_not_know(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = without_debts(&app, "yes").await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    let asked = close(&jen, "day-key-1", evening.clone(), json!({})).await?;
    assert_eq!(
        (&asked["question"], &asked["person"]),
        (&json!("owed_before"), &json!("tess"))
    );
    assert_eq!(said(&asked), "Did Tess owe this from before?");
    let answer = close(&jen, "day-key-1", evening, json!({ "owed_before": { "tess": true } })).await?;
    assert_eq!(answer["answer"], "done", "{answer}");
    let entries = answer["receipt"]["records"].as_array().expect("records").iter();
    assert_eq!(
        entries.map(|record| record["entries"].clone()).collect::<Vec<_>>(),
        [5, 1]
    );
    assert_eq!(jen.balances([SOLD, OWED_TO_US, CAPITAL]).await?, [-3_850, 260, -66_990]);
    let id = jen.id;
    let debt: Option<(String, Decimal)> = db::query!(
        "SELECT h.entry_date::text, l.debit FROM entry_sources e
         JOIN journal_headers h ON h.id = e.journal_id
         JOIN journal_lines l ON l.journal_header_id = h.id AND l.debit > 0
         JOIN parties p ON p.id = l.party_id AND p.name = 'Tess'
         WHERE e.workspace_id = {id} AND e.record_type = 'sale'"
    )
    .select_one_as()
    .await?;
    assert_eq!(debt, Some(("2027-01-15".into(), Decimal::from(150))));

    let (jen, shop_id) = without_debts(&app, "no").await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    jen.done(
        "day.close",
        "day-key-1",
        evening,
        json!({ "owed_before": { "tess": false } }),
    )
    .await?;
    assert_eq!(jen.balances([SOLD, OWED_TO_US, DRAWER]).await?, [-4_000, 260, 2_700]);
    Ok(())
}

/// The table in docs/plans/blueprint/steps/step-1.md, "An old debt that is paid".
#[laravel::test]
async fn every_row_of_the_table_of_an_old_debt(app: Application) -> laravel::Result<()> {
    let (yes, no) = (
        json!({ "owed_before": { "tess": true } }),
        json!({ "owed_before": { "tess": false } }),
    );
    // The bank has no number of its own in this evening, and GCash has 780. Sold without the 150 is 3,850 there.
    for (slug, owed, has_start, place, answers, answer, sold) in [
        ("owes-enough", "350", true, DRAWER, json!({}), "done", -3_850),
        ("owes-less", "100", true, DRAWER, yes.clone(), "check_numbers", 0),
        ("not-known", "", true, DRAWER, json!({}), "owed_before", 0),
        ("yes", "", true, DRAWER, yes.clone(), "done", -3_850),
        ("yes-no-first-day", "", false, DRAWER, yes.clone(), "done", -3_850),
        ("no-in-the-drawer", "", true, DRAWER, no.clone(), "done", -4_000),
        ("no-in-gcash", "", true, GCASH, no.clone(), "done", -4_000),
        ("no-in-the-bank", "", true, BANK, no.clone(), "done", -4_150),
        ("yes-in-the-bank", "", true, BANK, yes.clone(), "done", -4_000),
    ] {
        let (jen, shop_id) = Business::before_the_start(&app, slug, "The Carinderia", json!({})).await?;
        if has_start {
            let tess = json!({ "owed_to_us": [{ "person": "Tess", "amount": owed }] });
            let start = with(jen.start_of_the_carinderia(shop_id).await?, tess);
            jen.done("start.numbers", "start-key-1", start, json!({})).await?;
        }
        let paid = [json!({ "person": "Tess", "amount": "150", "place": jen.place(place).await? })];
        let mut answers = answers;
        if owed == "100" {
            // She is known already, so her answer has her ID. It changes nothing here.
            answers = json!({ "owed_before": { "somebody else": true } });
        }
        let evening = with(
            jen.evening_of_the_carinderia(shop_id).await?,
            json!({ "old_debts_paid": paid, "drawer_start": "2,700" }),
        );
        let given = close(&jen, "day-key-1", evening, answers).await?;
        let kind = given.get("question").unwrap_or(&given["answer"]);
        assert_eq!(kind, answer, "{slug}: {given}");
        assert_eq!(jen.balances([SOLD]).await?, [sold], "{slug}");
    }
    Ok(())
}

/// The table in docs/plans/blueprint/steps/step-1.md, "What day.close answers".
#[laravel::test]
async fn every_row_of_the_table_of_the_closing(app: Application) -> laravel::Result<()> {
    let none = json!({});
    let words = json!({ "gap": "A customer got too much change" });
    // Each row changes the evening of the Carinderia. It sold 3,850 by the money.
    for (slug, changes, answers, answer, says) in [
        ("empty-morning", json!({ "drawer_start": "" }), none.clone(), "done", ""),
        (
            "same-morning",
            json!({ "drawer_start": "2,700.00" }),
            none.clone(),
            "done",
            "",
        ),
        (
            "another-morning",
            json!({ "drawer_start": "2,500" }),
            none.clone(),
            "check_numbers",
            "The drawer began with 2700, by the numbers before this day. Write 2700, and also what was taken out or put in since.",
        ),
        (
            "not-counted",
            json!({ "drawer_now": "" }),
            none.clone(),
            "needs_blank",
            "Count the drawer.",
        ),
        (
            "below-zero",
            json!({ "drawer_now": "100", "stays_for_tomorrow": "" }),
            none.clone(),
            "check_numbers",
            "Cash on Hand would have sold -360. Check its numbers, what was paid out, and the old debts.",
        ),
        (
            "stays-too-much",
            json!({ "stays_for_tomorrow": "3,271" }),
            none.clone(),
            "check_numbers",
            "3271 can not stay for tomorrow: there is 3270 in the drawer.",
        ),
        (
            "nothing-for-the-box",
            json!({ "stays_for_tomorrow": "" }),
            none.clone(),
            "done",
            "",
        ),
        ("it-fits", json!({ "said_total": "3,850" }), none.clone(), "done", ""),
        (
            "small-gap",
            json!({ "said_total": "3,949.99" }),
            none.clone(),
            "done",
            "",
        ),
        (
            "gap-short",
            json!({ "said_total": "3,950" }),
            none.clone(),
            "gap",
            "The money says 3850 and the other number says 3950: 100 is missing. What happened?",
        ),
        (
            "gap-over",
            json!({ "said_total": "3,750" }),
            json!({ "gap": "  " }),
            "gap",
            "The money says 3850 and the other number says 3750: 100 is too much. What happened?",
        ),
        ("gap-answered", json!({ "said_total": "3,950" }), words, "done", ""),
        (
            "tomorrow",
            json!({ "day": "2027-01-21" }),
            none.clone(),
            "refused",
            "This day is after today.",
        ),
        (
            "before-the-first-day",
            json!({ "day": "2027-01-17" }),
            none.clone(),
            "refused",
            "The first day of this shop is 2027-01-18. Choose that day or a later one.",
        ),
        (
            "nobody-gave-the-deposit",
            json!({ "money_in_no_sale": [{ "why": "deposit", "amount": "1,000" }] }),
            none.clone(),
            "needs_blank",
            "Name the person for a deposit and for borrowed money, and nobody for money of the owner.",
        ),
        (
            "zero",
            json!({ "not_paid": [{ "person": "Dodong", "amount": "0" }] }),
            none.clone(),
            "needs_blank",
            "Write an amount above zero, or leave the line out.",
        ),
    ] {
        let (jen, shop_id) = Business::carinderia_with_numbers(&app, slug).await?;
        let evening = with(jen.evening_of_the_carinderia(shop_id).await?, changes);
        let given = close(&jen, "day-key-1", evening, answers).await?;
        let kind = given.get("question").unwrap_or(&given["answer"]);
        assert_eq!((kind.as_str(), said(&given)), (Some(answer), says), "{slug}: {given}");
    }

    let (jen, shop_id) = carinderia(&app).await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    let counted_twice = json!({ "wallet_in": jen.places(&[(DRAWER, "780")]).await? });
    let given = close(&jen, "day-key-1", with(evening.clone(), counted_twice), json!({})).await?;
    assert_eq!(said(&given), "The drawer is counted. Leave it out here.", "{given}");
    jen.closed_until("2027-01-18").await?;
    let given = close(&jen, "day-key-1", evening, json!({ "write_today": true })).await?;
    assert_eq!(
        said(&given),
        "The books are closed until 2027-01-18. Choose a later day, or ask the person who closed them."
    );
    Ok(())
}

#[laravel::test]
async fn a_shop_without_a_drawer_or_a_box_leaves_their_blanks_empty(app: Application) -> laravel::Result<()> {
    let no_drawer = json!({ "drawer": false, "stays_in_drawer": "" });
    let (keeper, shop_id) = Business::before_the_start(&app, "software", "The Software", no_drawer).await?;
    let day = json!({ "shop": shop_id, "day": "2027-01-18" });
    let drawer = json!({ "drawer_start": "1", "drawer_now": "1", "i_took": "1", "stays_for_tomorrow": "1" });
    let answer = close(&keeper, "day-key-1", with(day.clone(), drawer), json!({})).await?;
    let needs = answer["blanks"].as_array().expect("blanks").iter();
    let needs: Vec<&str> = needs.filter_map(|blank| blank["name"].as_str()).collect();
    assert_eq!(needs, ["drawer_start", "drawer_now", "i_took", "stays_for_tomorrow"]);
    let no_place = json!({ "paid_out": [{ "what": "Rent", "amount": "10" }] });
    let answer = close(&keeper, "day-key-1", with(day, no_place), json!({})).await?;
    assert_eq!(said(&answer), "This shop has no drawer. Choose a place in each line.");

    let (jen, shop_id) =
        Business::before_the_start(&app, "no-box", "The Carinderia", json!({ "box_at_home": false })).await?;
    let evening = json!({ "shop": shop_id, "day": "2027-01-18", "drawer_now": "3,000", "stays_for_tomorrow": "2,700" });
    let answer = close(&jen, "day-key-1", evening.clone(), json!({})).await?;
    assert_eq!(said(&answer), "This shop has no box at home. Leave this empty.");
    let evening = with(evening, json!({ "stays_for_tomorrow": "" }));
    let answer = close(&jen, "day-key-1", evening.clone(), json!({})).await?;
    assert_eq!(said(&answer), "Write what was in the drawer in the morning.");
    jen.done(
        "day.close",
        "day-key-1",
        with(evening, json!({ "drawer_start": "2,000" })),
        json!({}),
    )
    .await?;
    assert_eq!(jen.balances([SOLD]).await?, [-1_000]);
    Ok(())
}

#[laravel::test]
async fn a_gap_goes_to_drawer_short_or_over(app: Application) -> laravel::Result<()> {
    for (slug, drawer_now, answers, cash, gap) in [
        ("shown", "5,910", json!({}), 5_910, 50),
        ("answered", "5,860", json!({ "gap": "I do not know" }), 5_860, 100),
    ] {
        let (luz, shop_id) = Business::before_the_start(&app, slug, "The Carwash", json!({})).await?;
        let evening = json!({
            "shop": shop_id,
            "day": "2027-01-16",
            "drawer_start": "1,000",
            "drawer_now": drawer_now,
            "wallet_in": luz.places(&[(GCASH, "610")]).await?,
            "said_total": "5,570",
        });
        luz.done("day.close", "day-key-1", evening, answers).await?;
        assert_eq!(
            luz.balances([DRAWER, GCASH, GAP, SOLD]).await?,
            [cash, 610, gap, -5_570],
            "{slug}"
        );
        let id = luz.id;
        let day: Option<(Decimal, Decimal, Option<String>)> =
            db::query!("SELECT gap, should_be, gap_answer FROM shop_days WHERE workspace_id = {id}")
                .select_one_as()
                .await?;
        let answer = (gap == 100).then(|| "I do not know".to_string());
        assert_eq!(day, Some((Decimal::from(gap), Decimal::from(5_960), answer)), "{slug}");
    }
    Ok(())
}

#[laravel::test]
async fn money_that_is_no_sale_has_its_own_entry(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let evening = with(
        jen.evening_of_the_carinderia(shop_id).await?,
        json!({
            "drawer_now": "4,970",
            "money_in_no_sale": [
                { "why": "deposit", "amount": "1,000", "person": "Lorna" },
                { "why": "owner_put", "amount": "700" },
                { "why": "borrowed", "amount": "5,000", "person": "Luz", "place": jen.place(BANK).await? },
            ],
        }),
    );
    jen.done("day.close", "day-key-1", evening, json!({})).await?;
    assert_eq!(
        jen.balances([SOLD, "20200", "20300", CAPITAL]).await?,
        [-3_850, -1_000, -5_000, -68_335]
    );
    assert_eq!(jen.balances([DRAWER, BOX, BANK]).await?, [2_700, 8_100, 50_571]);
    Ok(())
}

#[laravel::test]
async fn yesterday_missing_is_said_first(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = without_debts(&app, "carinderia").await?;
    // The first day is Friday, January 15. The Carinderia is closed every Sunday, which is January 17.
    let look = async |day: &str| {
        let evening = json!({ "shop": shop_id, "day": day, "drawer_now": "2,700" });
        let look = json!({
            "action": "day.close", "version": 1, "repeat_key": "day-look-1", "save": false, "blanks": evening,
        });
        jen.knock(&jen.owner, look).await.json()
    };
    let missing = look("2027-01-19").await;
    assert_eq!(
        missing["open_days_before"],
        json!(["2027-01-15", "2027-01-16", "2027-01-18"]),
        "{missing}"
    );
    let evening = json!({ "shop": shop_id, "day": "2027-01-16", "drawer_now": "2,700" });
    jen.done("day.close", "day-key-1", evening, json!({})).await?;
    let missing = look("2027-01-19").await;
    assert_eq!(missing["open_days_before"], json!(["2027-01-15", "2027-01-18"]));
    assert_eq!(look("2027-01-15").await["open_days_before"], json!([]));
    Ok(())
}

#[laravel::test]
async fn a_missing_day_ends_with_what_the_next_one_began_with(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = without_debts(&app, "carinderia").await?;
    let day = |day: &str, now: &str, stays: &str| json!({ "shop": shop_id, "day": day, "drawer_now": now, "stays_for_tomorrow": stays });
    // Ice of the day between comes out of what the missing day left.
    let ice = with(jen.ice(shop_id).await?, json!({ "day": "2027-01-16" }));
    jen.done("cost.save", "ice-key-1", ice, json!({})).await?;
    jen.done("day.close", "day-key-1", day("2027-01-18", "3,000", "2,700"), json!({}))
        .await?;
    for (stays, answer) in [("2,610", "question"), ("", "question"), ("2,700", "done")] {
        let given = close(&jen, "day-key-2", day("2027-01-15", "3,500", stays), json!({})).await?;
        assert_eq!(given["answer"], answer, "{given}");
        if answer == "question" {
            assert_eq!(said(&given), "Write 2,700 as what stays for tomorrow.");
        }
    }
    assert_eq!(jen.balances([DRAWER, SOLD]).await?, [2_700, -1_190]);
    // The next day begins with what stayed, and the first numbers do not count again.
    jen.done("day.close", "day-key-3", day("2027-01-19", "2,800", ""), json!({}))
        .await?;
    assert_eq!(jen.balances([DRAWER, SOLD]).await?, [2_800, -1_290]);
    Ok(())
}

/// Rule I in the table "What a saved day locks" in docs/plans/blueprint/steps/step-1.md.
#[laravel::test]
async fn a_morning_that_is_typed_is_the_first_number_of_the_drawer(app: Application) -> laravel::Result<()> {
    for (slug, typed, import, entries, drawer, capital) in [
        ("typed", "2,000", 0, 3, 500, -2_000),
        ("zero", "0", 0, 2, 0, 0),
        ("imported", "2,000", 2_000, 2, 500, -2_000),
    ] {
        let (jen, shop_id) = Business::before_the_start(&app, slug, "The Carinderia", json!({})).await?;
        if import > 0 {
            jen.imported("2027-01-10", DRAWER, CAPITAL, import).await?;
        }
        let evening = |day: &str| {
            json!({
                "shop": shop_id, "day": day, "drawer_start": typed, "drawer_now": drawer.to_string(), "i_took": "2,500",
            })
        };
        let closed = jen
            .press("day.close", "day-key-1", evening("2027-01-18"), json!({}))
            .await?;
        assert_eq!(closed["receipt"]["records"][0]["entries"], entries, "{slug}: {closed}");
        assert_eq!(jen.balances([DRAWER, CAPITAL]).await?, [drawer, capital], "{slug}");

        // It is the first number, so nothing is in the drawer before its day.
        for earlier in [
            evening("2027-01-16"),
            json!({ "shop": shop_id, "day": "2027-01-16", "drawer_start": "", "drawer_now": "0" }),
        ] {
            let refused = close(&jen, "day-key-2", earlier, json!({})).await?;
            assert_eq!(
                said(&refused),
                "This is before the first day of Cash on Hand, 2027-01-18."
            );
        }
        let ice = with(
            jen.ice(shop_id).await?,
            json!({ "day": "2027-01-16", "paid_from": jen.place(DRAWER).await? }),
        );
        let refused = jen.press("cost.save", "ice-key-1", ice, json!({})).await?;
        assert_eq!(said(&refused), "A later day is saved. Take the days back first.");

        let receipt = closed["receipt"]["id"].as_str().expect("a receipt");
        assert_eq!(jen.undo(receipt, json!({})).await?["answer"], "done");
        assert_eq!(jen.balances([DRAWER, CAPITAL]).await?, [import, -import], "{slug}");
        if import == 0 {
            let numbers = json!({
                "shop": shop_id, "first_day": "2027-01-10", "places": jen.places(&[(DRAWER, "700")]).await?,
            });
            jen.done("start.numbers", "start-key-1", numbers, json!({})).await?;
            assert_eq!(jen.balances([DRAWER]).await?, [700]);
        }
    }

    // What the drawer paid before that day is closed or taken back first.
    let (jen, shop_id) = Business::before_the_start(&app, "ice", "The Carinderia", json!({})).await?;
    let ice = with(jen.ice(shop_id).await?, json!({ "day": "2027-01-16" }));
    jen.done("cost.save", "ice-key-1", ice, json!({})).await?;
    let evening = |day: &str| json!({ "shop": shop_id, "day": day, "drawer_start": "500", "drawer_now": "500" });
    let refused = close(&jen, "day-key-1", evening("2027-01-18"), json!({})).await?;
    assert_eq!(
        said(&refused),
        "Ice 90 on 2027-01-16 in Cash on Hand is before this first day. Pick an earlier first day, or take that back first."
    );
    jen.done("day.close", "day-key-2", evening("2027-01-16"), json!({}))
        .await?;
    jen.done("day.close", "day-key-1", evening("2027-01-18"), json!({}))
        .await?;
    Ok(())
}

#[laravel::test]
async fn a_morning_is_never_below_zero(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::before_the_start(&app, "carinderia", "The Carinderia", json!({})).await?;
    let evening =
        |day: &str, morning: &str| json!({ "shop": shop_id, "day": day, "drawer_start": morning, "drawer_now": "50" });
    jen.done("day.close", "day-key-4", evening("2027-01-04", "50"), json!({}))
        .await?;
    // The 6th is open too, and it is named only when the 5th is not below zero.
    for (key, day, amount) in [("ice-key-5", "2027-01-05", "90"), ("ice-key-6", "2027-01-06", "10")] {
        let ice = with(jen.ice(shop_id).await?, json!({ "day": day, "amount": amount }));
        jen.done("cost.save", key, ice, json!({})).await?;
    }
    for morning in ["", "0", "50", "1,000"] {
        for day in ["2027-01-06", "2027-01-07"] {
            let refused = close(&jen, "day-key-6", evening(day, morning), json!({})).await?;
            assert_eq!(
                (&refused["answer"], said(&refused)),
                (
                    &json!("refused"),
                    "Close 2027-01-05 first. More was paid from the drawer that day than was in it."
                ),
                "{day} {morning}"
            );
        }
    }
    for day in ["2027-01-05", "2027-01-06", "2027-01-07"] {
        jen.done("day.close", &format!("day-key-{day}"), evening(day, ""), json!({}))
            .await?;
    }
    assert_eq!(jen.balances([SOLD]).await?, [-100]);
    Ok(())
}

#[laravel::test]
async fn a_morning_below_zero_says_what_can_be_done(app: Application) -> laravel::Result<()> {
    for (slug, closed, words) in [
        (
            "open",
            "2026-12-30",
            "Close 2026-12-31 first. More was paid from the drawer that day than was in it.",
        ),
        (
            "closed",
            "2026-12-31",
            "On 2026-12-31 more was paid from the drawer than was in it, and the books are closed until 2026-12-31. Take that cost back, or open the books and close that day.",
        ),
    ] {
        let (jen, shop_id) = Business::before_the_start(&app, slug, "The Carinderia", json!({})).await?;
        let evening = |day: &str, morning: &str| json!({ "shop": shop_id, "day": day, "drawer_start": morning, "drawer_now": "50" });
        jen.done("day.close", "day-key-1", evening("2026-12-30", "50"), json!({}))
            .await?;
        let ice = with(jen.ice(shop_id).await?, json!({ "day": "2026-12-31" }));
        let ice = jen.done("cost.save", "ice-key-1", ice, json!({})).await?;
        jen.closed_until(closed).await?;
        let refused = close(&jen, "day-key-3", evening("2027-01-02", ""), json!({})).await?;
        assert_eq!((&refused["answer"], said(&refused)), (&json!("refused"), words));
        if slug == "open" {
            jen.done("day.close", "day-key-2", evening("2026-12-31", ""), json!({}))
                .await?;
        } else {
            let undone = jen.undo(&ice, json!({ "write_today": true })).await?;
            assert_eq!(undone["answer"], "done", "{undone}");
        }
        jen.done("day.close", "day-key-3", evening("2027-01-02", ""), json!({}))
            .await?;
        assert_eq!(jen.balances([DRAWER]).await?, [50], "{slug}");
    }
    Ok(())
}

/// Rule I again: the morning is compared with what the books held the evening before.
#[laravel::test]
async fn a_typed_morning_is_compared_with_the_evening_before(app: Application) -> laravel::Result<()> {
    for (slug, imports, entries, drawer) in [
        ("same-day", vec![("2027-01-18", DRAWER, CAPITAL, 50)], 1, 2_050),
        (
            "moved-out",
            vec![
                ("2027-01-10", DRAWER, CAPITAL, 2_000),
                ("2027-01-18", CAPITAL, DRAWER, 2_000),
            ],
            0,
            0,
        ),
    ] {
        let (jen, shop_id) = Business::before_the_start(&app, slug, "The Carinderia", json!({})).await?;
        for (day, debit, credit, amount) in imports {
            jen.imported(day, debit, credit, amount).await?;
        }
        let evening = json!({ "shop": shop_id, "day": "2027-01-18", "drawer_start": "2,000", "drawer_now": "2,000" });
        let closed = jen.press("day.close", "day-key-1", evening, json!({})).await?;
        assert_eq!(closed["receipt"]["records"][0]["entries"], entries, "{slug}: {closed}");
        assert_eq!(jen.balances([DRAWER, CAPITAL]).await?, [drawer, -drawer], "{slug}");
    }
    Ok(())
}

/// Rules G and I again.
#[laravel::test]
async fn a_balance_that_was_taken_back_is_not_in_the_books(app: Application) -> laravel::Result<()> {
    for (slug, has_numbers, morning) in [("numbers", true, ""), ("typed", false, "2,000")] {
        let (jen, shop_id) = Business::before_the_start(&app, slug, "The Carinderia", json!({})).await?;
        let wrong = jen.imported("2027-01-01", DRAWER, CAPITAL, 45_571).await?;
        jen.reversed(wrong, "2027-01-20").await?;
        let mut places = json!([]);
        if has_numbers {
            places = jen.places(&[(DRAWER, "2,000")]).await?;
        }
        let numbers = json!({ "shop": shop_id, "first_day": "2027-01-18", "places": places });
        jen.done("start.numbers", "start-key-1", numbers, json!({})).await?;
        let evening = json!({ "shop": shop_id, "day": "2027-01-18", "drawer_start": morning, "drawer_now": "2,000" });
        jen.done("day.close", "day-key-1", evening, json!({})).await?;
        assert_eq!(jen.balances([DRAWER, CAPITAL]).await?, [2_000, -2_000], "{slug}");
    }
    Ok(())
}

/// Rule C in the table "What a saved day locks" in docs/plans/blueprint/steps/step-1.md. Each answer is followed by what
/// it says.
#[laravel::test]
async fn a_line_before_the_first_number_says_what_can_be_done(app: Application) -> laravel::Result<()> {
    let open = "Ice 90 on 2026-12-20 in Cash on Hand is before this first day. Pick an earlier first day, or take that back first.";
    let closed = "Ice 90 on 2026-12-20 in Cash on Hand is before this first day, and the books are closed until 2026-12-31. Open the books first, or take that back if it is a cost of its own.";
    for (slug, action, closed_until, asks, words) in [
        ("open-day", "day.close", "2026-12-19", false, open),
        ("closed-day", "day.close", "2026-12-31", true, closed),
        ("open-start", "start.numbers", "2026-12-19", false, open),
        ("closed-start", "start.numbers", "2026-12-31", true, closed),
    ] {
        let (jen, shop_id) = Business::before_the_start(&app, slug, "The Carinderia", json!({})).await?;
        let ice = with(jen.ice(shop_id).await?, json!({ "day": "2026-12-20" }));
        let ice = jen.done("cost.save", "ice-key-1", ice, json!({})).await?;
        jen.closed_until(closed_until).await?;
        let blanks = if action == "day.close" {
            json!({ "shop": shop_id, "day": "2027-01-18", "drawer_start": "500", "drawer_now": "700" })
        } else {
            json!({ "shop": shop_id, "first_day": "2027-01-18", "places": jen.places(&[(DRAWER, "700")]).await? })
        };
        let refused = jen.press(action, "first-key-1", blanks.clone(), json!({})).await?;
        assert_eq!(
            (&refused["answer"], said(&refused)),
            (&json!("refused"), words),
            "{slug}"
        );

        let mut undone = jen.undo(&ice, json!({})).await?;
        if asks {
            assert_eq!(undone["question"], "closed_month", "{slug}: {undone}");
            undone = jen.undo(&ice, json!({ "write_today": true })).await?;
        }
        assert_eq!(undone["answer"], "done", "{slug}: {undone}");
        jen.done(action, "first-key-1", blanks, json!({})).await?;
        assert_eq!(jen.balances([DRAWER]).await?, [700], "{slug}");
    }

    // The other half of the answer in closed books: they are opened, and then that day is closed or is the first day.
    let (jen, shop_id) = Business::before_the_start(&app, "earlier", "The Carinderia", json!({})).await?;
    let ice = with(jen.ice(shop_id).await?, json!({ "day": "2026-12-20" }));
    jen.done("cost.save", "ice-key-1", ice, json!({})).await?;
    let evening = |day: &str| json!({ "shop": shop_id, "day": day, "drawer_start": "500", "drawer_now": "500" });
    jen.closed_until("2026-12-31").await?;
    let refused = close(&jen, "day-key-1", evening("2027-01-18"), json!({})).await?;
    assert_eq!(said(&refused), closed);
    jen.closed_until("2026-12-19").await?;
    for day in ["2026-12-20", "2027-01-18"] {
        jen.done("day.close", &format!("day-key-{day}"), evening(day), json!({}))
            .await?;
    }
    assert_eq!(jen.balances([DRAWER]).await?, [500]);

    let (jen, shop_id) = Business::before_the_start(&app, "earlier-start", "The Carinderia", json!({})).await?;
    let ice = with(jen.ice(shop_id).await?, json!({ "day": "2026-12-20" }));
    jen.done("cost.save", "ice-key-1", ice, json!({})).await?;
    let places = jen.places(&[(DRAWER, "700")]).await?;
    let numbers = |day: &str| json!({ "shop": shop_id, "first_day": day, "places": places });
    jen.closed_until("2026-12-31").await?;
    let refused = jen
        .press("start.numbers", "start-key-1", numbers("2027-01-18"), json!({}))
        .await?;
    assert_eq!(said(&refused), closed);
    jen.closed_until("2026-12-19").await?;
    jen.done("start.numbers", "start-key-1", numbers("2026-12-20"), json!({}))
        .await?;
    assert_eq!(jen.balances([DRAWER]).await?, [610]);
    Ok(())
}

#[laravel::test]
async fn an_old_debt_without_first_numbers_begins_on_the_day_of_the_payment(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::before_the_start(&app, "carinderia", "The Carinderia", json!({})).await?;
    app.travel_to("2027-01-21T10:00:00Z".parse::<Timestamp>()?);
    for day in 1..=20 {
        let evening = json!({
            "shop": shop_id, "day": format!("2027-01-{day:02}"), "drawer_now": "100",
            "drawer_start": if day == 1 { "100" } else { "" },
        });
        jen.done("day.close", &format!("day-key-{day}"), evening, json!({}))
            .await?;
    }
    let evening = json!({
        "shop": shop_id, "day": "2027-01-21", "drawer_now": "300",
        "old_debts_paid": [{ "person": "Tess", "amount": "150" }],
    });
    let yes = json!({ "owed_before": { "tess": true } });
    let receipt = jen.done("day.close", "day-key-21", evening, yes).await?;
    assert_eq!(jen.balances([SOLD, OWED_TO_US, CAPITAL]).await?, [-50, 0, -250]);
    let id = jen.id;
    let days: Vec<(String, String)> = db::query!(
        "SELECT l.debit::bigint::text || '/' || l.credit::bigint::text, h.entry_date::text FROM journal_lines l
         JOIN journal_headers h ON h.id = l.journal_header_id
         JOIN accounts a ON a.id = l.account_id AND a.account_number = {OWED_TO_US}
         WHERE l.workspace_id = {id}
         ORDER BY l.debit DESC"
    )
    .select_as()
    .await?;
    assert_eq!(
        days,
        [
            ("150/0".to_string(), "2027-01-21".to_string()),
            ("0/150".into(), "2027-01-21".into())
        ]
    );
    assert_eq!(jen.undo(&receipt, json!({})).await?["answer"], "done");
    // The typed morning of the first day stays.
    assert_eq!(jen.balances([OWED_TO_US, CAPITAL]).await?, [0, -100]);
    Ok(())
}

/// The last row of the table "An old debt that is paid" in docs/plans/blueprint/steps/step-1.md.
#[laravel::test]
async fn an_old_debt_beside_an_import_is_written_in_full_at_the_decided_price(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::before_the_start(&app, "carinderia", "The Carinderia", json!({})).await?;
    jen.imported("2027-01-10", OWED_TO_US, CAPITAL, 100).await?;
    let evening = json!({
        "shop": shop_id, "day": "2027-01-18", "drawer_start": "0", "drawer_now": "100",
        "old_debts_paid": [{ "person": "Tess", "amount": "100" }],
    });
    let yes = json!({ "owed_before": { "tess": true } });
    jen.done("day.close", "day-key-1", evening, yes).await?;
    let id = jen.id;
    let entries: Option<i64> = db::query!("SELECT COUNT(*) FROM entry_sources WHERE workspace_id = {id}")
        .scalar()
        .await?;
    assert_eq!(entries, Some(2));
    assert_eq!(
        jen.balances([OWED_TO_US, CAPITAL, SOLD, DRAWER]).await?,
        [100, -200, 0, 100]
    );
    Ok(())
}

/// The rows of "A later day is saved" in the table "What day.close answers" in docs/plans/blueprint/steps/step-1.md.
#[laravel::test]
async fn a_missing_day_asks_only_for_what_can_be_done(app: Application) -> laravel::Result<()> {
    let began = "2027-01-16 is saved and began with 2,000. Check the count, or take 2027-01-16 back first.";
    for (slug, has_box, count, words, stays, counted) in [
        (
            "fits",
            true,
            "3,000",
            "Write 2,000 as what stays for tomorrow.",
            "2,000",
            "3,000",
        ),
        ("no-box", false, "3,000", began, "", "2,000"),
        ("above", true, "1,500", began, "", "2,000"),
    ] {
        let shop = json!({ "box_at_home": has_box });
        let (jen, shop_id) = Business::before_the_start(&app, slug, "The Carinderia", shop).await?;
        let day = |day: &str, morning: &str, now: &str, stays: &str| {
            let took = if day == "2027-01-15" { "1,000" } else { "" };
            json!({
                "shop": shop_id, "day": day, "drawer_start": morning, "drawer_now": now, "stays_for_tomorrow": stays,
                "i_took": took,
            })
        };
        let numbers = json!({
            "shop": shop_id, "first_day": "2027-01-15", "places": jen.places(&[(DRAWER, "2,000")]).await?,
        });
        jen.done("start.numbers", "start-key-1", numbers, json!({})).await?;
        let later = jen
            .done(
                "day.close",
                "day-key-1",
                day("2027-01-16", "2,000", "2,000", ""),
                json!({}),
            )
            .await?;
        let asked = close(&jen, "day-key-2", day("2027-01-15", "2,000", count, ""), json!({})).await?;
        assert_eq!(said(&asked), words, "{slug}");
        let missing = jen
            .done(
                "day.close",
                "day-key-2",
                day("2027-01-15", "2,000", counted, stays),
                json!({}),
            )
            .await?;
        if words == began {
            // The other way: the later day is taken back, and the count stays as it was.
            for receipt in [later, missing] {
                assert_eq!(jen.undo(&receipt, json!({})).await?["answer"], "done");
            }
            jen.done(
                "day.close",
                "day-key-3",
                day("2027-01-15", "2,000", count, ""),
                json!({}),
            )
            .await?;
        }
    }
    Ok(())
}

/// Rule H in the table "What a saved day locks" in docs/plans/blueprint/steps/step-1.md.
#[laravel::test]
async fn no_money_comes_in_to_a_credit_card(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::before_the_start(&app, "carinderia", "The Carinderia", json!({})).await?;
    let card = jen.place_of_kind("credit_card", "BPI Credit Card").await?;
    for blanks in [
        json!({ "wallet_in": [{ "place": card, "amount": "500" }] }),
        json!({ "old_debts_paid": [{ "person": "Tess", "amount": "500", "place": card }] }),
        json!({ "money_in_no_sale": [{ "why": "owner_put", "amount": "500", "place": card }] }),
    ] {
        let evening = json!({ "shop": shop_id, "day": "2027-01-18", "drawer_start": "0", "drawer_now": "0" });
        let refused = close(&jen, "day-key-1", with(evening, blanks), json!({})).await?;
        assert_eq!(
            (&refused["answer"], said(&refused)),
            (
                &json!("refused"),
                "BPI Credit Card is a debt, not a place of money. Leave it out."
            )
        );
    }
    let ice = with(jen.ice(shop_id).await?, json!({ "paid_from": card }));
    jen.done("cost.save", "ice-key-1", ice, json!({})).await?;
    let evening = json!({
        "shop": shop_id, "day": "2027-01-18", "drawer_start": "0", "drawer_now": "0",
        "paid_out": [{ "what": "Market", "amount": "100", "from": card }],
    });
    jen.done("day.close", "day-key-1", evening, json!({})).await?;
    assert_eq!(jen.balances(["29900"]).await?, [-190]);
    Ok(())
}

#[laravel::test]
async fn the_shop_day_ends_at_four(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    let on = |day: &str| with(evening.clone(), json!({ "day": day }));
    // 00:40 and 03:59 on January 19 in Manila.
    for now in ["2027-01-18T16:40:00Z", "2027-01-18T19:59:00Z"] {
        app.travel_to(now.parse::<Timestamp>()?);
        let refused = close(&jen, "day-key-1", on("2027-01-19"), json!({})).await?;
        assert_eq!(said(&refused), "This day is after today.", "{now}");
    }
    app.travel_to("2027-01-18T16:40:00Z".parse::<Timestamp>()?);
    jen.done("day.close", "day-key-1", on("2027-01-18"), json!({})).await?;
    // 04:00.
    app.travel_to("2027-01-18T20:00:00Z".parse::<Timestamp>()?);
    let next = json!({ "shop": shop_id, "day": "2027-01-19", "drawer_now": "2,700" });
    jen.done("day.close", "day-key-2", next, json!({})).await?;
    Ok(())
}

#[laravel::test]
async fn a_wrong_amount_leaves_nothing_behind(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    let wrong = json!({ "not_paid": [{ "person": "Baby", "amount": "1,50" }, { "person": "", "amount": "9" }] });
    let answer = close(&jen, "day-key-1", with(evening.clone(), wrong), json!({})).await?;
    assert_eq!(answer["answer"], "needs_blank", "{answer}");
    assert_eq!(answer["blanks"][0]["name"], "not_paid");
    assert_eq!(
        said(&answer),
        "Line 1, amount: Write an amount, such as 1,500 or 90.50. Line 2, person: Fill this in."
    );
    assert_eq!(
        answer["blanks"][0]["lines"],
        json!([
            { "line": 1, "blank": "amount", "why": "Write an amount, such as 1,500 or 90.50." },
            { "line": 2, "blank": "person", "why": "Fill this in." },
        ])
    );
    let no_sale = json!({ "money_in_no_sale": [{ "why": "deposit", "amount": "9" }] });
    let answer = close(&jen, "day-key-1", with(evening.clone(), no_sale), json!({})).await?;
    assert_eq!(answer["blanks"][0].get("lines"), None, "{answer}");
    // A save that is only asked has made the row of the day on its way, and it is not there afterwards.
    let asked = with(
        evening.clone(),
        json!({ "drawer_now": "100", "stays_for_tomorrow": "" }),
    );
    let answer = close(&jen, "day-key-1", asked, json!({})).await?;
    assert_eq!(answer["answer"], "question", "{answer}");
    // An amount that the journal refuses in the middle of the work.
    let too_large = json!({ "not_paid": [
        { "person": "Baby", "amount": "999,999,999,999" }, { "person": "Dodong", "amount": "999,999,999,999" },
    ] });
    let body = jen.seen("day.close", "day-key-1", with(evening, too_large)).await;
    let answer = jen.knock(&jen.owner, body).await.json();
    assert_eq!(answer["answer"], "refused", "{answer}");
    let [.., days, sales, costs, _, parties, _, _] = jen.everything().await?;
    assert_eq!((days, sales, costs, parties), (0, 3, 1, 4), "{answer:?}");
    Ok(())
}

#[laravel::test]
async fn the_tax_labels_are_copied_into_the_sale(app: Application) -> laravel::Result<()> {
    let (luz, shop_id) = Business::before_the_start(&app, "carwash", "The Carwash", json!({})).await?;
    let start = luz.start_of_the_carwash(shop_id).await?;
    luz.done("start.numbers", "start-key-1", start, json!({})).await?;
    let evening = luz.evening_of_the_carwash(shop_id).await?;
    luz.done("day.close", "day-key-1", evening, json!({})).await?;
    let id = luz.id;
    let sales: Vec<(String, String, Decimal, Decimal)> = db::query!(
        "SELECT income_category, vat_class, total, total * 3 / 100 FROM sales
         WHERE workspace_id = {id} AND kind = 'day_total'"
    )
    .select_as()
    .await?;
    let [(category, vat_class, total, three_percent)] = sales.as_slice() else {
        panic!("one total: {sales:?}");
    };
    assert_eq!(
        (category.as_str(), vat_class.as_str()),
        ("sales_of_goods_and_services", "non_vat")
    );
    assert_eq!((total, three_percent), (&Decimal::from(4_200), &Decimal::from(126)));
    // The 126 is not booked.
    let taxes: Option<i64> = db::query!(
        "SELECT COUNT(*) FROM journal_lines l JOIN accounts a ON a.id = l.account_id
         WHERE l.workspace_id = {id} AND a.name ILIKE '%tax%'"
    )
    .scalar()
    .await?;
    assert_eq!(taxes, Some(0));

    // A new label counts for the next sale, and the old sale keeps its own.
    db::query!(
        "UPDATE accounts SET vat_classification = 'vatable' WHERE workspace_id = {id} AND account_number = '40100'"
    )
    .update()
    .await?;
    let next = json!({ "shop": shop_id, "day": "2027-01-19", "drawer_now": "1,000" });
    let refused = close(&luz, "day-key-2", next, json!({})).await?;
    assert_eq!(refused["answer"], "refused", "{refused}");
    let kept: Option<String> =
        db::query!("SELECT vat_class FROM sales WHERE workspace_id = {id} AND kind = 'day_total'")
            .scalar()
            .await?;
    assert_eq!(kept.as_deref(), Some("non_vat"));
    Ok(())
}

#[laravel::test]
async fn only_a_person_who_may_book_closes_the_day(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    let body = jen.seen("day.close", "day-key-1", evening).await;
    let before = jen.everything().await?;
    for role in ["bookkeeper", "viewer"] {
        let person = jen.member(role).await?;
        jen.knock(&person, body.clone()).await.assert_status(403);
    }
    assert_eq!(jen.everything().await?, before, "a look writes nothing either");
    let admin = jen.member("admin").await?;
    assert_eq!(jen.knock(&admin, body).await.json()["answer"], "done");
    jen.assert_the_evenings_fit().await
}

type DayAsText = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

#[laravel::test]
async fn one_undo_takes_the_whole_day_back(app: Application) -> laravel::Result<()> {
    let accounts = [
        DRAWER,
        BOX,
        GCASH,
        BANK,
        OWED_TO_US,
        CAPITAL,
        OWNER_TOOK,
        SOLD,
        COST_OF_FOOD,
        COSTS,
        HELPERS,
    ];
    let (jen, shop_id) = without_debts(&app, "carinderia").await?;
    let morning = jen.balances(accounts).await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    // The sheet says 150 more than the money.
    let evening = with(evening, json!({ "said_total": "4,000" }));
    let from_before = json!({ "owed_before": { "tess": true }, "gap": "Somebody left" });
    let receipt = jen.done("day.close", "day-key-1", evening.clone(), from_before).await?;
    let saved = jen.balances(accounts).await?;
    let id = jen.id;
    let day_as_it_was: Option<DayAsText> = db::query!(
        "SELECT trim_scale(start_amount)::text, trim_scale(counted_amount)::text, trim_scale(stays_for_tomorrow)::text,
                trim_scale(said_total)::text, trim_scale(should_be)::text, trim_scale(gap)::text, gap_answer
         FROM shop_days WHERE workspace_id = {id} AND state = 'saved'"
    )
    .select_one_as()
    .await?;
    let day_as_it_was = <[Option<String>; 7]>::from(day_as_it_was.expect("the day"));
    assert!(day_as_it_was.iter().all(Option::is_some), "{day_as_it_was:?}");

    let answer = jen.undo(&receipt, json!({})).await?;
    assert_eq!(answer["answer"], "done", "{answer}");
    let entries = answer["receipt"]["records"].as_array().expect("records").iter();
    assert_eq!(
        entries.map(|record| record["entries"].clone()).collect::<Vec<_>>(),
        [5, 1]
    );
    let before: Option<Value> = db::query!("SELECT before FROM action_receipts WHERE repeat_key = {receipt}")
        .scalar()
        .await?;
    let before = before.expect("the day as it was");
    assert_eq!(
        [
            "start_amount",
            "counted_amount",
            "stays_for_tomorrow",
            "said_total",
            "should_be",
            "gap",
            "gap_answer"
        ]
        .map(|name| before[name].clone()),
        day_as_it_was.map(|value| json!(value))
    );
    assert_eq!(jen.balances(accounts).await?, morning);
    jen.assert_the_evenings_fit().await?;
    let id = jen.id;
    let left: Option<i64> = db::query!(
        "SELECT (SELECT COUNT(*) FROM sales WHERE workspace_id = {id} AND state = 'counted')
              + (SELECT COUNT(*) FROM costs WHERE workspace_id = {id} AND state = 'counted' AND came_from <> 'start')
              + (SELECT COUNT(*) FROM money_lines WHERE workspace_id = {id} AND state = 'counted' AND why <> 'start')
              + (SELECT COUNT(*) FROM shop_days WHERE workspace_id = {id} AND state <> 'open')"
    )
    .scalar()
    .await?;
    assert_eq!(left, Some(0));

    // The day is open again. Tess has an ID now, so the answer names her by it.
    let asked = close(&jen, "day-key-2", evening.clone(), json!({})).await?;
    let tess = asked["person"].as_str().expect("Tess").to_string();
    let second = jen
        .done(
            "day.close",
            "day-key-2",
            evening,
            json!({ "owed_before": { tess: true }, "gap": "Somebody left" }),
        )
        .await?;
    assert_eq!(jen.balances(accounts).await?, saved);
    // The first receipt is about the first closing only.
    let again = jen.undo(&receipt, json!({})).await?;
    assert_eq!(again["answer"], "already_done", "{again}");
    assert_eq!(jen.undo(&second, json!({})).await?["answer"], "done");
    assert_eq!(jen.balances(accounts).await?, morning);
    jen.assert_the_evenings_fit().await
}

#[laravel::test]
async fn days_are_taken_back_from_the_last_one(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    let first = jen.done("day.close", "day-key-1", evening, json!({})).await?;
    let next = json!({ "shop": shop_id, "day": "2027-01-19", "drawer_now": "2,700" });
    let second = jen.done("day.close", "day-key-2", next, json!({})).await?;
    let refused = jen.undo(&first, json!({})).await?;
    assert_eq!(
        said(&refused),
        "2027-01-19 is saved after this day. Take that day back first."
    );
    assert_eq!(jen.undo(&second, json!({})).await?["answer"], "done");

    // Dodong pays his 260 in the other shop.
    let trays = jen.save_shop("shop-key-2", shop::shop("Party Trays")).await;
    let paid = json!({
        "shop": trays, "day": "2027-01-19", "drawer_start": "0", "drawer_now": "260",
        "old_debts_paid": [{ "person": "Dodong", "amount": "260" }],
    });
    let payment = jen.done("day.close", "day-key-3", paid, json!({})).await?;
    let refused = jen.undo(&first, json!({})).await?;
    assert_eq!(
        said(&refused),
        "Dodong paid this debt already. Take back the day of the payment first."
    );
    assert_eq!(jen.undo(&payment, json!({})).await?["answer"], "done");

    assert_eq!(jen.undo(&first, json!({})).await?["answer"], "done");
    assert_eq!(jen.balances([SOLD, DRAWER, OWED_TO_US]).await?, [0, 2_700, 795]);
    jen.assert_the_evenings_fit().await
}

#[laravel::test]
async fn a_day_in_the_closed_books_is_not_taken_back(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::before_the_start(&app, "carinderia", "The Carinderia", json!({})).await?;
    let evening = |day: &str, morning: &str, now: &str| json!({ "shop": shop_id, "day": day, "drawer_start": morning, "drawer_now": now });
    jen.done(
        "day.close",
        "day-key-1",
        evening("2026-12-30", "1,500", "1,500"),
        json!({}),
    )
    .await?;
    let last = evening("2026-12-31", "", "2,700");
    let december = jen.done("day.close", "day-key-2", last.clone(), json!({})).await?;
    jen.closed_until("2026-12-31").await?;

    for answers in [json!({}), json!({ "write_today": true })] {
        let before = jen.everything().await?;
        let refused = jen.undo(&december, answers).await?;
        assert_eq!(
            (&refused["answer"], said(&refused)),
            (
                &json!("refused"),
                "The books are closed until 2026-12-31. Open them first, then take this day back."
            )
        );
        assert_eq!(jen.everything().await?, before);
    }
    let new_year = evening("2027-01-01", "2,700", "2,700");
    let january = jen.done("day.close", "day-key-3", new_year, json!({})).await?;
    assert_eq!(jen.balances([SOLD, DRAWER]).await?, [-1_200, 2_700]);

    jen.closed_until("2026-12-30").await?;
    for receipt in [&january, &december] {
        assert_eq!(jen.undo(receipt, json!({})).await?["answer"], "done");
    }
    assert_eq!(jen.balances([SOLD, DRAWER]).await?, [0, 1_500]);
    jen.done("day.close", "day-key-4", last, json!({})).await?;
    assert_eq!(jen.balances([SOLD, DRAWER]).await?, [-1_200, 2_700]);
    jen.assert_the_evenings_fit().await
}

#[laravel::test]
async fn an_open_day_with_an_old_debt_in_a_closed_month_is_asked(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = without_debts(&app, "carinderia").await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    let from_before = json!({ "owed_before": { "tess": true } });
    let day = jen.done("day.close", "day-key-1", evening, from_before).await?;
    jen.closed_until("2027-01-17").await?;
    let asked = jen.undo(&day, json!({})).await?;
    assert_eq!(asked["question"], "closed_month", "{asked}");
    let undone = jen.undo(&day, json!({ "write_today": true })).await?;
    assert_eq!(undone["answer"], "done", "{undone}");
    assert_eq!(jen.balances([SOLD, OWED_TO_US]).await?, [0, 0]);
    jen.assert_the_evenings_fit().await
}

#[laravel::test]
async fn ice_after_the_closing_is_refused(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let mut evening = jen.evening_of_the_carinderia(shop_id).await?;
    evening["paid_out"].as_array_mut().expect("lines").pop();
    let receipt = jen.done("day.close", "day-key-1", evening, json!({})).await?;
    let sums = jen.balances([DRAWER, SOLD]).await?;
    for ice in [
        jen.ice(shop_id).await?,
        with(jen.ice(shop_id).await?, json!({ "what": "Market", "amount": "1,500" })),
    ] {
        let refused = jen.press("cost.save", "ice-key-1", ice, json!({})).await?;
        assert_eq!(refused["answer"], "refused", "{refused}");
        assert_eq!(said(&refused), "This day is saved. Fix the day to add this cost.");
    }
    assert_eq!(jen.balances([DRAWER, SOLD]).await?, sums);

    // The box, GCash and the bank are not in the count, and the next day is open.
    for (key, number) in [("ice-key-2", BOX), ("ice-key-3", GCASH), ("ice-key-4", BANK)] {
        let from = json!({ "paid_from": jen.place(number).await? });
        let body = with(jen.ice(shop_id).await?, from);
        jen.done("cost.save", key, body, json!({ "another_one": true })).await?;
    }
    let next = with(jen.ice(shop_id).await?, json!({ "day": "2027-01-19" }));
    let next = jen.done("cost.save", "ice-key-5", next, json!({})).await?;
    assert_eq!(jen.balances([SOLD]).await?, [sums[1]]);
    assert_eq!(jen.undo(&next, json!({})).await?["answer"], "done");

    // Taken back, the day takes the ice again.
    assert_eq!(jen.undo(&receipt, json!({})).await?["answer"], "done");
    let ice = jen.ice(shop_id).await?;
    jen.done("cost.save", "ice-key-6", ice, json!({ "another_one": true }))
        .await?;
    Ok(())
}

#[laravel::test]
async fn undo_of_the_morning_ice_waits_for_the_day(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = carinderia(&app).await?;
    let ice = jen
        .done("cost.save", "ice-key-1", jen.ice(shop_id).await?, json!({}))
        .await?;
    let from_the_box = json!({ "what": "Rice", "paid_from": jen.place(BOX).await? });
    let rice = with(jen.ice(shop_id).await?, from_the_box);
    let rice = jen.done("cost.save", "rice-key-1", rice, json!({})).await?;
    let mut evening = jen.evening_of_the_carinderia(shop_id).await?;
    evening["paid_out"].as_array_mut().expect("lines").pop();
    let day = jen.done("day.close", "day-key-1", evening, json!({})).await?;
    let before = jen.everything().await?;
    let refused = jen.undo(&ice, json!({})).await?;
    assert_eq!(refused["answer"], "refused", "{refused}");
    assert_eq!(
        said(&refused),
        "This cost is counted in a saved day. Fix the day to change it."
    );
    assert_eq!(jen.everything().await?, before);
    assert_eq!(jen.balances([SOLD, COSTS]).await?, [-3_850, 180]);

    // A cost from the box is not in the count of the drawer.
    assert_eq!(jen.undo(&rice, json!({})).await?["answer"], "done");
    // The day goes, and the ice of the morning stays until it is taken back itself.
    assert_eq!(jen.undo(&day, json!({})).await?["answer"], "done");
    assert_eq!(jen.balances([DRAWER, COSTS]).await?, [2_610, 90]);
    assert_eq!(jen.undo(&ice, json!({})).await?["answer"], "done");
    assert_eq!(jen.balances([DRAWER, COSTS]).await?, [2_700, 0]);
    jen.assert_the_evenings_fit().await
}

/// Rule B in the table "What a saved day locks" in docs/plans/blueprint/steps/step-1.md.
#[laravel::test]
async fn a_day_without_a_count_locks_nothing_in_the_drawer(app: Application) -> laravel::Result<()> {
    const OWN_DRAWER: &str = "10101";
    for (slug, paid_ice, wallet, amount, balances) in [
        ("ice", true, GCASH, "100", [0, 700, 600, -800, 0]),
        ("cash", false, DRAWER, "500", [3_000, 700, 0, -3_200, 0]),
    ] {
        let jen = Business::without_vat(&app, slug).await?;
        let id = jen.id;
        db::query!(
            "INSERT INTO financial_accounts (id, workspace_id, account_id, name, account_kind, currency_code)
             SELECT gen_random_uuid(), {id}::uuid, a.id, 'Cash on Hand', 'cash', 'PHP'
             FROM accounts a WHERE a.workspace_id = {id} AND a.account_number = {DRAWER}"
        )
        .insert()
        .await?;
        let without_a_drawer = json!({ "drawer": false, "stays_in_drawer": "" });
        let shop_id = jen
            .save_shop("shop-key-1", with(shop::shop("The Carinderia"), without_a_drawer))
            .await;
        let mut costs = Vec::new();
        if paid_ice {
            let ice = with(jen.ice(shop_id).await?, json!({ "day": "2027-01-05" }));
            costs.push(jen.done("cost.save", "ice-key-1", ice, json!({})).await?);
        }
        for day in 5..=10 {
            let day = format!("2027-01-{day:02}");
            let evening = json!({ "shop": shop_id, "day": day, "wallet_in": jen.places(&[(wallet, amount)]).await? });
            jen.done("day.close", &format!("day-key-{day}"), evening, json!({}))
                .await?;
        }
        let with_a_drawer = with(shop::shop("The Carinderia"), json!({ "shop": shop_id }));
        jen.save_shop("shop-key-2", with_a_drawer.clone()).await;
        let drawer = async || -> laravel::Result<Option<Uuid>> {
            db::query!("SELECT drawer_place_id FROM shops WHERE id = {shop_id}")
                .scalar()
                .await
        };
        let own = jen.place(OWN_DRAWER).await?;
        assert_eq!(drawer().await?, Some(own), "{slug}");

        // Those days did not count the drawer.
        let from_the_drawer = json!({ "day": "2027-01-06", "paid_from": own });
        let from_the_drawer = with(jen.ice(shop_id).await?, from_the_drawer);
        costs.push(
            jen.done("cost.save", "ice-key-2", from_the_drawer.clone(), json!({}))
                .await?,
        );
        for cost in &costs {
            let undone = jen.undo(cost, json!({})).await?;
            assert_eq!(undone["answer"], "done", "{slug}: {undone}");
            jen.assert_the_evenings_fit().await?;
        }
        let evening = json!({ "shop": shop_id, "day": "2027-01-11", "drawer_start": "500", "drawer_now": "700" });
        jen.done("day.close", "day-key-11", evening, json!({})).await?;
        assert_eq!(
            jen.balances([DRAWER, OWN_DRAWER, GCASH, SOLD, COSTS]).await?,
            balances,
            "{slug}"
        );

        // January 11 counted the drawer, so it locks the days before it too.
        let refused = jen.press("cost.save", "ice-key-3", from_the_drawer, json!({})).await?;
        assert_eq!(said(&refused), "A later day is saved. Take the days back first.");
        // The shop keeps its drawer, whatever moved there.
        jen.save_shop("shop-key-3", with(with_a_drawer, json!({ "closes_at": "21:00" })))
            .await;
        assert_eq!(drawer().await?, Some(own), "{slug}");
    }
    Ok(())
}

/// Rule B in the table "What a saved day locks" in docs/plans/blueprint/steps/step-1.md.
#[laravel::test]
async fn a_drawer_moves_only_after_the_last_saved_day(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = without_debts(&app, "carinderia").await?;
    let cost = async |what: &str, day: &str, from: &str| -> laravel::Result<Value> {
        let cost = json!({ "what": what, "day": day, "paid_from": jen.place(from).await? });
        Ok(with(jen.ice(shop_id).await?, cost))
    };
    let mut receipts = Vec::new();
    for (key, day, from) in [
        ("rice-key-15", "2027-01-15", DRAWER),
        ("rice-key-16", "2027-01-16", DRAWER),
        ("rice-key-17", "2027-01-16", BOX),
        ("rice-key-18", "2027-01-18", DRAWER),
        ("rice-key-19", "2027-01-19", DRAWER),
    ] {
        let answers = json!({ "another_one": true });
        receipts.push(
            jen.done("cost.save", key, cost("Rice", day, from).await?, answers)
                .await?,
        );
    }
    for (key, day) in [("day-key-15", "2027-01-15"), ("day-key-18", "2027-01-18")] {
        let day = json!({ "shop": shop_id, "day": day, "drawer_now": "2,700" });
        jen.done("day.close", key, day, json!({})).await?;
    }

    let later = "A later day is saved. Take the days back first.";
    let own = "This day is saved. Fix the day to add this cost.";
    for (day, from, why) in [
        ("2027-01-15", DRAWER, own),
        ("2027-01-16", DRAWER, later),
        ("2027-01-18", DRAWER, own),
        ("2027-01-19", DRAWER, ""),
        ("2027-01-15", BOX, ""),
        ("2027-01-16", GCASH, ""),
        ("2027-01-18", BANK, ""),
    ] {
        let key = format!("ice-key-{day}-{from}");
        let given = jen
            .press("cost.save", &key, cost("Ice", day, from).await?, json!({}))
            .await?;
        assert_eq!(said(&given), why, "{day} {from}: {given}");
        assert_eq!(given["answer"], if why.is_empty() { "done" } else { "refused" });
    }
    let own = "This cost is counted in a saved day. Fix the day to change it.";
    for (receipt, why) in receipts.iter().zip([own, later, "", own, ""]) {
        let given = jen.undo(receipt, json!({})).await?;
        assert_eq!(said(&given), why, "{given}");
        assert_eq!(given["answer"], if why.is_empty() { "done" } else { "refused" });
        jen.assert_the_evenings_fit().await?;
    }
    Ok(())
}

/// Rule E in the table "What a saved day locks" in docs/plans/blueprint/steps/step-1.md.
#[laravel::test]
async fn money_into_a_place_without_a_number_is_only_entries(app: Application) -> laravel::Result<()> {
    for (slug, ben, sold) in [("more", "500", 4_500), ("less", "100", 4_100)] {
        let (jen, shop_id) = Business::before_the_start(&app, slug, "The Carinderia", json!({})).await?;
        let start = with(
            jen.start_of_the_carinderia(shop_id).await?,
            json!({ "owed_to_us": [{ "person": "Ana", "amount": "300" }] }),
        );
        jen.done("start.numbers", "start-key-1", start, json!({})).await?;
        let bank = jen.place(BANK).await?;
        let paid = json!([
            { "person": "Ana", "amount": "300", "place": bank },
            { "person": "Ben", "amount": ben, "place": bank },
        ]);
        let evening = with(
            jen.evening_of_the_carinderia(shop_id).await?,
            json!({ "old_debts_paid": paid }),
        );
        jen.done(
            "day.close",
            "day-key-1",
            evening,
            json!({ "owed_before": { "ben": false } }),
        )
        .await?;
        // The drawer, GCash and Dodong are 4,000 of it.
        assert_eq!(
            jen.balances([SOLD, BANK, OWED_TO_US]).await?,
            [-sold, 41_871 + sold, 260],
            "{slug}"
        );
    }
    Ok(())
}

#[laravel::test]
async fn an_old_debt_from_the_closed_books_is_written_on_the_day_that_is_closed(
    app: Application,
) -> laravel::Result<()> {
    let (jen, shop_id) = Business::before_the_start(&app, "carinderia", "The Carinderia", json!({})).await?;
    let start = with(
        jen.start_of_the_carinderia(shop_id).await?,
        json!({ "first_day": "2026-12-20", "owed_to_us": [] }),
    );
    jen.done("start.numbers", "start-key-1", start, json!({})).await?;
    jen.closed_until("2026-12-31").await?;
    // 00:40 on February 1 in Manila. The day of the shop ends at four.
    app.travel_to("2027-01-31T16:40:00Z".parse::<Timestamp>()?);
    let evening = with(
        jen.evening_of_the_carinderia(shop_id).await?,
        json!({ "day": "2027-01-31" }),
    );
    let yes = json!({ "owed_before": { "tess": true } });
    let look = jen
        .knock(
            &jen.owner,
            json!({
                "action": "day.close", "version": 1, "repeat_key": "day-look-1", "save": false, "blanks": evening,
                "answers": yes,
            }),
        )
        .await
        .json();
    let shown = look["lines"].as_array().expect("lines").iter();
    let shown: Vec<_> = shown
        .filter(|line| line["part"] == "old_debt")
        .map(|line| (line["day"].clone(), line["tax_day"].clone()))
        .collect();
    assert_eq!(shown, vec![(json!("2027-01-31"), json!("2026-12-20")); 2], "{look}");

    let receipt = jen.done("day.close", "day-key-1", evening, yes).await?;
    let id = jen.id;
    let written: Vec<(String, Option<String>, i64)> = db::query!(
        "SELECT h.entry_date::text, h.tax_day::text, (l.debit - l.credit)::bigint FROM journal_lines l
         JOIN journal_headers h ON h.id = l.journal_header_id
         JOIN accounts a ON a.id = l.account_id AND a.account_number = {OWED_TO_US}
         JOIN parties p ON p.id = l.party_id AND p.name = 'Tess'
         WHERE l.workspace_id = {id}
         ORDER BY 3 DESC"
    )
    .select_as()
    .await?;
    assert_eq!(
        written,
        [
            ("2027-01-31".into(), Some("2026-12-20".into()), 150),
            ("2027-01-31".into(), None, -150)
        ]
    );
    let lowest: Option<i64> = db::query!(
        "SELECT MIN(owed)::bigint FROM (
             SELECT SUM(SUM(l.debit - l.credit)) OVER (ORDER BY h.entry_date) AS owed FROM journal_lines l
             JOIN journal_headers h ON h.id = l.journal_header_id
             JOIN accounts a ON a.id = l.account_id AND a.account_number = {OWED_TO_US}
             WHERE l.workspace_id = {id}
             GROUP BY h.entry_date
         ) days"
    )
    .scalar()
    .await?;
    assert_eq!(lowest, Some(260));
    assert_eq!(jen.undo(&receipt, json!({})).await?["answer"], "done");
    assert_eq!(jen.balances([OWED_TO_US]).await?, [0]);
    Ok(())
}
