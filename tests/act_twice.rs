//! Two people at the door at the same moment, each on a connection of their own.

use external_database::finish_once_waited_for;
use external_database::raw_postgres::PgConnection;
use laravel::db;
use laravel::foundation::Application;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::testing::MakesHttpRequests;
use serde_json::json;
use shop::{Business, NOTHING, ONE_COST, shop, with};

#[path = "support/external_database.rs"]
mod external_database;
#[path = "support/shop.rs"]
mod shop;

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
