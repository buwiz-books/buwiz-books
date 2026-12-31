//! Undo takes back in full what a receipt saved.

use app::accounting::{
    CreateJournalInput, CreateReconciliationInput, JournalLineInput, JournalService, ReconciliationService,
    StatementLineInput, TransactionKind,
};
use app::actions::receipts::{check_receipts, misfits};
use app::models::WorkspaceRole;
use app::tenancy::with_workspace_context;
use door_entry::post_door_entry;
use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Value, json};
use shop::{Business, id_of, shop, with};
use undo::undo_body;

#[path = "support/door_entry.rs"]
mod door_entry;
#[path = "support/shop.rs"]
mod shop;
#[path = "support/undo.rs"]
mod undo;

/// The rows of the table in docs/plans/blueprint/steps/step-1.md, "What can be undone".
#[derive(Debug, Clone, Copy)]
enum Case {
    FirstSaveOfAShop,
    FixOfAShop,
    Cost,
    UndoItself,
    SomethingNewer,
    TakenBackAlready,
    ClosedMonth,
    ClosedMonthWithAYes,
    ClosedUntilToday,
    MayNotBook,
    ReceiptOfAnotherBusiness,
    QuestionAndNotAReceipt,
}

#[laravel::test]
async fn every_row_of_the_table_gives_its_answer(app: Application) -> laravel::Result<()> {
    for (case, slug, answer, words) in [
        (
            Case::FirstSaveOfAShop,
            "first-shop",
            "refused",
            "A shop is not taken back. Change the shop instead.",
        ),
        (
            Case::FixOfAShop,
            "fixed-shop",
            "refused",
            "A shop is not taken back. Change the shop instead.",
        ),
        (Case::Cost, "cost", "done", ""),
        (
            Case::UndoItself,
            "undo-itself",
            "refused",
            "An Undo is not taken back. Save it again instead.",
        ),
        (
            Case::SomethingNewer,
            "newer",
            "refused",
            "Something newer changed this cost. Take that back first.",
        ),
        (Case::TakenBackAlready, "already", "already_done", ""),
        (
            Case::ClosedMonth,
            "closed",
            "question",
            "The books are closed until 2027-01-18. Write this today, 2027-01-20? It still counts for tax on 2027-01-18.",
        ),
        (Case::ClosedMonthWithAYes, "closed-yes", "done", ""),
        (
            Case::ClosedUntilToday,
            "closed-today",
            "refused",
            "The books are closed until today. Open them first, or do this tomorrow.",
        ),
        (Case::MayNotBook, "may-not", "403", ""),
        (
            Case::ReceiptOfAnotherBusiness,
            "another",
            "refused",
            "This receipt is not in this business.",
        ),
        (
            Case::QuestionAndNotAReceipt,
            "question",
            "refused",
            "This receipt is not in this business.",
        ),
    ] {
        let (jen, shop_id) = Business::with_shop(&app, slug).await?;
        let ice = jen.cost("ice-key-1", jen.ice(shop_id).await?).await;
        let mut person = jen.owner.clone();
        let mut answers = json!({});
        let receipt = match case {
            Case::Cost => ice,
            Case::FirstSaveOfAShop => receipt_of(&jen, "shop-key-1").await?,
            Case::FixOfAShop => {
                jen.save_shop("shop-key-2", with(shop("Jen's Carinderia"), json!({ "shop": shop_id })))
                    .await;
                receipt_of(&jen, "shop-key-2").await?
            }
            Case::UndoItself => {
                let undone = jen.undo(&ice, json!({})).await?;
                undone["receipt"]["id"].as_str().expect("a receipt").to_string()
            }
            Case::SomethingNewer => {
                let id = jen.id;
                db::query!("UPDATE costs SET rev = 2 WHERE workspace_id = {id}")
                    .update()
                    .await?;
                ice
            }
            Case::TakenBackAlready => {
                assert_eq!(jen.undo(&ice, json!({})).await?["answer"], "done");
                ice
            }
            Case::ClosedMonth => {
                jen.closed_until("2027-01-18").await?;
                ice
            }
            Case::ClosedMonthWithAYes => {
                jen.closed_until("2027-01-18").await?;
                answers = json!({ "write_today": true });
                ice
            }
            Case::ClosedUntilToday => {
                jen.closed_until("2027-01-20").await?;
                ice
            }
            Case::MayNotBook => {
                person = jen.member("viewer").await?;
                ice
            }
            Case::ReceiptOfAnotherBusiness => {
                let (other, other_shop) = Business::with_shop(&app, "the-other-one").await?;
                other.cost("ice-key-1", other.ice(other_shop).await?).await
            }
            Case::QuestionAndNotAReceipt => str::uuid().to_string(),
        };

        let (counts, journal) = (jen.counts().await?, jen.journal().await?);
        let mut body = undo_body(&receipt, answers);
        let look = jen.knock(&person, body.clone()).await;
        assert_eq!(jen.counts().await?, counts, "{case:?}: a look writes nothing");
        if answer == "403" {
            look.assert_status(403);
            body["save"] = json!(true);
            jen.knock(&person, body).await.assert_status(403);
        } else {
            let look = look.json();
            body["save"] = json!(true);
            body["seen_hash"] = look["seen_hash"].clone();
            let saved = jen.knock(&person, body.clone()).await.json();
            assert_eq!(saved["answer"], answer, "{case:?}: {saved}");
            if answer == "done" {
                assert_eq!(look["answer"], "ready", "{case:?}: {look}");
                let [entries, lines, costs, money_lines, receipts, bridge] = counts;
                let one_more = [entries + 1, lines + 2, costs, money_lines, receipts + 1, bridge + 1];
                assert_eq!(jen.counts().await?, one_more, "{case:?}");
                assert_eq!(jen.balance("60100").await?, Decimal::from(0), "{case:?}");
            } else {
                assert_eq!(look, saved, "{case:?}");
                assert_eq!(jen.counts().await?, counts, "{case:?}");
            }
            let said = saved.get("why").or(saved.get("words")).and_then(Value::as_str);
            assert_eq!(said.unwrap_or(""), words, "{case:?}: {saved}");
            jen.assert_undo_kept_the_books(&journal, body).await?;
        }
        if answer != "done" {
            assert_eq!(jen.counts().await?, counts, "{case:?}");
        }
    }
    Ok(())
}

