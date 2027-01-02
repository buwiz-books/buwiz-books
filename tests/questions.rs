//! The questions that wait for the people who may book, and what an answer teaches the app.

use app::actions::receipts::check_receipts;
use app::models::User;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use shop::{Business, with};
use undo::undo_body;

#[path = "support/asked.rs"]
mod asked;
#[path = "support/evening.rs"]
mod evening;
#[path = "support/shop.rs"]
mod shop;
#[path = "support/undo.rs"]
mod undo;

const COST_OF_FOOD: &str = "50100";
const OTHER_COSTS: &str = "60100";
const RENT: &str = "60200";
const ICE: &str = "cost.word:ice";

fn asked(questions: &[(&str, &str)]) -> Vec<(String, String)> {
    questions
        .iter()
        .map(|(key, state)| (key.to_string(), state.to_string()))
        .collect()
}

/// "Ice 90" with other words and another amount, paid by the box so that no closing counts it.
async fn cost(jen: &Business, shop_id: laravel::str::Uuid, what: &str, amount: &str) -> laravel::Result<Value> {
    Ok(with(
        jen.ice(shop_id).await?,
        json!({ "what": what, "amount": amount, "paid_from": jen.place("10110").await? }),
    ))
}

#[laravel::test]
async fn an_unknown_word_does_not_stop_the_closing(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    let day = jen.saved("day.close", "day-key-1", evening.clone()).await?;
    assert_eq!(jen.account_of("Ice", "90").await?, OTHER_COSTS);
    assert_eq!(jen.questions().await?, asked(&[(ICE, "open")]));
    // The question is about the word, so it does not go with its cost.
    assert_eq!(jen.undo(&day, json!({})).await?["answer"], "done");
    assert_eq!(jen.questions().await?, asked(&[(ICE, "open")]));
    jen.saved("day.close", "day-key-2", evening).await?;

    for (role, waiting) in [("admin", 1), ("accountant", 1), ("bookkeeper", 0), ("viewer", 0)] {
        let page = jen.all_businesses(&jen.member(role).await?).await?;
        assert_eq!(page["questions"], waiting, "{role}");
        assert_eq!(page["question"].is_null(), waiting == 0, "{role}");
    }
    let question = jen.all_businesses(&jen.owner).await?["question"].clone();
    assert_eq!(question["asks"], "cost_word");
    assert_eq!(question["blanks"], json!({ "what": "Ice" }));
    let accounts = question["accounts"].as_array().expect("accounts");
    assert!(accounts.contains(&json!({ "id": jen.account(COST_OF_FOOD).await?, "name": "Cost of Goods Sold" })));
    Ok(())
}

/// The table "What a cost word becomes": what the app knows, and then the account and the question of the next cost.
#[laravel::test]
async fn a_cost_word_has_one_account_and_one_question_at_most(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let long = "i".repeat(81);
    let longest = "i".repeat(80);
    let longest_key = format!("cost.word:{longest}");
    for (position, (what, account, question)) in [
        ("Market", COST_OF_FOOD, None),
        ("Operating Expenses", OTHER_COSTS, None),
        ("Ice", OTHER_COSTS, Some(ICE)),
        (&long, OTHER_COSTS, None),
        (&longest, OTHER_COSTS, Some(&longest_key)),
    ]
    .into_iter()
    .enumerate()
    {
        let before = jen.questions().await?;
        jen.saved(
            "cost.save",
            &format!("cost-key-{position}"),
            cost(&jen, shop_id, what, "90").await?,
        )
        .await?;
        assert_eq!(jen.account_of(what, "90").await?, account, "{what}");
        let mut expected = before;
        expected.extend(question.map(|key| (key.to_string(), "open".to_string())));
        expected.sort();
        assert_eq!(jen.questions().await?, expected, "{what}");
    }
    // What a person taught wins over the table of words and over the name of an account.
    for (key, words, account) in [
        ("market", "Market", RENT),
        ("operating expenses", "Operating Expenses", RENT),
    ] {
        let (id, owner, rent) = (jen.id, jen.owner.id as i64, jen.account(RENT).await?);
        db::query!(
            "INSERT INTO learned_answers (
                 id, workspace_id, topic, their_words, words_key, account_id, always, starts_on, answered_by
             )
             VALUES (gen_random_uuid(), {id}, 'account', {words}, {key}, {rent}, TRUE, '2027-01-18', {owner})"
        )
        .insert()
        .await?;
        let body = cost(&jen, shop_id, words, "91").await?;
        jen.done("cost.save", &format!("taught-{}", key.len()), body, json!({}))
            .await?;
        assert_eq!(jen.account_of(words, "91").await?, account, "{words}");
    }
    Ok(())
}

