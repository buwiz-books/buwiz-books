//! What the database itself refuses, whoever writes.

use app::models::{User, WorkspaceRole};
use app::tenancy::with_workspace_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::str::{self, Uuid};
use laravel::testing::{MakesConsoleRequests, MakesHttpRequests};
use serde_json::json;

#[path = "support/external_database.rs"]
mod external_database;
use external_database::raw_postgres::{PgConnection, query_scalar};

struct Books {
    id: Uuid,
    owner: i64,
    draft: Uuid,
    posted: Uuid,
    void: Uuid,
}

async fn account(workspace_id: Uuid, account_type: &str) -> laravel::Result<Uuid> {
    Ok(db::query!(
        "SELECT id FROM accounts WHERE workspace_id = {workspace_id} AND account_type = {account_type}
         ORDER BY account_number LIMIT 1"
    )
    .scalar()
    .await?
    .expect("an account of the preset"))
}

impl Books {
    /// A business with a draft, a posted and a void entry of two lines each.
    async fn open(app: &Application, slug: &str) -> laravel::Result<Self> {
        let owner = User::factory().create().await?;
        let created = app
            .post("/workspaces")
            .acting_as(&owner)
            .json(json!({ "name": slug, "slug": slug, "functional_currency": "PHP", "coa_preset": "philippines_smb" }))
            .await;
        created.assert_status(201);
        let id: Uuid = created.json()["workspace"]["id"].as_str().unwrap().parse().unwrap();
        let (cash, sales) = (account(id, "asset").await?, account(id, "revenue").await?);
        let mut entries = Vec::new();
        for post in [false, true, true] {
            let saved = app
                .post(format!("/w/{slug}/transactions"))
                .acting_as(&owner)
                .json(json!({
                    "entry_date": "2026-11-10",
                    "transaction_type": "journal",
                    "description": "Counter sale",
                    "post": post,
                    "lines": [
                        { "account_id": cash, "debit": "800.00", "credit": "0" },
                        { "account_id": sales, "debit": "0", "credit": "800.00" },
                    ],
                }))
                .await;
            saved.assert_status(201);
            entries.push(
                saved.json()["transaction"]["header"]["id"]
                    .as_str()
                    .unwrap()
                    .parse()
                    .unwrap(),
            );
        }
        let [draft, posted, void] = entries[..] else {
            unreachable!()
        };
        app.post(format!("/w/{slug}/transactions/{void}/void"))
            .acting_as(&owner)
            .json(json!({}))
            .await
            .assert_status(200);
        Ok(Self {
            id,
            owner: owner.id as i64,
            draft,
            posted,
            void,
        })
    }

    /// Runs one statement the way the app does.
    async fn run(&self, statement: String) -> laravel::Result<()> {
        with_workspace_context(self.id, Some(self.owner), WorkspaceRole::Owner, async move |_| {
            db::default_connection()?
                .query(db::AssertSqlSafe(statement))
                .statement()
                .await?;
            Ok(())
        })
        .await
    }
}

#[laravel::test]
async fn a_line_names_only_records_of_its_own_business(app: Application) -> laravel::Result<()> {
    let ours = Books::open(&app, "ours").await?;
    let theirs = Books::open(&app, "theirs").await?;
    let add = async |books: &Books| {
        let id = books.id;
        let (party, tax_code, dimension) = (str::uuid(), str::uuid(), str::uuid());
        db::query!("INSERT INTO parties (id, workspace_id, name, party_type) VALUES ({party}, {id}, 'Ana', 'vendor')")
            .insert()
            .await?;
        db::query!(
            "INSERT INTO dimensions (id, workspace_id, dimension_type, code, name)
                 VALUES ({dimension}, {id}, 'location', 'SHOP', 'Shop')"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO tax_codes (id, workspace_id, code, name, tax_type, rate)
                 VALUES ({tax_code}, {id}, 'T-GUARD', 'Guard', 'vat', 12)"
        )
        .insert()
        .await?;
        Ok::<_, laravel::Error>([
            ("journal_header_id", books.draft),
            ("account_id", account(id, "expense").await?),
            ("party_id", party),
            ("tax_code_id", tax_code),
            ("dimension_id", dimension),
            ("location_dimension_id", dimension),
        ])
    };
    let (own, foreign) = (add(&ours).await?, add(&theirs).await?);
    for (column, id) in foreign {
        let refused = ours
            .run(format!(
                "UPDATE journal_lines SET {column} = '{id}', line_number = line_number + 10 WHERE journal_header_id = '{}'",
                ours.draft
            ))
            .await
            .expect_err(column);
        assert!(db::is_foreign_key_violation(&refused), "{column}: {refused:?}");
    }
    for (column, id) in own {
        ours.run(format!(
            "UPDATE journal_lines SET {column} = '{id}', line_number = line_number + 10 WHERE journal_header_id = '{}'",
            ours.draft
        ))
        .await?;
    }

    // A record that goes away leaves its lines, and they stay with their business.
    for table in ["parties", "tax_codes", "dimensions"] {
        let ids = own.map(|(_, id)| format!("'{id}'")).join(", ");
        ours.run(format!("DELETE FROM {table} WHERE id IN ({ids})")).await?;
    }
    let (id, draft) = (ours.id, ours.draft);
    let left: Option<i64> = db::query!(
        "SELECT COUNT(*) FROM journal_lines
         WHERE workspace_id = {id} AND journal_header_id = {draft}
           AND party_id IS NULL AND tax_code_id IS NULL AND dimension_id IS NULL AND location_dimension_id IS NULL"
    )
    .scalar()
    .await?;
    assert_eq!(left, Some(2));
    Ok(())
}

