//! The proof of each save, and its bridge to the journal.

use app::accounting::{CoaPreset, apply_coa_preset};
use app::models::{User, WorkspaceRole};
use app::tenancy::with_workspace_context;
use door_entry::post_door_entry;
use laravel::db;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;

#[path = "support/door_entry.rs"]
mod door_entry;

struct Business {
    id: Uuid,
    owner: i64,
}

impl Business {
    async fn open(slug: &str) -> laravel::Result<Self> {
        let owner = User::factory().create().await?.id as i64;
        let id = str::uuid();
        db::query!(
            "INSERT INTO workspaces (id, name, slug, functional_currency, timezone, created_by)
             VALUES ({id}, {slug}, {slug}, 'PHP', 'Asia/Manila', {owner})"
        )
        .insert()
        .await?;
        Ok(Self { id, owner })
    }

    async fn run<T>(&self, work: impl AsyncFnOnce(Uuid, i64) -> laravel::Result<T>) -> laravel::Result<T> {
        let (id, owner) = (self.id, self.owner);
        with_workspace_context(id, Some(owner), WorkspaceRole::Owner, async move |_| {
            work(id, owner).await
        })
        .await
    }

    /// Writes a receipt with the app login, as the proof of `action`.
    async fn receipt(&self, action: &str, key: &str, undoes: Option<Uuid>) -> laravel::Result<Uuid> {
        self.run(async |id, owner| {
            let (receipt, hash) = (str::uuid(), "a".repeat(64));
            db::query!(
                "INSERT INTO action_receipts (
                     id, workspace_id, action, action_version, effect, repeat_key, request_hash, blanks, actor_id,
                     undoes_receipt_id
                 )
                 VALUES ({receipt}, {id}, {action}, 1, 'book', {key}, {hash}, '{{}}', {owner}, {undoes})"
            )
            .insert()
            .await?;
            Ok(receipt)
        })
        .await
    }

    async fn count(&self, table: &str) -> laravel::Result<Option<i64>> {
        self.run(async |_, _| {
            db::default_connection()?
                .query(db::AssertSqlSafe(format!("SELECT COUNT(*) FROM {table}")))
                .scalar()
                .await
        })
        .await
    }

    async fn assert_only_adds_to(&self, table: &str) -> laravel::Result<()> {
        for statement in [
            format!("UPDATE {table} SET created_at = now()"),
            format!("DELETE FROM {table}"),
        ] {
            let refused = self
                .run(async |_, _| {
                    db::default_connection()?
                        .query(db::AssertSqlSafe(statement.clone()))
                        .statement()
                        .await?;
                    Ok(())
                })
                .await
                .expect_err(&statement);
            assert!(format!("{refused:?}").contains("permission denied"), "{refused:?}");
        }
        assert_eq!(self.count(table).await?, Some(1));
        Ok(())
    }
}

#[laravel::test]
async fn the_app_login_can_not_change_or_delete_a_receipt(_app: Application) -> laravel::Result<()> {
    let carinderia = Business::open("carinderia").await?;
    carinderia.receipt("cost.save", "ice-on-monday", None).await?;
    carinderia.assert_only_adds_to("action_receipts").await
}

#[laravel::test]
async fn the_app_login_can_not_change_or_delete_a_bridge_row(_app: Application) -> laravel::Result<()> {
    let carinderia = Business::open("carinderia").await?;
    let receipt = carinderia.receipt("cost.save", "ice-on-monday", None).await?;
    carinderia
        .run(async |id, owner| {
            apply_coa_preset(id, "PHP", CoaPreset::PhilippinesSmb).await?;
            let ice = [("60100", None, "90", "0"), ("10100", None, "0", "90")];
            let entry = post_door_entry(id, owner, "2027-01-18".parse()?, None, None, &ice).await?;
            let (source, record) = (str::uuid(), str::uuid());
            db::query!(
                "INSERT INTO entry_sources (
                     id, workspace_id, journal_id, receipt_id, record_type, record_id, version, part
                 )
                 VALUES ({source}, {id}, {entry}, {receipt}, 'cost', {record}, 1, 'cost')"
            )
            .insert()
            .await?;
            Ok(())
        })
        .await?;
    carinderia.assert_only_adds_to("entry_sources").await
}