async fn receipt_of(jen: &Business, key: &str) -> laravel::Result<String> {
    let id = jen.id;
    let receipt: Option<Uuid> =
        db::query!("SELECT id FROM action_receipts WHERE workspace_id = {id} AND repeat_key = {key}")
            .scalar()
            .await?;
    Ok(receipt.expect("a receipt").to_string())
}

/// How many costs and how many money lines have this state.
async fn in_state(jen: &Business, state: &str) -> laravel::Result<(i64, i64)> {
    let id = jen.id;
    let counts = db::query!(
        "SELECT (SELECT COUNT(*) FROM costs WHERE workspace_id = {id} AND state = {state}),
                (SELECT COUNT(*) FROM money_lines WHERE workspace_id = {id} AND state = {state})"
    )
    .select_one_as()
    .await?;
    Ok(counts.expect("two counts"))
}

#[laravel::test]
async fn an_undo_names_the_receipt_and_the_entry_that_it_takes_back(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::with_shop(&app, "carinderia").await?;
    let ice = jen.cost("ice-key-1", jen.ice(shop_id).await?).await;
    let look = jen.knock(&jen.owner, undo_body(&ice, json!({}))).await.json();
    assert_eq!(look["answer"], "ready", "{look}");
    assert_eq!((&look["what"], &look["day"]), (&json!("Ice"), &json!("2027-01-18")));
    let lines: Vec<_> = look["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .map(|line| [&line["account_number"], &line["side"], &line["amount"], &line["day"]])
        .collect();
    let day = json!("2027-01-18");
    assert_eq!(
        lines,
        [
            [&json!("60100"), &json!("credit"), &json!("90"), &day],
            [&json!("10100"), &json!("debit"), &json!("90"), &day],
        ]
    );

    let undone = jen.undo(&ice, json!({})).await?;
    assert_eq!(undone["receipt"]["records"][0]["entries"], 1);
    assert_eq!(in_state(&jen, "taken_back").await?, (1, 1));
    let (id, undo_id, ice_id) = (jen.id, id_of(&undone["receipt"]["id"]), id_of(&json!(ice)));
    let linked: Option<i64> = db::query!(
        "SELECT COUNT(*)
         FROM action_receipts undo
         JOIN entry_sources back ON back.receipt_id = undo.id AND back.takes_back
         JOIN journal_headers entry ON entry.id = back.journal_id
         JOIN journal_headers old ON old.id = entry.reverses_journal_id AND old.reversed_by_journal_id = entry.id
         JOIN entry_sources saved ON saved.journal_id = old.id AND saved.receipt_id = undo.undoes_receipt_id
         WHERE undo.workspace_id = {id} AND undo.id = {undo_id} AND undo.undoes_receipt_id = {ice_id}
           AND undo.repeat_key = {ice} AND entry.entry_date = old.entry_date AND entry.tax_day IS NULL"
    )
    .scalar()
    .await?;
    assert_eq!(linked, Some(1));
    Ok(())
}

#[laravel::test]
async fn an_undo_takes_only_the_receipt_as_its_key(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::with_shop(&app, "carinderia").await?;
    let ice = jen.cost("ice-key-1", jen.ice(shop_id).await?).await;
    let counts = jen.counts().await?;
    for save in [false, true] {
        let another_key = json!({ "repeat_key": "undo-key-1", "save": save });
        let refused = jen
            .knock(&jen.owner, with(undo_body(&ice, json!({})), another_key))
            .await;
        refused.assert_status(422);
        assert!(refused.text().contains(&ice), "{}", refused.text());
    }
    assert_eq!(jen.counts().await?, counts);
    Ok(())
}

#[laravel::test]
async fn undo_pressed_twice_posts_one_entry(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::with_shop(&app, "carinderia").await?;
    let ice = jen.cost("ice-key-1", jen.ice(shop_id).await?).await;
    let first = jen.undo(&ice, json!({})).await?;
    let counts = jen.counts().await?;
    let second = jen.undo(&ice, json!({})).await?;
    assert_eq!(
        (&first["answer"], &second["answer"]),
        (&json!("done"), &json!("already_done"))
    );
    assert_eq!(first["receipt"], second["receipt"]);
    assert_eq!(jen.counts().await?, counts);
    assert_eq!(jen.balance("60100").await?, Decimal::from(0));
    assert_eq!(jen.balance("10100").await?, Decimal::from(0));
    Ok(())
}

#[laravel::test]
async fn a_late_repeat_after_undo_answers_already_taken_back(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::with_shop(&app, "carinderia").await?;
    let blanks = jen.ice(shop_id).await?;
    let ice = jen.cost("ice-key-1", blanks.clone()).await;
    jen.undo(&ice, json!({})).await?;
    let counts = jen.counts().await?;
    let late = jen.act("cost.save", "ice-key-1", blanks).await;
    assert_eq!(late["answer"], "already_taken_back", "{late}");
    assert_eq!(late["receipt"]["id"], json!(ice));
    assert_eq!(jen.counts().await?, counts);
    assert_eq!(jen.balance("60100").await?, Decimal::from(0));
    Ok(())
}

#[laravel::test]
async fn save_undo_and_save_again_gives_one_live_cost(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::with_shop(&app, "carinderia").await?;
    let blanks = jen.ice(shop_id).await?;
    let ice = jen.cost("ice-key-1", blanks.clone()).await;
    jen.undo(&ice, json!({})).await?;
    // The first one does not count any more, so nobody is asked whether this is another one.
    jen.cost("ice-key-2", blanks).await;
    assert_eq!(in_state(&jen, "counted").await?, (1, 1));
    assert_eq!(in_state(&jen, "taken_back").await?, (1, 1));
    assert_eq!(jen.balance("60100").await?, Decimal::from(90));
    assert_eq!(misfits().await?, []);
    Ok(())
}

#[laravel::test]
async fn a_closed_month_asks_first(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::with_shop(&app, "carinderia").await?;
    let ice = jen.cost("ice-key-1", jen.ice(shop_id).await?).await;
    let mut body = undo_body(&ice, json!({}));
    let look = jen.knock(&jen.owner, body.clone()).await.json();
    body["save"] = json!(true);
    body["seen_hash"] = look["seen_hash"].clone();

    // The month is closed between the look and the press.
    jen.closed_until("2027-01-18").await?;
    let counts = jen.counts().await?;
    let asked = jen.knock(&jen.owner, body.clone()).await.json();
    assert_eq!(asked["question"], "closed_month", "{asked}");
    // A yes to numbers that the person did not see is asked too.
    body["answers"] = json!({ "write_today": true });
    let asked = jen.knock(&jen.owner, body).await.json();
    assert_eq!(asked["question"], "look_again", "{asked}");
    assert_eq!(asked["lines"][0]["day"], "2027-01-20");
    assert_eq!(asked["lines"][0]["tax_day"], "2027-01-18");
    assert_eq!(jen.counts().await?, counts);

    let undone = jen.undo(&ice, json!({ "write_today": true })).await?;
    assert_eq!(undone["answer"], "done", "{undone}");
    let id = jen.id;
    let days: Option<(Date, Date)> = db::query!(
        "SELECT entry_date, tax_day FROM journal_headers WHERE workspace_id = {id} AND reverses_journal_id IS NOT NULL"
    )
    .select_one_as()
    .await?;
    assert_eq!(days, Some(("2027-01-20".parse()?, "2027-01-18".parse()?)));
    Ok(())
}

#[laravel::test]
async fn today_is_closed_too(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::with_shop(&app, "carinderia").await?;
    let ice = jen.cost("ice-key-1", jen.ice(shop_id).await?).await;
    jen.closed_until("2027-01-20").await?;
    for answers in [json!({}), json!({ "write_today": true })] {
        let refused = jen.undo(&ice, answers).await?;
        assert_eq!(refused["answer"], "refused", "{refused}");
        assert_eq!(
            refused["why"],
            "The books are closed until today. Open them first, or do this tomorrow."
        );
    }
    assert_eq!(jen.balance("60100").await?, Decimal::from(90));
    Ok(())
}

#[laravel::test]
async fn only_a_person_who_may_book_can_undo(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::with_shop(&app, "carinderia").await?;
    let ice = jen.cost("ice-key-1", jen.ice(shop_id).await?).await;
    let counts = jen.counts().await?;
    let stranger = shop::person("stranger@example.com").await?;
    let look = jen.knock(&jen.owner, undo_body(&ice, json!({}))).await.json();
    let body = with(
        undo_body(&ice, json!({})),
        json!({ "save": true, "seen_hash": look["seen_hash"] }),
    );
    for person in [jen.member("bookkeeper").await?, jen.member("viewer").await?, stranger] {
        for save in [false, true] {
            let answer = jen.knock(&person, with(body.clone(), json!({ "save": save }))).await;
            answer.assert_status(403);
        }
        assert_eq!(jen.counts().await?, counts);
    }

    // Somebody else than the one who saved it, who may book.
    let accountant = jen.member("accountant").await?;
    let undone = jen.knock(&accountant, body).await.json();
    assert_eq!(undone["answer"], "done", "{undone}");
    assert_eq!(jen.balance("60100").await?, Decimal::from(0));
    Ok(())
}

/// Posts `amount` in the bank from sales, as a person types it.
async fn sales_in_the_bank(jen: &Business, day: &str, amount: &str) -> laravel::Result<Uuid> {
    let (id, owner, date, amount) = (
        jen.id,
        jen.owner.id as i64,
        day.parse::<Date>()?,
        amount.parse::<Decimal>()?,
    );
    let (bank, sales) = (account(jen, "10200").await?, account(jen, "40100").await?);
    let zero = Decimal::from(0);
    let line = |account_id, debit, credit| JournalLineInput {
        account_id,
        description: None,
        debit,
        credit,
        party_id: None,
        tax_code_id: None,
        dimension_id: None,
    };
    let input = CreateJournalInput {
        entry_date: date,
        transaction_type: TransactionKind::Journal,
        description: "Sales".into(),
        reference: None,
        currency_code: "PHP".into(),
        exchange_rate: None,
        party_id: None,
        idempotency_key: None,
        lines: vec![
            line(bank, amount.clone(), zero.clone()),
            line(sales, zero.clone(), amount.clone()),
        ],
    };
    let entry = with_workspace_context(id, Some(owner), WorkspaceRole::Owner, async move |_| {
        JournalService::create_journal(id, "PHP", owner, input, true).await
    })
    .await?;
    Ok(entry.header.id)
}

async fn account(jen: &Business, number: &str) -> laravel::Result<Uuid> {
    let id = jen.id;
    let account = db::query!("SELECT id FROM accounts WHERE workspace_id = {id} AND account_number = {number}")
        .scalar()
        .await?;
    Ok(account.expect("an account"))
}

/// Finishes a bank check with one line, which is matched with the line of `entry` on the bank.
async fn finished_bank_check(
    jen: &Business,
    [start, end]: [&str; 2],
    [opening, moved, closing]: [&str; 3],
    entry: Uuid,
) -> laravel::Result<Uuid> {
    let (id, owner, place) = (jen.id, jen.owner.id as i64, jen.place("10200").await?);
    let bank = account(jen, "10200").await?;
    let line = db::query!("SELECT id FROM journal_lines WHERE journal_header_id = {entry} AND account_id = {bank}")
        .scalar::<Uuid>()
        .await?
        .expect("a line on the bank");
    let check = CreateReconciliationInput {
        financial_account_id: place,
        statement_start_date: start.parse()?,
        statement_end_date: end.parse()?,
        beginning_balance: Some(opening.parse()?),
        statement_ending_balance: closing.parse()?,
    };
    let statement_line = StatementLineInput {
        transaction_date: end.parse()?,
        description: "From the bank".into(),
        reference: None,
        amount: moved.parse()?,
        external_id: None,
        bbox: None,
        page: None,
    };
    with_workspace_context(id, Some(owner), WorkspaceRole::Owner, async move |_| {
        let check = ReconciliationService::create(id, check).await?.id;
        let lines = ReconciliationService::add_statement_lines(id, check, vec![statement_line]).await?;
        ReconciliationService::match_statement_line(id, owner, check, lines[0].id, vec![line]).await?;
        ReconciliationService::finalize(id, owner, check).await?;
        Ok(check)
    })
    .await
}

/// A finished check of the bank does not stop the Undo of a payment that is not in it. A payment that is in it waits
/// until the check is opened again, as for every other entry (BP-39).
#[laravel::test]
async fn undo_works_after_a_finished_bank_check(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::with_shop(&app, "carinderia").await?;
    let sales = sales_in_the_bank(&jen, "2026-12-20", "397100").await?;
    let december = ["2026-12-01", "2026-12-31"];
    finished_bank_check(&jen, december, ["0", "397100", "397100"], sales).await?;
    let from_the_bank = json!({ "paid_from": jen.place("10200").await?, "what": "Rent", "amount": "15,000" });
    let rent = with(jen.ice(shop_id).await?, from_the_bank);

    let first = jen.cost("rent-key-1", rent.clone()).await;
    assert_eq!(jen.undo(&first, json!({})).await?["answer"], "done");
    assert_eq!(jen.balance("10200").await?, Decimal::from(397_100));

    let second = jen.cost("rent-key-2", rent).await;
    let second_id = id_of(&json!(second));
    let entry = db::query!("SELECT journal_id FROM entry_sources WHERE receipt_id = {second_id}")
        .scalar::<Uuid>()
        .await?
        .expect("an entry");
    let january = ["2027-01-01", "2027-01-19"];
    let check = finished_bank_check(&jen, january, ["397100", "-15000", "382100"], entry).await?;
    let refused = jen.undo(&second, json!({})).await?;
    assert_eq!(refused["answer"], "refused", "{refused}");
    assert_eq!(
        refused["why"],
        "Journal is cleared in a finalized reconciliation; reopen the reconciliation first"
    );
    assert_eq!(jen.balance("10200").await?, Decimal::from(382_100));

    let (id, owner) = (jen.id, jen.owner.id as i64);
    with_workspace_context(id, Some(owner), WorkspaceRole::Owner, async move |_| {
        ReconciliationService::reopen(id, owner, check, "The rent was typed twice").await
    })
    .await?;
    assert_eq!(jen.undo(&second, json!({})).await?["answer"], "done");
    assert_eq!(jen.balance("10200").await?, Decimal::from(397_100));
    Ok(())
}

#[laravel::test]
async fn an_undo_that_can_not_write_its_receipt_leaves_nothing(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::with_shop(&app, "carinderia").await?;
    let ice = jen.cost("ice-key-1", jen.ice(shop_id).await?).await;
    let (counts, journal) = (jen.counts().await?, jen.journal().await?);
    // Another program wrote an Undo of the same receipt under a key of its own.
    let (undo_id, ice_id, hash) = (str::uuid(), id_of(&json!(ice)), "a".repeat(64));
    let records = json!([{ "entries": 0 }]);
    db::query!(
        "INSERT INTO action_receipts (
             id, workspace_id, action, action_version, effect, repeat_key, request_hash, blanks, records, actor_id,
             undoes_receipt_id
         )
         SELECT {undo_id}::uuid, workspace_id, 'undo', 1, 'book', 'undo-key-1', {hash}::text, '{{}}',
                {records}::jsonb, actor_id, id
         FROM action_receipts WHERE id = {ice_id}"
    )
    .insert()
    .await?;
    let mut body = undo_body(&ice, json!({}));
    let look = jen.knock(&jen.owner, body.clone()).await.json();
    assert_eq!(look["answer"], "ready", "{look}");
    body["save"] = json!(true);
    body["seen_hash"] = look["seen_hash"].clone();
    // The database refuses the second one, and the whole Undo is rolled back.
    let _ = jen.knock(&jen.owner, body).await;
    let [entries, lines, costs, money_lines, receipts, bridge] = counts;
    assert_eq!(
        jen.counts().await?,
        [entries, lines, costs, money_lines, receipts + 1, bridge]
    );
    assert_eq!(jen.journal().await?, journal);
    assert_eq!(in_state(&jen, "counted").await?, (1, 1));
    Ok(())
}