#[laravel::test]
async fn always_is_used_the_next_time(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    jen.saved("day.close", "day-key-1", evening).await?;
    let answer = jen.answer_to(ICE, COST_OF_FOOD, "always").await?;
    let entries = jen.everything().await?[0];
    jen.saved("question.answer", "answer-key-1", answer).await?;
    assert_eq!(jen.questions().await?, asked(&[(ICE, "done")]));
    assert_eq!(jen.everything().await?[0], entries);
    assert_eq!(
        jen.account_of("Ice", "90").await?,
        OTHER_COSTS,
        "a saved cost stays where it is"
    );

    // On each card that takes the words of a cost, however they are typed.
    jen.saved("cost.save", "cost-key-1", cost(&jen, shop_id, "  ICE ", "91").await?)
        .await?;
    assert_eq!(jen.account_of("ICE", "91").await?, COST_OF_FOOD);
    let fix = json!({ "shop": shop_id, "day": "2027-01-18", "paid_out": [{ "what": "ice", "amount": "5" }] });
    jen.saved("day.fix", "fix-key-1", fix).await?;
    assert_eq!(jen.account_of("ice", "5").await?, COST_OF_FOOD);
    let tuesday = json!({
        "shop": shop_id, "day": "2027-01-19", "drawer_now": "2,700", "stays_for_tomorrow": "2,700",
        "paid_out": [{ "what": "iCe", "amount": "20" }],
    });
    jen.saved("day.close", "day-key-2", tuesday).await?;
    assert_eq!(jen.account_of("iCe", "20").await?, COST_OF_FOOD);
    assert_eq!(jen.questions().await?, asked(&[(ICE, "done")]));
    assert_eq!(jen.all_businesses(&jen.owner).await?["questions"], 0);
    Ok(())
}

#[laravel::test]
async fn only_this_time_is_asked_again(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    jen.saved("cost.save", "cost-key-1", cost(&jen, shop_id, "Ice", "90").await?)
        .await?;
    let answer = jen.answer_to(ICE, COST_OF_FOOD, "once").await?;
    jen.saved("question.answer", "answer-key-1", answer).await?;
    assert_eq!(jen.questions().await?, asked(&[(ICE, "done")]));

    jen.saved("cost.save", "cost-key-2", cost(&jen, shop_id, "Ice", "91").await?)
        .await?;
    assert_eq!(jen.account_of("Ice", "91").await?, OTHER_COSTS);
    assert_eq!(jen.questions().await?, asked(&[(ICE, "open")]));
    Ok(())
}

#[laravel::test]
async fn forget_keeps_the_row(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    jen.saved("cost.save", "cost-key-1", cost(&jen, shop_id, "Ice", "90").await?)
        .await?;
    let learned = async || {
        let id = jen.id;
        db::query!(
            "SELECT always, taken_back_at IS NULL FROM learned_answers WHERE workspace_id = {id}
             ORDER BY always, taken_back_at IS NULL"
        )
        .select_as::<(bool, bool)>()
        .await
    };
    let once = jen.answer_to(ICE, COST_OF_FOOD, "once").await?;
    let once = jen.saved("question.answer", "answer-key-1", once).await?;
    jen.saved("cost.save", "cost-key-2", cost(&jen, shop_id, "Ice", "91").await?)
        .await?;
    let always = jen.answer_to(ICE, COST_OF_FOOD, "always").await?;
    let always = jen.saved("question.answer", "answer-key-2", always).await?;
    assert_eq!(learned().await?, [(false, true), (true, true)]);

    // The other answer still holds always, so nothing is asked.
    for (receipt, questions, rows) in [
        (once, asked(&[(ICE, "done")]), [(false, false), (true, true)]),
        (always, asked(&[(ICE, "open")]), [(false, false), (true, false)]),
    ] {
        assert_eq!(jen.undo(&receipt, json!({})).await?["answer"], "done");
        jen.assert_the_questions_fit().await?;
        assert_eq!(jen.questions().await?, questions);
        assert_eq!(learned().await?, rows);
        let again = jen.undo(&receipt, json!({})).await?;
        assert_eq!(again["answer"], "already_done", "{again}");
    }
    jen.saved("cost.save", "cost-key-3", cost(&jen, shop_id, "Ice", "92").await?)
        .await?;
    assert_eq!(jen.account_of("Ice", "92").await?, OTHER_COSTS);
    Ok(())
}

