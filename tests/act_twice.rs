//! Two people at the door at the same moment, each on a connection of their own.

use external_database::finish_once_waited_for;
use external_database::raw_postgres::PgConnection;
use laravel::db;
use laravel::foundation::Application;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use serde_json::{Value, json};
use shop::{Business, NOTHING, ONE_COST, shop, with};
use undo::undo_body;

#[path = "support/asked.rs"]
mod asked;
#[path = "support/evening.rs"]
mod evening;
#[path = "support/external_database.rs"]
mod external_database;
#[path = "support/shop.rs"]
mod shop;
#[path = "support/undo.rs"]
mod undo;

/// Holds up a save before it writes its receipt, which is its last step.
const HOLD_RECEIPTS: &str = "BEGIN; LOCK TABLE action_receipts IN SHARE MODE";

/// Runs `scenario` with the Carinderia in a database of its own. The connection is for a third person.
async fn in_own_database(
    scenario: impl AsyncFnOnce(Business, Uuid, PgConnection) -> laravel::Result<()>,
) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app("act_twice").await?;
    let url = external_database::database_url(&database)?;
    let app = external_app.clone();
    let outcome = external_app
        .scope(async move || {
            let jen = Business::without_vat(&app, "carinderia").await?;
            let shop_id = jen.save_shop("shop-key-1", shop("The Carinderia")).await;
            scenario(jen, shop_id, PgConnection::connect(&url).await?).await
        })
        .await;
    external_database::drop_database(database).await?;
    outcome
}

#[laravel::test]
async fn two_saves_at_the_same_moment_give_one_entry(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, shop_id, mut third| {
        let body = jen.seen("cost.save", "ice-key-1", jen.ice(shop_id).await?).await;
        third.batch(HOLD_RECEIPTS).await?;
        let (one, other, released) = tokio::join!(
            jen.knock(&jen.owner, body.clone()),
            jen.knock(&jen.owner, body.clone()),
            finish_once_waited_for(&mut third, 2, ""),
        );
        released?;
        let mut answers = [one, other].map(|answer| answer.json()["answer"].as_str().unwrap().to_string());
        answers.sort();
        assert_eq!(answers, ["already_done", "done"]);
        assert_eq!(jen.rows().await?, ONE_COST);
        assert_eq!(jen.balance("60100").await?, Decimal::from(90));
        Ok(())
    })
    .await
}