#[laravel::test]
async fn the_check_finds_an_entry_without_a_receipt(app: Application) -> laravel::Result<()> {
    let (jen, shop_id) = Business::with_shop(&app, "carinderia").await?;
    let ice = jen.cost("ice-key-1", jen.ice(shop_id).await?).await;
    jen.undo(&ice, json!({})).await?;
    assert_eq!(misfits().await?, []);

    let lines = [("60100", None, "90", "0"), ("10100", None, "0", "90")];
    let day = "2027-01-18".parse()?;
    let alone = post_door_entry(jen.id, jen.owner.id as i64, day, None, None, &lines).await?;
    let found: Vec<_> = misfits().await?.into_iter().map(|one| (one.kind, one.id)).collect();
    assert_eq!(found, [("entry".to_string(), alone)]);
    let counts = jen.counts().await?;
    check_receipts().await?;
    assert_eq!(jen.counts().await?, counts, "the check only looks");
    Ok(())
}

#[laravel::test]
async fn a_receipt_without_an_entry_is_no_problem_when_it_says_so(app: Application) -> laravel::Result<()> {
    let (jen, _) = Business::with_shop(&app, "carinderia").await?;
    let (id, owner, hash) = (jen.id, jen.owner.id as i64, "a".repeat(64));
    for (key, records, problems) in [
        ("says-none", json!([{ "type": "cost", "entries": 0 }]), 0),
        ("says-one", json!([{ "type": "cost", "entries": 1 }]), 1),
        ("says-nothing", json!([{ "type": "cost" }]), 2),
        ("has-no-record", json!([]), 3),
    ] {
        let receipt = str::uuid();
        db::query!(
            "INSERT INTO action_receipts (
                 id, workspace_id, action, action_version, effect, repeat_key, request_hash, blanks, records, actor_id
             )
             VALUES ({receipt}, {id}, 'cost.save', 1, 'book', {key}, {hash}, '{{}}', {records}, {owner})"
        )
        .insert()
        .await?;
        assert_eq!(misfits().await?.len(), problems, "{key}");
    }
    Ok(())
}