#[laravel::test]
async fn a_version_of_a_part_has_one_new_entry(_app: Application) -> laravel::Result<()> {
    let carinderia = Business::open("carinderia").await?;
    let receipt = carinderia.receipt("cost.save", "ice-on-monday", None).await?;
    carinderia
        .run(async |id, _| {
            apply_coa_preset(id, "PHP", CoaPreset::PhilippinesSmb).await?;
            Ok(())
        })
        .await?;
    let record = str::uuid();
    let bridge = async |takes_back: bool| {
        carinderia
            .run(async |id, owner| {
                let ice = [("60100", None, "90", "0"), ("10100", None, "0", "90")];
                let entry = post_door_entry(id, owner, "2027-01-18".parse()?, None, None, &ice).await?;
                let source = str::uuid();
                db::query!(
                    "INSERT INTO entry_sources (
                         id, workspace_id, journal_id, receipt_id, record_type, record_id, version, part, takes_back
                     )
                     VALUES ({source}, {id}, {entry}, {receipt}, 'cost', {record}, 2, 'cost', {takes_back})"
                )
                .insert()
                .await?;
                Ok(())
            })
            .await
    };
    for takes_back in [true, true, false] {
        bridge(takes_back).await?;
    }
    let second = bridge(false).await.expect_err("the version has its new entry");
    assert!(db::is_unique_violation(&second), "{second:?}");
    assert_eq!(carinderia.count("entry_sources").await?, Some(3));
    Ok(())
}

#[laravel::test]
async fn one_key_gives_one_receipt(_app: Application) -> laravel::Result<()> {
    let carinderia = Business::open("carinderia").await?;
    carinderia.receipt("cost.save", "ice-on-monday", None).await?;
    let again = carinderia
        .receipt("cost.save", "ice-on-monday", None)
        .await
        .expect_err("the key has a receipt");
    assert!(db::is_unique_violation(&again), "{again:?}");

    carinderia.receipt("shop.save", "ice-on-monday", None).await?;
    Business::open("carwash")
        .await?
        .receipt("cost.save", "ice-on-monday", None)
        .await?;
    assert_eq!(carinderia.count("action_receipts").await?, Some(2));
    Ok(())
}

#[laravel::test]
async fn one_receipt_is_taken_back_once(_app: Application) -> laravel::Result<()> {
    let carinderia = Business::open("carinderia").await?;
    let ice = carinderia.receipt("cost.save", "ice-on-monday", None).await?;
    carinderia.receipt("undo", "undo-the-ice", Some(ice)).await?;
    let again = carinderia
        .receipt("undo", "undo-the-ice-again", Some(ice))
        .await
        .expect_err("it is taken back already");
    assert!(db::is_unique_violation(&again), "{again:?}");

    // Only an undo names what it takes back, and it always does.
    for (action, undoes) in [("undo", None), ("cost.save", Some(ice))] {
        let refused = carinderia
            .receipt(action, "another-key", undoes)
            .await
            .expect_err(action);
        assert!(db::is_check_violation(&refused), "{refused:?}");
    }
    assert_eq!(carinderia.count("action_receipts").await?, Some(2));
    Ok(())
}

#[laravel::test]
async fn another_business_sees_nothing(_app: Application) -> laravel::Result<()> {
    let (carinderia, carwash) = (Business::open("carinderia").await?, Business::open("carwash").await?);
    let ice = carinderia.receipt("cost.save", "ice-on-monday", None).await?;
    assert_eq!(carinderia.count("action_receipts").await?, Some(1));
    assert_eq!(carwash.count("action_receipts").await?, Some(0));

    let refused = carwash
        .receipt("undo", "undo-the-ice", Some(ice))
        .await
        .expect_err("the receipt belongs to another business");
    assert!(db::is_foreign_key_violation(&refused), "{refused:?}");
    Ok(())
}