#[laravel::test]
async fn a_line_never_leaves_or_enters_a_posted_or_void_entry(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "moves").await?;
    for (from, to) in [
        (books.posted, books.draft),
        (books.void, books.draft),
        (books.draft, books.posted),
        (books.draft, books.void),
        (books.posted, books.void),
    ] {
        let refused = books
            .run(format!(
                "UPDATE journal_lines SET journal_header_id = '{to}', line_number = line_number + 10
                 WHERE journal_header_id = '{from}' AND line_number = 1"
            ))
            .await
            .expect_err("a line stays in its entry");
        assert!(db::is_check_violation(&refused), "{refused:?}");
    }

    // Without the check on the line itself, the balance of the entry that loses it still counts.
    db::query!("ALTER TABLE journal_lines DISABLE TRIGGER trg_journal_lines_immutability")
        .statement()
        .await?;
    let refused = books
        .run(format!(
            "UPDATE journal_lines SET journal_header_id = '{}', line_number = 11
             WHERE journal_header_id = '{}' AND line_number = 1",
            books.draft, books.posted
        ))
        .await
        .expect_err("the posted entry has one line left");
    assert!(format!("{refused:?}").contains("at least two lines"), "{refused:?}");
    Ok(())
}

#[laravel::test]
async fn the_app_cannot_change_or_delete_a_receipt_of_the_assistant(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "receipts").await?;
    for table in ["assistant_write_receipts", "assistant_reconciliation_receipts"] {
        for statement in [
            format!("UPDATE {table} SET status = status"),
            format!("DELETE FROM {table}"),
        ] {
            let refused = books.run(statement).await.unwrap_err();
            assert!(format!("{refused:?}").contains("permission denied"), "{refused:?}");
        }
    }
    Ok(())
}

#[laravel::test]
async fn the_migration_stops_at_a_line_that_names_another_business(_app: Application) -> laravel::Result<()> {
    let (app, database) = external_database::migrated_app("ledger_guards").await?;
    let url = external_database::database_url(&database)?;
    let external = app.clone();
    let outcome = external
        .scope(async move || {
            let ours = Books::open(&app, "ours").await?;
            let theirs = Books::open(&app, "theirs").await?;
            let foreign = account(theirs.id, "asset").await?;
            let mut connection = PgConnection::connect(&url).await?;
            connection
                .batch(&format!(
                    "DELETE FROM migrations WHERE migration LIKE '%keep_journal_lines_inside_their_business';
                     SET session_replication_role = replica;
                     UPDATE journal_lines SET account_id = '{foreign}'
                     WHERE journal_header_id = '{}' AND line_number = 1",
                    ours.draft
                ))
                .await?;

            let stopped = app.command("migrate").await;
            stopped.assert_failed();
            let kept: i64 = query_scalar(format!(
                "SELECT COUNT(*) FROM journal_lines WHERE account_id = '{foreign}' AND workspace_id = '{}'",
                ours.id
            ))
            .fetch_one(&mut connection)
            .await?;
            assert_eq!(kept, 1, "the line is not changed");
            assert!(
                stopped.error_output().contains(
                    "1 journal lines name an entry, account, party, tax code or dimension of another business"
                ),
                "{}",
                stopped.error_output()
            );

            connection
                .batch(&format!(
                    "DELETE FROM journal_lines WHERE account_id = '{foreign}' AND workspace_id = '{}'",
                    ours.id
                ))
                .await?;
            app.command("migrate").await.assert_successful();
            Ok(())
        })
        .await;
    external_database::drop_database(database).await?;
    outcome
}