/// Writes 300 receipts by SQL. One after the other says 0, 1 and 2 entries, and has them.
async fn many_receipts(jen: &Business) -> laravel::Result<()> {
    let (id, owner, hash) = (jen.id, jen.owner.id as i64, "a".repeat(64));
    db::query!(
        "WITH made AS MATERIALIZED (
             SELECT n, n % 3 AS entries, gen_random_uuid() AS id FROM generate_series(1, 300) n
         ),
         posted AS MATERIALIZED (
             SELECT made.id AS receipt_id, gen_random_uuid() AS id
             FROM made CROSS JOIN LATERAL generate_series(1, made.entries)
         ),
         receipts AS (
             INSERT INTO action_receipts (
                 id, workspace_id, action, action_version, effect, repeat_key, request_hash, blanks, records, actor_id
             )
             SELECT id, {id}::uuid, 'cost.save', 1, 'book', 'many-key-' || n, {hash}::text, jsonb_build_object(),
                    jsonb_build_array(jsonb_build_object('type', 'cost', 'entries', entries)), {owner}::bigint
             FROM made
         ),
         entries AS (
             INSERT INTO journal_headers (
                 id, workspace_id, entry_date, transaction_type, status, description, currency_code, created_by, source
             )
             SELECT id, {id}::uuid, DATE '2027-01-18', 'journal', 'draft', 'Many', 'PHP', {owner}::bigint, 'system'
             FROM posted
         )
         INSERT INTO entry_sources (
             id, workspace_id, journal_id, receipt_id, record_type, record_id, version, part
         )
         SELECT gen_random_uuid(), {id}::uuid, id, receipt_id, 'cost', gen_random_uuid(), 1, 'cost' FROM posted"
    )
    .insert()
    .await?;
    Ok(())
}