#[laravel::test]
async fn the_same_cost_from_two_phones_at_the_same_moment_is_asked(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, shop_id, mut third| {
        let one = jen.seen("cost.save", "ice-key-1", jen.ice(shop_id).await?).await;
        // The other phone says that the box at home paid it.
        let from_the_box = with(
            jen.ice(shop_id).await?,
            json!({ "paid_from": jen.place("10110").await? }),
        );
        let other = jen.seen("cost.save", "ice-key-2", from_the_box).await;
        third.batch(HOLD_RECEIPTS).await?;
        let (one, other, released) = tokio::join!(
            jen.knock(&jen.owner, one),
            jen.knock(&jen.owner, other),
            finish_once_waited_for(&mut third, 2, ""),
        );
        released?;
        let mut answers = [one, other].map(|answer| answer.json()["answer"].as_str().unwrap().to_string());
        answers.sort();
        assert_eq!(answers, ["done", "question"]);
        assert_eq!(jen.rows().await?, ONE_COST);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn two_shops_at_the_same_moment_get_two_drawers(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, _, mut third| {
        let [shops, places, accounts, locations, receipts] = jen.setup().await?;
        let bodies = [
            jen.seen("shop.save", "shop-key-2", shop("Night Food")).await,
            jen.seen("shop.save", "shop-key-3", shop("Party Trays")).await,
        ];
        let [one, other] = bodies;
        third.batch(HOLD_RECEIPTS).await?;
        let (one, other, released) = tokio::join!(
            jen.knock(&jen.owner, one),
            jen.knock(&jen.owner, other),
            finish_once_waited_for(&mut third, 2, ""),
        );
        released?;
        assert_eq!(
            (one.json()["answer"].clone(), other.json()["answer"].clone()),
            (json!("done"), json!("done"))
        );
        let expected = [shops + 2, places + 2, accounts + 2, locations + 2, receipts + 2];
        assert_eq!(jen.setup().await?, expected);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_role_that_is_lost_between_the_card_and_save_is_refused(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, shop_id, mut third| {
        let accountant = jen.member("accountant").await?;
        let body = jen.seen("cost.save", "ice-key-1", jen.ice(shop_id).await?).await;
        // The request finds the old role on its way to the door, and waits there for the change.
        let take_the_role = format!(
            "BEGIN; UPDATE workspace_members SET role = 'viewer' WHERE workspace_id = '{}' AND user_id = {}",
            jen.id, accountant.id
        );
        third.batch(&take_the_role).await?;
        let (answer, taken) = tokio::join!(jen.knock(&accountant, body), finish_once_waited_for(&mut third, 1, ""),);
        taken?;
        answer.assert_status(403);
        assert_eq!(jen.rows().await?, NOTHING);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_shop_is_not_saved_while_its_income_account_is_deactivated(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, shop_id, mut third| {
        let changed = with(shop("Jen's Carinderia"), json!({ "shop": shop_id }));
        let body = jen.seen("shop.save", "shop-key-2", changed).await;
        let before = jen.setup().await?;
        let deactivate = format!(
            "BEGIN; UPDATE accounts SET is_active = FALSE
             WHERE id = (SELECT income_account_id FROM shops WHERE id = '{shop_id}')"
        );
        third.batch(&deactivate).await?;
        let (answer, deactivated) =
            tokio::join!(jen.knock(&jen.owner, body), finish_once_waited_for(&mut third, 1, ""),);
        deactivated?;
        let answer = answer.json();
        assert_eq!(answer["answer"], "refused", "{answer}");
        assert!(answer["why"].as_str().unwrap().contains("is not active"), "{answer}");
        assert_eq!(jen.setup().await?, before);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_member_who_is_removed_during_a_save_of_the_shop_is_not_asked(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, shop_id, mut third| {
        let ana = jen.member("bookkeeper").await?;
        let ana_id = ana.id as i64;
        let member: Option<Uuid> = db::query!("SELECT id FROM workspace_members WHERE user_id = {ana_id}")
            .scalar()
            .await?;
        let member = format!("/w/{}/members/{}", jen.slug, member.expect("a member"));
        let asks_her = json!({ "shop": shop_id, "who_closes": ana.id.to_string() });
        let body = jen
            .seen("shop.save", "shop-key-2", with(shop("The Carinderia"), asks_her))
            .await;
        third.batch(HOLD_RECEIPTS).await?;
        let removal = async {
            // The save holds the shop by now.
            for _ in 0..1500 {
                let waiting: Option<i64> = db::query!(
                    "SELECT COUNT(*) FROM pg_stat_activity
                     WHERE datname = current_database() AND wait_event_type = 'Lock'"
                )
                .scalar()
                .await?;
                if waiting == Some(1) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            Ok::<_, laravel::Error>(jen.app.delete(member).acting_as(&jen.owner).await)
        };
        let (saved, removed, released) = tokio::join!(
            jen.knock(&jen.owner, body),
            removal,
            finish_once_waited_for(&mut third, 2, ""),
        );
        released?;
        assert_eq!(saved.json()["answer"], "done");
        removed?.assert_status(200);
        let still_asked: Option<i64> = db::query!("SELECT COUNT(*) FROM shops WHERE asks_user_id = {ana_id}")
            .scalar()
            .await?;
        assert_eq!(still_asked, Some(0));
        Ok(())
    })
    .await
}

/// Points the box at home and GCash at two accounts that have no place yet, "10950" and "10951".
async fn move_box_and_gcash(jen: &Business) -> laravel::Result<()> {
    let id = jen.id;
    for (number, role) in [("10950", "gcash"), ("10951", "box_at_home")] {
        db::query!(
            "WITH made AS (
                 INSERT INTO accounts (
                     id, workspace_id, account_number, name, account_type, normal_balance, currency_code
                 )
                 VALUES (gen_random_uuid(), {id}, {number}, {role}, 'asset', 'debit', 'PHP')
                 RETURNING id
             )
             UPDATE category_mappings SET account_id = (SELECT id FROM made)
             WHERE workspace_id = {id} AND source_key = {role}"
        )
        .update()
        .await?;
    }
    Ok(())
}

/// Leaves "10950" as the only account that is called GCash, without a mapping.
async fn forget_gcash(jen: &Business) -> laravel::Result<()> {
    let id = jen.id;
    db::query!("DELETE FROM category_mappings WHERE workspace_id = {id} AND source_key = 'gcash'")
        .delete()
        .await?;
    db::query!(
        "UPDATE accounts SET name = CASE account_number WHEN '10950' THEN 'GCash' ELSE 'Old GCash' END
         WHERE workspace_id = {id} AND account_number IN ('10950', '10120')"
    )
    .update()
    .await?;
    Ok(())
}

/// Holds up a save at the workspace row, and makes a place on the account with this number.
fn make_place(jen: &Business, place_id: Uuid, number: &str, kind: &str) -> String {
    format!(
        "SELECT id FROM workspaces WHERE id = '{id}' FOR SHARE;
         INSERT INTO financial_accounts (id, workspace_id, account_id, name, account_kind, currency_code)
         SELECT '{place_id}', '{id}', a.id, 'By hand', '{kind}', 'PHP'
         FROM accounts a WHERE a.workspace_id = '{id}' AND a.account_number = '{number}'",
        id = jen.id
    )
}

#[laravel::test]
async fn a_place_that_is_made_during_a_save_of_the_shop_is_held_before_it_is_used(
    _app: Application,
) -> laravel::Result<()> {
    // The account of GCash is found by its mapping, or by its name.
    for is_mapped in [true, false] {
        in_own_database(async |jen, _, mut third| {
            move_box_and_gcash(&jen).await?;
            if !is_mapped {
                forget_gcash(&jen).await?;
            }
            let body = jen.seen("shop.save", "shop-key-2", shop("Night Food")).await;
            let place_id = str::uuid();
            let make = make_place(&jen, place_id, "10950", "ewallet");
            third.batch(&format!("BEGIN; {make}")).await?;
            let (asked, made) = tokio::join!(
                jen.knock(&jen.owner, body.clone()),
                finish_once_waited_for(&mut third, 1, "")
            );
            made?;
            // The second round has the new place, which the person did not see yet.
            let asked = asked.json();
            assert_eq!(asked["question"], "look_again", "{asked}");
            let mut again = body;
            again["seen_hash"] = asked["seen_hash"].clone();
            let saved = jen.knock(&jen.owner, again).await.json();
            assert_eq!(saved["answer"], "done", "{saved}");
            let gcash: Option<Uuid> = db::query!("SELECT gcash_place_id FROM shops WHERE name = 'Night Food'")
                .scalar()
                .await?;
            assert_eq!(gcash, Some(place_id));
            Ok(())
        })
        .await?;
    }
    Ok(())
}

#[laravel::test]
async fn a_second_place_that_is_made_during_a_save_of_the_shop_refuses_it(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, _, mut third| {
        move_box_and_gcash(&jen).await?;
        let body = jen.seen("shop.save", "shop-key-2", shop("Night Food")).await;
        let before = jen.setup().await?;
        let (first, second, workspace_id) = (str::uuid(), str::uuid(), jen.id);
        // A fourth person holds the token of the first new place, so the second round waits for it.
        let mut fourth = db::begin().await?;
        fourth
            .scope(async |_| {
                db::query!(
                    "SELECT pg_advisory_xact_lock(
                         ('x' || encode(substring(sha256(
                             convert_to('books.financial-account-scope.v1', 'UTF8') || '\\x00'::bytea
                             || uuid_send({workspace_id}::uuid) || uuid_send({first}::uuid)
                         ) FROM 1 FOR 8), 'hex'))::bit(64)::bigint
                     )"
                )
                .statement()
                .await
            })
            .await?;
        third
            .batch(&format!("BEGIN; {}", make_place(&jen, first, "10950", "ewallet")))
            .await?;
        let make_both = async {
            finish_once_waited_for(&mut third, 1, "").await?;
            for _ in 0..1500 {
                let waits_for_the_token: Option<bool> = db::query!(
                    "SELECT EXISTS (
                         SELECT 1 FROM pg_stat_activity
                         WHERE datname = current_database() AND wait_event = 'advisory'
                     )"
                )
                .scalar()
                .await?;
                if waits_for_the_token == Some(true) {
                    let make = make_place(&jen, second, "10951", "cash");
                    third.batch(&format!("BEGIN; {make}; COMMIT")).await?;
                    return fourth.commit().await;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            fourth.rollback().await?;
            Err(laravel::Error::msg("the save never waited for the new place"))
        };
        let (answer, made) = tokio::join!(jen.knock(&jen.owner, body), make_both);
        made?;
        let answer = answer.json();
        assert_eq!(answer["answer"], "refused", "{answer}");
        assert_eq!(answer["why"], "Someone else was saving at the same time. Try again.");
        let [shops, places, accounts, locations, receipts] = before;
        assert_eq!(jen.setup().await?, [shops, places + 2, accounts, locations, receipts]);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn an_account_that_is_deactivated_during_a_save_is_not_taken_by_its_name(
    _app: Application,
) -> laravel::Result<()> {
    in_own_database(async |jen, _, mut third| {
        let id = jen.id;
        db::query!("DELETE FROM category_mappings WHERE workspace_id = {id} AND source_key = 'helpers_pay'")
            .delete()
            .await?;
        let body = jen.seen("shop.save", "shop-key-2", shop("Night Food")).await;
        let before = jen.setup().await?;
        third
            .batch("BEGIN; UPDATE accounts SET is_active = FALSE WHERE name = 'Helpers'' Pay'")
            .await?;
        let (answer, deactivated) =
            tokio::join!(jen.knock(&jen.owner, body), finish_once_waited_for(&mut third, 1, ""));
        deactivated?;
        let answer = answer.json();
        assert_eq!(answer["answer"], "refused", "{answer}");
        assert_eq!(answer["why"], "Someone else was saving at the same time. Try again.");
        assert_eq!(jen.setup().await?, before);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_look_does_not_wait_for_a_long_import(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, shop_id, mut third| {
        let ice = jen.ice(shop_id).await?;
        let another = with(ice.clone(), json!({ "what": "Rice" }));
        let saved = jen.cost("rice-key-1", another).await;
        let ten_seconds = std::time::Duration::from_secs(10);
        let hold = format!(
            "BEGIN;
             SELECT id FROM costs WHERE workspace_id = '{0}' FOR UPDATE;
             SELECT id FROM workspaces WHERE id = '{0}' FOR NO KEY UPDATE;
             SELECT id FROM shops WHERE id = '{shop_id}' FOR UPDATE",
            jen.id
        );
        third.batch(&hold).await?;
        let changed = with(shop("Jen's Carinderia"), json!({ "shop": shop_id }));
        for (action, blanks) in [
            ("shop.save", shop("Night Food")),
            ("shop.save", changed),
            ("cost.save", ice),
        ] {
            let look = json!({
                "action": action, "version": 1, "repeat_key": "look-key-1", "save": false, "blanks": blanks,
            });
            let answer = tokio::time::timeout(ten_seconds, jen.knock(&jen.owner, look)).await;
            let answer = answer.expect("a look that does not wait").json();
            assert_eq!(answer["answer"], "ready", "{answer}");
        }
        let look = tokio::time::timeout(ten_seconds, jen.knock(&jen.owner, undo_body(&saved, json!({})))).await;
        let look = look.expect("a look that does not wait").json();
        assert_eq!(look["answer"], "ready", "{look}");
        third.batch("COMMIT").await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_location_code_that_is_taken_during_a_save_refuses_it(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, _, mut third| {
        let body = jen.seen("shop.save", "shop-key-2", shop("Night Food")).await;
        let [shops, places, accounts, locations, receipts] = jen.setup().await?;
        let take = format!(
            "BEGIN; INSERT INTO dimensions (id, workspace_id, dimension_type, code, name)
             VALUES (gen_random_uuid(), '{}', 'location', 'SHOP-2', 'By hand')",
            jen.id
        );
        third.batch(&take).await?;
        let (answer, taken) = tokio::join!(
            jen.knock(&jen.owner, body.clone()),
            finish_once_waited_for(&mut third, 1, "")
        );
        taken?;
        answer.assert_status(200);
        let answer = answer.json();
        assert_eq!(answer["answer"], "refused", "{answer}");
        assert_eq!(answer["why"], "Someone else was saving at the same time. Try again.");
        assert_eq!(jen.setup().await?, [shops, places, accounts, locations + 1, receipts]);
        // The next try takes the code after it.
        assert_eq!(jen.knock(&jen.owner, body).await.json()["answer"], "done");
        Ok(())
    })
    .await
}

/// The body of an Undo by somebody who has looked first.
async fn seen_undo(jen: &Business, receipt: &str) -> serde_json::Value {
    let mut body = undo_body(receipt, json!({}));
    let look = jen.knock(&jen.owner, body.clone()).await.json();
    assert_eq!(look["answer"], "ready", "{look}");
    body["seen_hash"] = look["seen_hash"].clone();
    body["save"] = json!(true);
    body
}

#[laravel::test]
async fn undo_and_a_late_save_at_the_same_moment(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, shop_id, mut third| {
        let blanks = jen.ice(shop_id).await?;
        let late_save = jen.seen("cost.save", "ice-key-1", blanks.clone()).await;
        let ice = jen.cost("ice-key-1", blanks).await;
        let journal = jen.journal().await?;
        let undo = seen_undo(&jen, &ice).await;
        third.batch(HOLD_RECEIPTS).await?;
        // The late save only reads the receipt, so it answers while the Undo is held up before its last step.
        let (undone, late, released) = tokio::join!(
            jen.knock(&jen.owner, undo.clone()),
            jen.knock(&jen.owner, late_save.clone()),
            finish_once_waited_for(&mut third, 1, ""),
        );
        released?;
        assert_eq!(undone.json()["answer"], "done");
        let late = late.json();
        assert!(
            late["answer"] == "already_done" || late["answer"] == "already_taken_back",
            "{late}"
        );
        assert_eq!(jen.balance("60100").await?, Decimal::from(0));
        assert_eq!(jen.balance("10100").await?, Decimal::from(0));
        assert_eq!(jen.rows().await?, [2, 1, 1, 1, 2]);

        let later = jen.knock(&jen.owner, late_save).await.json();
        assert_eq!(later["answer"], "already_taken_back", "{later}");
        assert_eq!(jen.balance("60100").await?, Decimal::from(0));
        jen.assert_undo_kept_the_books(&journal, undo).await
    })
    .await
}

#[laravel::test]
async fn two_undos_at_the_same_moment_post_one_entry(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, shop_id, mut third| {
        let ice = jen.cost("ice-key-1", jen.ice(shop_id).await?).await;
        let journal = jen.journal().await?;
        let accountant = jen.member("accountant").await?;
        let body = seen_undo(&jen, &ice).await;
        third.batch(HOLD_RECEIPTS).await?;
        let (one, other, released) = tokio::join!(
            jen.knock(&jen.owner, body.clone()),
            jen.knock(&accountant, body.clone()),
            finish_once_waited_for(&mut third, 2, ""),
        );
        released?;
        let mut answers = [one, other].map(|answer| answer.json()["answer"].as_str().unwrap().to_string());
        answers.sort();
        assert_eq!(answers, ["already_done", "done"]);
        assert_eq!(jen.rows().await?, [2, 1, 1, 1, 2]);
        assert_eq!(jen.balance("60100").await?, Decimal::from(0));
        jen.assert_undo_kept_the_books(&journal, body).await
    })
    .await
}

#[laravel::test]
async fn an_undo_waits_for_a_newer_change_of_the_cost_and_is_refused(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, shop_id, mut third| {
        let ice = jen.cost("ice-key-1", jen.ice(shop_id).await?).await;
        let counts = jen.counts().await?;
        let body = seen_undo(&jen, &ice).await;
        let change = format!("BEGIN; UPDATE costs SET rev = 2 WHERE workspace_id = '{}'", jen.id);
        third.batch(&change).await?;
        let (answer, changed) = tokio::join!(jen.knock(&jen.owner, body), finish_once_waited_for(&mut third, 1, ""));
        changed?;
        let answer = answer.json();
        assert_eq!(
            answer["why"],
            "Something newer changed this cost. Take that back first."
        );
        assert_eq!(jen.counts().await?, counts);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn an_undo_waits_for_the_closing_of_the_month_and_is_asked(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, shop_id, mut third| {
        let ice = jen.cost("ice-key-1", jen.ice(shop_id).await?).await;
        let counts = jen.counts().await?;
        let body = seen_undo(&jen, &ice).await;
        let close = format!(
            "BEGIN;
             SELECT id FROM workspaces WHERE id = '{id}' FOR UPDATE;
             UPDATE workspaces SET books_closed_through = '2027-01-18' WHERE id = '{id}'",
            id = jen.id
        );
        third.batch(&close).await?;
        let (answer, closed) = tokio::join!(jen.knock(&jen.owner, body), finish_once_waited_for(&mut third, 1, ""));
        closed?;
        let answer = answer.json();
        assert_eq!(answer["question"], "closed_month", "{answer}");
        assert_eq!(jen.counts().await?, counts);
        Ok(())
    })
    .await
}

/// Waits until this many connections wait for a lock.
async fn once_waiting(count: i64) -> laravel::Result<()> {
    for _ in 0..1500 {
        let waiting: Option<i64> = db::query!(
            "SELECT COUNT(*) FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock'"
        )
        .scalar()
        .await?;
        if waiting == Some(count) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    Ok(())
}

/// Two saves in the evening of January 18: the second one starts when the first one has done all but its receipt.
async fn one_after_the_other(
    jen: &Business,
    third: &mut PgConnection,
    first: Value,
    second: Value,
) -> laravel::Result<(Value, Value)> {
    third.batch(HOLD_RECEIPTS).await?;
    let second = async {
        once_waiting(1).await?;
        Ok::<_, laravel::Error>(jen.knock(&jen.owner, second).await.json())
    };
    let (first, second, released) = tokio::join!(
        jen.knock(&jen.owner, first),
        second,
        finish_once_waited_for(third, 2, "")
    );
    released?;
    jen.assert_the_evenings_fit().await?;
    Ok((first.json(), second?))
}

/// The Carinderia with its first numbers, and the body of its evening without the ice.
async fn evening_without_ice(jen: &Business, shop_id: Uuid) -> laravel::Result<Value> {
    let start = jen.start_of_the_carinderia(shop_id).await?;
    jen.done("start.numbers", "start-key-1", start, json!({})).await?;
    let mut evening = jen.evening_of_the_carinderia(shop_id).await?;
    evening["paid_out"].as_array_mut().expect("lines").pop();
    Ok(evening)
}

/// Saves the evening again with what the person sees now, and gives what the shop sold.
async fn close_again(jen: &Business, mut closing: Value, asked: &Value) -> laravel::Result<Decimal> {
    assert_eq!(asked["question"], "look_again", "{asked}");
    closing["seen_hash"] = asked["seen_hash"].clone();
    let saved = jen.knock(&jen.owner, closing).await.json();
    assert_eq!(saved["answer"], "done", "{saved}");
    jen.assert_the_evenings_fit().await?;
    jen.balance("40100").await
}

const DAY_IS_SAVED: &str = "This day is saved. Fix the day to add this cost.";
const DAYS_ARE_SAVED: &str = "Days are saved with these numbers. Take the days back first, last one first.";
const COST_IS_COUNTED: &str = "This cost is counted in a saved day. Fix the day to change it.";

/// A change of the currency holds the places and then takes the row of the business, so nobody may hold that row before
/// the places.
#[laravel::test]
async fn a_new_day_does_not_hold_the_row_of_the_business_before_its_places(_app: Application) -> laravel::Result<()> {
    for action in ["day.close", "cost.save"] {
        in_own_database(async |jen, shop_id, mut third| {
            let evening = evening_without_ice(&jen, shop_id).await?;
            let blanks = if action == "day.close" {
                evening
            } else {
                jen.ice(shop_id).await?
            };
            let body = jen.seen(action, "new-day-key-1", blanks).await;
            // The save makes the row of its day, and then waits here for the row of its shop.
            third
                .batch(&format!(
                    "BEGIN; SELECT id FROM shops WHERE id = '{shop_id}' FOR NO KEY UPDATE"
                ))
                .await?;
            let take_the_business = format!("SELECT id FROM workspaces WHERE id = '{}' FOR UPDATE NOWAIT", jen.id);
            let (answer, taken) = tokio::join!(
                jen.knock(&jen.owner, body),
                finish_once_waited_for(&mut third, 1, &take_the_business),
            );
            taken?;
            assert_eq!(answer.json()["answer"], "done", "{action}");
            Ok(())
        })
        .await?;
    }
    Ok(())
}

#[laravel::test]
async fn ice_and_closing_at_the_same_moment(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, shop_id, mut third| {
        let evening = evening_without_ice(&jen, shop_id).await?;
        let ice = jen.seen("cost.save", "ice-key-1", jen.ice(shop_id).await?).await;
        let closing = jen.seen("day.close", "day-key-1", evening).await;
        let (saved, asked) = one_after_the_other(&jen, &mut third, ice, closing.clone()).await?;
        assert_eq!(saved["answer"], "done", "{saved}");
        // The ice is inside the sum.
        assert_eq!(close_again(&jen, closing, &asked).await?, Decimal::from(-3_850));
        assert_eq!(jen.balance("60100").await?, Decimal::from(90));
        Ok(())
    })
    .await?;
    in_own_database(async |jen, shop_id, mut third| {
        let evening = evening_without_ice(&jen, shop_id).await?;
        let ice = jen.seen("cost.save", "ice-key-1", jen.ice(shop_id).await?).await;
        let closing = jen.seen("day.close", "day-key-1", evening).await;
        let (saved, refused) = one_after_the_other(&jen, &mut third, closing, ice).await?;
        assert_eq!(saved["answer"], "done", "{saved}");
        assert_eq!(
            (&refused["answer"], &refused["why"]),
            (&json!("refused"), &json!(DAY_IS_SAVED))
        );
        assert_eq!(jen.balance("60100").await?, Decimal::from(0));
        Ok(())
    })
    .await
}

#[laravel::test]
async fn two_phones_close_at_the_same_time(_app: Application) -> laravel::Result<()> {
    // The row of the day is there after a cost, and not before.
    for has_row in [false, true] {
        in_own_database(async |jen, shop_id, mut third| {
            let evening = evening_without_ice(&jen, shop_id).await?;
            if has_row {
                let ice = jen.ice(shop_id).await?;
                jen.done("cost.save", "ice-key-1", ice, json!({})).await?;
            }
            let other = with(evening.clone(), json!({ "drawer_now": "3,300" }));
            let one = jen.seen("day.close", "day-key-1", evening).await;
            let other = jen.seen("day.close", "day-key-2", other).await;
            third.batch(HOLD_RECEIPTS).await?;
            let (one, other, released) = tokio::join!(
                jen.knock(&jen.owner, one),
                jen.knock(&jen.owner, other),
                finish_once_waited_for(&mut third, 2, ""),
            );
            released?;
            let mut answers = [one, other].map(|answer| answer.json());
            answers.sort_by_key(|answer| answer["answer"].to_string());
            let [saved, refused] = &answers;
            assert_eq!(
                (&saved["answer"], &refused["answer"]),
                (&json!("done"), &json!("refused"))
            );
            assert_eq!(refused["receipt"]["id"], saved["receipt"]["id"]);
            let id = jen.id;
            let days: Option<i64> =
                db::query!("SELECT COUNT(*) FROM shop_days WHERE workspace_id = {id} AND state = 'saved' AND rev = 1")
                    .scalar()
                    .await?;
            assert_eq!(days, Some(1));
            jen.assert_the_evenings_fit().await
        })
        .await?;
    }
    Ok(())
}

#[laravel::test]
async fn undo_of_a_cost_and_closing_at_the_same_moment(_app: Application) -> laravel::Result<()> {
    for undo_is_first in [true, false] {
        in_own_database(async |jen, shop_id, mut third| {
            let evening = evening_without_ice(&jen, shop_id).await?;
            let ice = jen.ice(shop_id).await?;
            let receipt = jen.done("cost.save", "ice-key-1", ice, json!({})).await?;
            let taken_back = jen
                .seen("undo", &receipt, undo_body(&receipt, json!({}))["blanks"].clone())
                .await;
            let closing = jen.seen("day.close", "day-key-1", evening).await;
            if undo_is_first {
                let (undone, asked) = one_after_the_other(&jen, &mut third, taken_back, closing.clone()).await?;
                assert_eq!(undone["answer"], "done", "{undone}");
                assert_eq!(close_again(&jen, closing, &asked).await?, Decimal::from(-3_760));
            } else {
                let (saved, refused) = one_after_the_other(&jen, &mut third, closing, taken_back).await?;
                assert_eq!(saved["answer"], "done", "{saved}");
                assert_eq!(
                    (&refused["answer"], &refused["why"]),
                    (&json!("refused"), &json!(COST_IS_COUNTED))
                );
                assert_eq!(jen.balance("40100").await?, Decimal::from(-3_850));
            }
            Ok(())
        })
        .await?;
    }
    Ok(())
}

#[laravel::test]
async fn first_numbers_and_closing_at_the_same_moment(_app: Application) -> laravel::Result<()> {
    for change_is_first in [true, false] {
        in_own_database(async |jen, shop_id, mut third| {
            let evening = evening_without_ice(&jen, shop_id).await?;
            let places = jen.places(&[("10100", "2,800")]).await?;
            let start = with(jen.start_of_the_carinderia(shop_id).await?, json!({ "places": places }));
            let change = jen.seen("start.numbers", "start-key-2", start).await;
            let closing = jen.seen("day.close", "day-key-1", evening).await;
            if change_is_first {
                let (changed, asked) = one_after_the_other(&jen, &mut third, change, closing.clone()).await?;
                assert_eq!(changed["answer"], "done", "{changed}");
                // The drawer began with 100 more, so the shop sold 100 less.
                assert_eq!(close_again(&jen, closing, &asked).await?, Decimal::from(-3_660));
            } else {
                let (saved, refused) = one_after_the_other(&jen, &mut third, closing, change).await?;
                assert_eq!(saved["answer"], "done", "{saved}");
                assert_eq!(
                    (&refused["answer"], &refused["why"]),
                    (&json!("refused"), &json!(DAYS_ARE_SAVED))
                );
                assert_eq!(jen.balance("40100").await?, Decimal::from(-3_760));
            }
            Ok(())
        })
        .await?;
    }
    Ok(())
}

/// The body of a fix of January 18, as somebody saw it.
async fn seen_fix(jen: &Business, key: &str, shop_id: Uuid, changes: Value) -> Value {
    let fix = with(json!({ "shop": shop_id, "day": "2027-01-18" }), changes);
    jen.seen("day.fix", key, fix).await
}

#[laravel::test]
async fn two_fixes_at_the_same_moment(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, shop_id, mut third| {
        let evening = evening_without_ice(&jen, shop_id).await?;
        jen.done("day.close", "day-key-1", evening, json!({})).await?;
        let one = seen_fix(&jen, "fix-key-1", shop_id, json!({ "i_took": "400" })).await;
        let other = seen_fix(&jen, "fix-key-2", shop_id, json!({ "drawer_now": "3,370" })).await;
        let (saved, asked) = one_after_the_other(&jen, &mut third, one, other.clone()).await?;
        assert_eq!(saved["answer"], "done", "{saved}");
        // The second one sees the first fix, and both count.
        assert_eq!(close_again(&jen, other, &asked).await?, Decimal::from(-3_960));
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_fix_and_an_undo_at_the_same_moment(_app: Application) -> laravel::Result<()> {
    for undo_is_first in [true, false] {
        in_own_database(async |jen, shop_id, mut third| {
            let evening = evening_without_ice(&jen, shop_id).await?;
            let day = jen.done("day.close", "day-key-1", evening, json!({})).await?;
            let taken_back = jen
                .seen("undo", &day, undo_body(&day, json!({}))["blanks"].clone())
                .await;
            let fix = seen_fix(&jen, "fix-key-1", shop_id, json!({ "i_took": "400" })).await;
            let (first, second, why, sold) = if undo_is_first {
                let why = "This day is not saved yet, so there is nothing to fix.";
                (taken_back, fix, why, 0)
            } else {
                let why = "Something newer changed this day. Take that back first.";
                (fix, taken_back, why, -3_860)
            };
            let (saved, refused) = one_after_the_other(&jen, &mut third, first, second).await?;
            assert_eq!(saved["answer"], "done", "{saved}");
            assert_eq!((&refused["answer"], &refused["why"]), (&json!("refused"), &json!(why)));
            assert_eq!(jen.balance("40100").await?, Decimal::from(sold));
            Ok(())
        })
        .await?;
    }
    Ok(())
}

/// A day with money is no rest day, so the one who is first decides what the other one is told.
#[laravel::test]
async fn a_rest_day_and_a_cost_at_the_same_moment(_app: Application) -> laravel::Result<()> {
    for cost_is_first in [true, false] {
        in_own_database(async |jen, shop_id, mut third| {
            let start = jen.start_of_the_carinderia(shop_id).await?;
            jen.done("start.numbers", "start-key-1", start, json!({})).await?;
            // The box pays it, so that the two share only the row of the day.
            let box_at_home = json!({ "paid_from": jen.place("10110").await? });
            let ice = with(jen.ice(shop_id).await?, box_at_home);
            let ice = jen.seen("cost.save", "ice-key-1", ice).await;
            let monday = json!({ "shop": shop_id, "day": "2027-01-18", "how_often": "once" });
            let rest = jen.seen("day.rest", "rest-key-1", monday).await;
            if cost_is_first {
                let (saved, refused) = one_after_the_other(&jen, &mut third, ice, rest).await?;
                assert_eq!(saved["answer"], "done", "{saved}");
                let why = "Ice 90 is saved for 2027-01-18, so it is not a rest day.";
                assert_eq!((&refused["answer"], &refused["why"]), (&json!("refused"), &json!(why)));
            } else {
                // The cost comes second and makes it an open day again.
                let (rested, saved) = one_after_the_other(&jen, &mut third, rest, ice).await?;
                assert_eq!((&rested["answer"], &saved["answer"]), (&json!("done"), &json!("done")));
            }
            let state: Option<String> = db::query!("SELECT state FROM shop_days WHERE shop_id = {shop_id}")
                .scalar()
                .await?;
            assert_eq!(state.as_deref(), Some("open"), "{cost_is_first}");
            assert_eq!(jen.balance("60100").await?, Decimal::from(90));
            Ok(())
        })
        .await?;
    }
    Ok(())
}

/// A reader is held after the row of the day and before its receipt. The change is saved in between.
#[laravel::test]
async fn a_day_that_changes_while_it_is_read_is_shown_in_one_version(_app: Application) -> laravel::Result<()> {
    for is_undo in [false, true] {
        in_own_database(async |jen, shop_id, mut third| {
            let evening = evening_without_ice(&jen, shop_id).await?;
            let day = jen.done("day.close", "day-key-1", evening, json!({})).await?;
            let change = if is_undo {
                jen.seen("undo", &day, undo_body(&day, json!({}))["blanks"].clone())
                    .await
            } else {
                let changes = json!({ "drawer_now": "3,370", "wallet_in": jen.places(&[("10120", "800")]).await? });
                seen_fix(&jen, "fix-key-1", shop_id, changes).await
            };
            let show = async || {
                let body = json!({
                    "action": "day.show", "version": 1, "repeat_key": "show-key-1", "save": false,
                    "blanks": { "shop": shop_id, "day": "2027-01-18" },
                });
                jen.knock(&jen.owner, body).await.json()
            };
            let before = show().await;
            third.batch(HOLD_RECEIPTS).await?;
            // It waits behind the change, and the reader waits behind it.
            let barrier = async {
                once_waiting(1).await?;
                let mut fourth = db::begin().await?;
                fourth
                    .scope(async |_| {
                        db::query!("LOCK TABLE action_receipts IN ACCESS EXCLUSIVE MODE")
                            .statement()
                            .await
                    })
                    .await?;
                fourth.commit().await
            };
            let reader = async {
                once_waiting(2).await?;
                Ok::<_, laravel::Error>(show().await)
            };
            let (changed, freed, shown, released) = tokio::join!(
                jen.knock(&jen.owner, change),
                barrier,
                reader,
                finish_once_waited_for(&mut third, 3, "")
            );
            released?;
            freed?;
            assert_eq!(changed.json()["answer"], "done");
            let (shown, after) = (shown?, show().await);
            assert_ne!(before, after);
            assert!(shown == before || shown == after, "{shown}\n{before}\n{after}");
            assert_eq!(after["state"], if is_undo { "open" } else { "saved" });
            Ok(())
        })
        .await?;
    }
    Ok(())
}

/// The second of two people who answer a question at the same moment is told that it is answered.
#[laravel::test]
async fn two_people_answer_a_question_at_the_same_moment(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, shop_id, mut third| {
        jen.done("cost.save", "ice-key-1", jen.ice(shop_id).await?, json!({}))
            .await?;
        let to_food = jen.answer_to("cost.word:ice", "50100", "always").await?;
        let to_rent = jen.answer_to("cost.word:ice", "60200", "always").await?;
        let one = jen.seen("question.answer", "answer-key-1", to_food).await;
        let other = jen.seen("question.answer", "answer-key-2", to_rent).await;
        let (saved, refused) = one_after_the_other(&jen, &mut third, one, other).await?;
        assert_eq!(saved["answer"], "done", "{saved}");
        let why = json!("This question is answered already.");
        assert_eq!((&refused["answer"], &refused["why"]), (&json!("refused"), &why));
        jen.assert_the_questions_fit().await?;

        let id = jen.id;
        let learned: Option<i64> = db::query!("SELECT COUNT(*) FROM learned_answers WHERE workspace_id = {id}")
            .scalar()
            .await?;
        assert_eq!(learned, Some(1));
        Ok(())
    })
    .await
}

/// Two saves with the same unknown word leave one question, and one that is saved during the answer leaves none.
#[laravel::test]
async fn a_word_is_asked_once_by_two_saves_and_not_during_its_answer(_app: Application) -> laravel::Result<()> {
    in_own_database(async |jen, shop_id, mut third| {
        let ice = async |amount: &str| -> laravel::Result<Value> {
            Ok(with(jen.ice(shop_id).await?, json!({ "amount": amount })))
        };
        let one = jen.seen("cost.save", "ice-key-1", ice("90").await?).await;
        let other = jen.seen("cost.save", "ice-key-2", ice("91").await?).await;
        let (one, other) = one_after_the_other(&jen, &mut third, one, other).await?;
        assert_eq!((&one["answer"], &other["answer"]), (&json!("done"), &json!("done")));
        let question = |state: &str| vec![("cost.word:ice".to_string(), state.to_string())];
        assert_eq!(jen.questions().await?, question("open"));

        let always = jen.answer_to("cost.word:ice", "50100", "always").await?;
        let always = jen.seen("question.answer", "answer-key-1", always).await;
        let cost = jen.seen("cost.save", "ice-key-3", ice("92").await?).await;
        let (answered, saved) = one_after_the_other(&jen, &mut third, always, cost).await?;
        assert_eq!(
            (&answered["answer"], &saved["answer"]),
            (&json!("done"), &json!("done"))
        );
        assert_eq!(jen.questions().await?, question("done"));
        jen.assert_the_questions_fit().await?;
        Ok(())
    })
    .await
}