/// An account that takes no costs any more is asked about again, and the new answer takes the place of the old one.
#[laravel::test]
async fn an_answer_ends_with_its_account(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    jen.saved("cost.save", "cost-key-1", cost(&jen, shop_id, "Ice", "90").await?)
        .await?;
    let to_rent = jen.answer_to(ICE, RENT, "always").await?;
    let old = jen.saved("question.answer", "answer-key-1", to_rent.clone()).await?;
    let rent = jen.account(RENT).await?;
    db::query!("UPDATE accounts SET is_active = FALSE WHERE id = {rent}")
        .update()
        .await?;

    jen.saved("cost.save", "cost-key-2", cost(&jen, shop_id, "Ice", "91").await?)
        .await?;
    assert_eq!(jen.account_of("Ice", "91").await?, OTHER_COSTS);
    assert_eq!(jen.questions().await?, asked(&[(ICE, "open")]));
    let refused = jen
        .press_and_ask("question.answer", "answer-key-2", to_rent, json!({}))
        .await?;
    assert_eq!(
        refused["why"],
        "This account is not in this business, or takes no costs."
    );
    let to_food = jen.answer_to(ICE, COST_OF_FOOD, "always").await?;
    jen.saved("question.answer", "answer-key-3", to_food).await?;
    let refused = jen.undo(&old, json!({})).await?;
    assert_eq!(refused["why"], "A newer answer took the place of this one.");
    jen.saved("cost.save", "cost-key-3", cost(&jen, shop_id, "Ice", "92").await?)
        .await?;
    assert_eq!(jen.account_of("Ice", "92").await?, COST_OF_FOOD);
    Ok(())
}

#[laravel::test]
async fn the_same_question_stands_there_once(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    // From the drawer, so that the closing finds it and a fix can rename it.
    jen.saved("cost.save", "cost-key-1", jen.ice(shop_id).await?).await?;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    let twice = json!({ "drawer_now": "3,000", "paid_out": [
        { "what": "ICE", "amount": "80" }, { "what": "ice", "amount": "10" }, { "what": "Market", "amount": "1,500" },
    ] });
    jen.saved("day.close", "day-key-1", with(evening, twice)).await?;
    let id = jen.id;
    let earlier: Option<String> =
        db::query!("SELECT id::text FROM costs WHERE workspace_id = {id} AND shop_day_id IS NULL AND what = 'Ice'")
            .scalar()
            .await?;
    let earlier = earlier.expect("the cost from before");
    let fix = |line: Value| json!({ "shop": shop_id, "day": "2027-01-18", "paid_out": [line] });
    jen.saved("day.fix", "fix-key-1", fix(json!({ "what": "ice ", "amount": "5" })))
        .await?;
    jen.saved("cost.save", "cost-key-2", cost(&jen, shop_id, "iCE", "92").await?)
        .await?;
    assert_eq!(jen.questions().await?, asked(&[(ICE, "open")]));

    jen.saved(
        "day.fix",
        "fix-key-2",
        fix(json!({ "line": earlier, "what": "Charcoal" })),
    )
    .await?;
    assert_eq!(
        jen.questions().await?,
        asked(&[("cost.word:charcoal", "open"), (ICE, "open")])
    );
    Ok(())
}

#[laravel::test]
async fn a_person_without_the_right_can_not_teach(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    jen.saved("cost.save", "cost-key-1", cost(&jen, shop_id, "Ice", "90").await?)
        .await?;
    let answer = jen.answer_to(ICE, COST_OF_FOOD, "always").await?;
    let body = jen.seen("question.answer", "answer-key-1", answer).await;
    let rows = jen.asked_rows().await?;
    let outsider = shop::person("outside@example.com").await?;
    for (user, status) in [
        (jen.member("bookkeeper").await?, 403),
        (jen.member("viewer").await?, 403),
        (outsider, 403),
    ] {
        jen.knock(&user, body.clone()).await.assert_status(status);
        assert_eq!(jen.asked_rows().await?, rows);
    }
    let taught = jen.knock(&jen.member("accountant").await?, body).await.json();
    assert_eq!(taught["answer"], "done", "{taught}");
    let receipt = taught["receipt"]["id"].as_str().expect("a receipt");
    let viewer = shop::person("second-viewer@example.com").await?;
    jen.let_in(&viewer, "viewer").await?;
    jen.knock(&viewer, undo_body(receipt, json!({})))
        .await
        .assert_status(403);
    Ok(())
}