/// How many entries and how many receipts of the business do not fit.
async fn misfits_of(jen: &Business) -> laravel::Result<(usize, usize)> {
    let found = misfits().await?;
    let of_kind = |kind: &str| {
        let own = found
            .iter()
            .filter(|one| one.workspace_id == jen.id && one.kind == kind);
        own.count()
    };
    Ok((of_kind("entry"), of_kind("receipt")))
}

#[laravel::test]
async fn the_check_counts_many_receipts_of_each_business_on_their_own(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let luz = Business::without_vat(&app, "carwash").await?;
    many_receipts(&jen).await?;
    many_receipts(&luz).await?;
    assert_eq!(jen.counts().await?[4..], [300, 300]);
    assert_eq!(misfits().await?, []);

    // Three receipts of the Carinderia say one entry more than they have: with 0, with 1 and with 2.
    let (jen_id, luz_id) = (jen.id, luz.id);
    db::query!(
        "UPDATE action_receipts
         SET records = jsonb_build_array(jsonb_build_object('entries', (records->0->>'entries')::int + 1))
         WHERE workspace_id = {jen_id} AND repeat_key IN ('many-key-3', 'many-key-4', 'many-key-5')"
    )
    .update()
    .await?;
    assert_eq!(misfits_of(&jen).await?, (0, 3));
    assert_eq!(misfits_of(&luz).await?, (0, 0));

    // Two receipts of the Carwash lose their bridge rows: one row of the first, and two of the second.
    db::query!(
        "DELETE FROM entry_sources
         WHERE receipt_id IN (
             SELECT id FROM action_receipts
             WHERE workspace_id = {luz_id} AND repeat_key IN ('many-key-1', 'many-key-2')
         )"
    )
    .delete()
    .await?;
    assert_eq!(misfits_of(&jen).await?, (0, 3));
    assert_eq!(misfits_of(&luz).await?, (3, 2));
    Ok(())
}