/// The table "What the door says to an answer". Each of these writes nothing.
#[laravel::test]
async fn an_answer_that_does_not_fit_writes_nothing(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    jen.saved("cost.save", "cost-key-1", cost(&jen, shop_id, "Ice", "90").await?)
        .await?;
    let good = jen.answer_to(ICE, COST_OF_FOOD, "always").await?;
    let nobody = json!("00000000-0000-4000-8000-000000000001");
    for (change, answer, why) in [
        (json!({ "account": "" }), "needs_blank", "Fill this in."),
        (json!({ "account": "food" }), "needs_blank", "Choose an account."),
        (
            json!({ "holds": "for a week" }),
            "needs_blank",
            "Choose one of these: once, always.",
        ),
        (
            json!({ "question": nobody }),
            "refused",
            "This question is not in this business.",
        ),
        (
            json!({ "account": nobody }),
            "refused",
            "This account is not in this business, or takes no costs.",
        ),
        (
            json!({ "account": jen.account("10100").await? }),
            "refused",
            "This account is not in this business, or takes no costs.",
        ),
    ] {
        let said = jen
            .press_and_ask("question.answer", "answer-key-1", with(good.clone(), change), json!({}))
            .await?;
        let words = said["blanks"][0].get("why").unwrap_or(&said["why"]);
        assert_eq!((&said["answer"], words), (&json!(answer), &json!(why)), "{said}");
    }
    jen.saved("question.answer", "answer-key-2", good.clone()).await?;
    let again = jen
        .press_and_ask("question.answer", "answer-key-2", good.clone(), json!({}))
        .await?;
    assert_eq!(again["answer"], "already_done");
    let late = jen
        .press_and_ask("question.answer", "answer-key-3", good, json!({}))
        .await?;
    assert_eq!(late["why"], "This question is answered already.");
    Ok(())
}

#[laravel::test]
async fn receipts_that_do_not_fit_are_asked_about_once(app: Application) -> laravel::Result<()> {
    let (jen, _) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let (luz, _) = Business::with_shop(&app, "carwash").await?;
    check_receipts().await?;
    assert_eq!(jen.questions().await?, []);

    let (id, owner, hash, receipt) = (jen.id, jen.owner.id as i64, "a".repeat(64), laravel::str::uuid());
    db::query!(
        "INSERT INTO action_receipts (
             id, workspace_id, action, action_version, effect, repeat_key, request_hash, blanks, records, actor_id
         )
         VALUES ({receipt}, {id}, 'cost.save', 1, 'book', 'says-one', {hash}, '{{}}', '[{{\"entries\": 1}}]', {owner})"
    )
    .insert()
    .await?;
    for _ in 0..5 {
        check_receipts().await?;
    }
    assert_eq!(jen.questions().await?, asked(&[("receipts.fit", "open")]));
    assert_eq!(luz.questions().await?, []);
    let page = jen.all_businesses(&jen.owner).await?;
    assert_eq!(
        (&page["questions"], &page["question"]["asks"]),
        (&json!(1), &json!("receipts"))
    );
    let answer = jen.answer_to("receipts.fit", COST_OF_FOOD, "once").await?;
    let refused = jen.look_then_save(json!({
        "action": "question.answer", "version": 1, "repeat_key": "answer-key-1", "blanks": answer, "answers": {},
    }));
    assert_eq!(refused.await["why"], "This question is not answered here.");

    for (records, state) in [(r#"[{"entries": 0}]"#, "gone"), (r#"[{"entries": 1}]"#, "open")] {
        let records: Value = serde_json::from_str(records)?;
        db::query!("UPDATE action_receipts SET records = {records} WHERE id = {receipt}")
            .update()
            .await?;
        check_receipts().await?;
        assert_eq!(jen.questions().await?, asked(&[("receipts.fit", state)]));
        jen.assert_the_questions_fit().await?;
    }
    Ok(())
}

/// The page that a person with one business lands on knows each question that they may answer, and nobody else's.
#[laravel::test]
async fn the_page_of_one_business_leads_to_its_question(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let landing = "/w/carinderia/today";
    app.get("/home").acting_as(&jen.owner).await.assert_redirect_to(landing);
    let (admin, bookkeeper, viewer) = (
        jen.member("admin").await?,
        jen.member("bookkeeper").await?,
        jen.member("viewer").await?,
    );
    let assert_told = async |waiting: i64, standing: i64| {
        for (user, told) in [
            (&jen.owner, json!({ "waiting": waiting, "standing": standing })),
            (&admin, json!({ "waiting": waiting, "standing": standing })),
            (&bookkeeper, json!({ "waiting": 0, "standing": 0 })),
            (&viewer, json!({ "waiting": 0, "standing": 0 })),
        ] {
            for path in [landing, "/w/carinderia", "/account", "/today"] {
                assert_eq!(jen.at_hand_on(path, user).await, told, "{path}");
            }
            assert_eq!(jen.at_hand(user).await, told);
        }
    };
    assert_told(0, 0).await;
    let evening = jen.evening_of_the_carinderia(shop_id).await?;
    jen.saved("day.close", "day-key-1", evening).await?;
    assert_told(1, 0).await;
    let answer = jen.answer_to(ICE, COST_OF_FOOD, "always").await?;
    jen.saved("question.answer", "answer-key-1", answer).await?;
    assert_told(0, 1).await;

    app.get("/today/at-hand").await.assert_redirect_to("/login");
    app.get("/today/at-hand")
        .acting_as(&viewer)
        .header("Accept", "application/json")
        .header("X-Books-Person", jen.owner.id.to_string())
        .await
        .assert_status(401);
    Ok(())
}

/// Every answer that holds always is on the page with its Forget, whatever its age and what came after it.
#[laravel::test]
async fn a_standing_answer_can_be_forgotten_as_long_as_it_stands(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::carinderia_with_numbers(&app, "carinderia").await?;
    let mut answered = Vec::new();
    for (position, (what, account, holds)) in [
        ("Soap", COST_OF_FOOD, "always"),
        ("Ice", RENT, "always"),
        ("Gas", RENT, "once"),
    ]
    .into_iter()
    .enumerate()
    {
        jen.saved(
            "cost.save",
            &format!("cost-key-{position}"),
            cost(&jen, shop_id, what, "90").await?,
        )
        .await?;
        let key = format!("cost.word:{}", what.to_lowercase());
        let answer = jen.answer_to(&key, account, holds).await?;
        answered.push(
            jen.saved("question.answer", &format!("answer-key-{position}"), answer)
                .await?,
        );
    }
    let taught = async |user: &User| -> laravel::Result<Value> {
        let page = jen.all_businesses(user).await?;
        let taught = page["taught"].as_array().expect("answers");
        Ok(taught
            .iter()
            .map(|one| json!([one["slug"], one["what"], one["account"], one["receipt_id"]]))
            .collect())
    };
    let soap = json!(["carinderia", "Soap", "Cost of Goods Sold", answered[0]]);
    let rent = jen.account(RENT).await?;
    let rent_name: Option<String> = db::query!("SELECT name FROM accounts WHERE id = {rent}")
        .scalar()
        .await?;
    let ice = json!(["carinderia", "Ice", rent_name, answered[1]]);
    let both = json!([ice, soap]);
    assert_eq!(taught(&jen.owner).await?, both);
    for (role, sees) in [("accountant", true), ("bookkeeper", false), ("viewer", false)] {
        let expected = if sees { both.clone() } else { json!([]) };
        let member = jen.member(role).await?;
        assert_eq!(taught(&member).await?, expected, "{role}");
    }

    // Six more saves, another month, and an account that takes no costs any more.
    for position in 0..6 {
        let amount = (position + 10).to_string();
        let market = cost(&jen, shop_id, "Market", &amount).await?;
        jen.saved("cost.save", &format!("market-key-{position}"), market)
            .await?;
    }
    db::query!("UPDATE accounts SET is_active = FALSE WHERE id = {rent}")
        .update()
        .await?;
    app.travel_to("2027-03-01T02:00:00Z".parse::<laravel::time::Timestamp>()?);
    assert_eq!(taught(&jen.owner).await?, both);

    assert_eq!(jen.undo(&answered[1], json!({})).await?["answer"], "done");
    assert_eq!(taught(&jen.owner).await?, json!([soap]));
    let page = jen.all_businesses(&jen.owner).await?;
    assert_eq!(page["question"]["blanks"], json!({ "what": "Ice" }));
    Ok(())
}
