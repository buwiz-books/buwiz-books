//! A copy of the database comes back with the same totals. These tests run the scripts of `deploy/`.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::FromStr;

use app::accounting::{
    CoaPreset, CreateJournalInput, JournalLineInput, JournalService, TransactionKind, apply_coa_preset,
};
use app::models::{User, WorkspaceRole};
use app::tenancy::{with_admin_context, with_workspace_context};
use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::time::civil::Date;
use tokio_postgres::config::Host;

#[path = "support/external_database.rs"]
mod external_database;
use external_database::{admin_execute, database_url, migrated_app, raw_postgres as raw};

/// Account, debit and credit of each line, for the first four entries of the evening.
type Evening = [&'static [(&'static str, i64, i64)]; 4];

const CARINDERIA: Evening = [
    &[
        ("10100", 2810, 0),
        ("10200", 780, 0),
        ("11000", 260, 0),
        ("40100", 0, 3850),
    ],
    &[
        ("50100", 1500, 0),
        ("60200", 500, 0),
        ("60100", 90, 0),
        ("10100", 0, 2090),
    ],
    &[("30200", 300, 0), ("10100", 0, 300)],
    &[("10100", 150, 0), ("11000", 0, 150)],
];

const CARWASH: Evening = [
    &[
        ("10100", 3050, 0),
        ("10200", 950, 0),
        ("11000", 200, 0),
        ("40100", 0, 4200),
    ],
    &[("60200", 1200, 0), ("60100", 250, 0), ("10100", 0, 1450)],
    &[("30200", 500, 0), ("10100", 0, 500)],
    &[("10100", 150, 0), ("11000", 0, 150)],
];

/// A command that reaches the test server, also when it names only a database.
fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let server = tokio_postgres::Config::from_str(&database_url("postgres").unwrap()).unwrap();
    let mut command = Command::new(program);
    match server.get_hosts().first() {
        Some(Host::Tcp(host)) => command.env("PGHOST", host),
        Some(Host::Unix(folder)) => command.env("PGHOST", folder),
        None => &mut command,
    };
    if let Some(port) = server.get_ports().first() {
        command.env("PGPORT", port.to_string());
    }
    if let Some(user) = server.get_user() {
        command.env("PGUSER", user);
    }
    if let Some(password) = server.get_password() {
        command.env("PGPASSWORD", String::from_utf8_lossy(password).as_ref());
    }
    command
}

fn run(command: &mut Command) -> (bool, String) {
    let output = command.output().unwrap();
    let text = [output.stdout, output.stderr].concat();
    (output.status.success(), String::from_utf8_lossy(&text).into_owned())
}

/// A database that is removed when the test ends, also when it fails.
struct Database(String);

impl Drop for Database {
    fn drop(&mut self) {
        let sql = format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", self.0);
        run(command("psql").args(["-Xq", "-d", "postgres", "-c", &sql]));
    }
}

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("books_backup_{}", str::uuid().simple()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn totals(&self) -> String {
        fs::read_to_string(self.0.join("totals.txt")).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn script(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("deploy").join(path)
}

fn copy(database: &Database) -> Folder {
    let folder = Folder::new();
    let (copied, text) = run(command(script("bin/books-copy")).arg(&database.0).arg(&folder.0));
    assert!(copied, "{text}");
    folder
}

/// A copy of the database as it is now, with the totals of an earlier copy.
fn copy_with_totals_of(earlier: &Folder, database: &Database) -> Folder {
    let folder = copy(database);
    fs::copy(earlier.0.join("totals.txt"), folder.0.join("totals.txt")).unwrap();
    folder
}

fn restore_check(folder: &Folder) -> (bool, String) {
    run(command(script("restore-check.sh")).arg(&folder.0))
}

fn posted_line(business: Uuid, entries: usize, amount: &str) -> String {
    format!("posted {business}|{entries}|debit {amount}.00000000|credit {amount}.00000000")
}

async fn post_evening(owner: i64, name: &str, evening: Evening) -> laravel::Result<Uuid> {
    let (business, member) = (str::uuid(), str::uuid());
    let slug = name.to_lowercase();
    let name = name.to_string();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO workspaces (id, name, slug, functional_currency, timezone, created_by)
             VALUES ({business}, {name}, {slug}, 'PHP', 'Asia/Manila', {owner})"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({member}, {business}, {owner}, 'owner')"
        )
        .insert()
        .await?;
        apply_coa_preset(business, "PHP", CoaPreset::PhilippinesSmb).await?;
        Ok(())
    })
    .await?;

    with_workspace_context(business, Some(owner), WorkspaceRole::Owner, async move |_| {
        for entry in evening {
            let mut lines = Vec::new();
            for &(number, debit, credit) in entry {
                let account_id = db::query!("SELECT id FROM accounts WHERE account_number = {number}")
                    .scalar()
                    .await?
                    .ok_or_else(|| laravel::Error::msg(format!("account {number} missing")))?;
                lines.push(JournalLineInput {
                    account_id,
                    description: None,
                    debit: Decimal::from(debit),
                    credit: Decimal::from(credit),
                    party_id: None,
                    tax_code_id: None,
                    dimension_id: None,
                });
            }
            let input = CreateJournalInput {
                entry_date: Date::constant(2027, 1, 18),
                transaction_type: TransactionKind::Journal,
                description: "Close the day".into(),
                reference: None,
                currency_code: "PHP".into(),
                exchange_rate: None,
                party_id: None,
                idempotency_key: None,
                lines,
            };
            JournalService::create_journal(business, "PHP", owner, input, true).await?;
        }
        Ok(())
    })
    .await?;
    Ok(business)
}

struct Books {
    database: Database,
    carinderia: Uuid,
    carwash: Uuid,
}

/// A database with the four entries of the Carinderia and the four of the Carwash.
async fn books() -> laravel::Result<Books> {
    let (app, database) = migrated_app("backup_restore").await?;
    let database = Database(database);
    let (carinderia, carwash) = app
        .scope(async || {
            let owner = i64::try_from(User::factory().create().await?.id).unwrap();
            Ok::<_, laravel::Error>((
                post_evening(owner, "Carinderia", CARINDERIA).await?,
                post_evening(owner, "Carwash", CARWASH).await?,
            ))
        })
        .await?;
    Ok(Books {
        database,
        carinderia,
        carwash,
    })
}

async fn change(database: &Database, sql: &str) -> laravel::Result<()> {
    let mut connection = raw::PgConnection::connect(&database_url(&database.0)?).await?;
    Ok(connection.batch(sql).await?)
}

#[laravel::test]
async fn a_copy_comes_back_with_the_same_totals() -> laravel::Result<()> {
    let books = books().await?;
    let folder = copy(&books.database);

    let totals = folder.totals();
    assert!(totals.contains(&posted_line(books.carinderia, 4, "6390")), "{totals}");
    assert!(totals.contains(&posted_line(books.carwash, 4, "6300")), "{totals}");
    assert!(totals.contains("rows public.journal_headers|8\n"), "{totals}");
    assert!(
        totals.contains("papers public.statement_extractions.file_data|0|0 bytes\n"),
        "{totals}"
    );
    assert!(!totals.contains("Carinderia"), "the totals name a business");

    assert_eq!(restore_check(&folder), (true, "Same\n".into()));
    Ok(())
}

#[laravel::test]
async fn a_lost_entry_is_noticed() -> laravel::Result<()> {
    let books = books().await?;
    let before = copy(&books.database);
    // Without its triggers, the database lets a posted entry go...
    change(
        &books.database,
        &format!(
            "BEGIN;
             SET LOCAL session_replication_role = replica;
             CREATE TEMP TABLE lost ON COMMIT DROP AS SELECT journal_header_id AS id FROM journal_lines
                 WHERE workspace_id = '{}' AND debit = 300;
             DELETE FROM journal_lines WHERE journal_header_id IN (SELECT id FROM lost);
             DELETE FROM journal_headers WHERE id IN (SELECT id FROM lost);
             COMMIT",
            books.carinderia
        ),
    )
    .await?;

    let (same, text) = restore_check(&copy_with_totals_of(&before, &books.database));
    assert!(!same, "{text}");
    assert!(
        text.contains(&format!("< {}", posted_line(books.carinderia, 4, "6390"))),
        "{text}"
    );
    assert!(
        text.contains(&format!("> {}", posted_line(books.carinderia, 3, "6090"))),
        "{text}"
    );
    assert!(!text.contains(&books.carwash.to_string()), "{text}");
    Ok(())
}

#[laravel::test]
async fn the_copy_and_the_totals_are_from_the_same_moment() -> laravel::Result<()> {
    let books = books().await?;
    let url = database_url(&books.database.0)?;
    // This pg_dump saves a person just before and just after the real one runs...
    let tools = Folder::new();
    let pg_dump = tools.0.join("pg_dump");
    fs::write(
        &pg_dump,
        format!(
            "#!/usr/bin/env bash
set -euo pipefail
PATH=${{PATH#*:}}
sign_up() {{ psql -Xq -v ON_ERROR_STOP=1 -d '{url}' -c \"INSERT INTO users (name, email, password) VALUES ('Late', '$1@example.com', 'x')\"; }}
sign_up before
pg_dump \"$@\"
sign_up after
"
        ),
    )?;
    fs::set_permissions(&pg_dump, fs::Permissions::from_mode(0o755))?;

    let folder = Folder::new();
    let path = format!("{}:{}", tools.0.display(), std::env::var("PATH").unwrap());
    let (copied, text) = run(command(script("bin/books-copy"))
        .env("PATH", path)
        .arg(&books.database.0)
        .arg(&folder.0));
    assert!(copied, "{text}");

    let mut connection = raw::PgConnection::connect(&url).await?;
    let people: i64 = raw::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&mut connection)
        .await?;
    assert_eq!(people, 3);
    assert!(folder.totals().contains("rows public.users|1\n"), "{}", folder.totals());
    assert_eq!(restore_check(&folder), (true, "Same\n".into()));
    Ok(())
}

#[laravel::test]
async fn the_row_rules_come_back_too() -> laravel::Result<()> {
    let books = books().await?;
    let folder = copy(&books.database);

    let restored = Database(format!("backup_restored_{}", str::uuid().simple()));
    admin_execute(format!("CREATE DATABASE {}", restored.0)).await?;
    let (came_back, text) = run(command("pg_restore")
        .args(["--exit-on-error", "--dbname", &restored.0])
        .arg(folder.0.join("database.dump")));
    assert!(came_back, "{text}");

    let mut connection = raw::PgConnection::connect(&database_url(&restored.0)?).await?;
    connection
        .batch(&format!(
            "SET ROLE app_runtime; SET app.current_workspace_id = '{}'",
            books.carinderia
        ))
        .await?;
    for (business, entries) in [(books.carinderia, 4_i64), (books.carwash, 0)] {
        let seen: i64 = raw::query_scalar("SELECT count(*) FROM journal_headers WHERE workspace_id = $1")
            .bind(business)
            .fetch_one(&mut connection)
            .await?;
        assert_eq!(seen, entries);
    }

    change(
        &books.database,
        "DROP POLICY tenant_isolation_journal_headers ON journal_headers",
    )
    .await?;
    let (same, text) = restore_check(&copy_with_totals_of(&folder, &books.database));
    assert!(!same, "{text}");
    assert!(
        text.contains("< row rule public.journal_headers.tenant_isolation_journal_headers"),
        "{text}"
    );
    Ok(())
}

#[laravel::test]
async fn a_login_that_sees_only_a_part_makes_no_copy() -> laravel::Result<()> {
    let books = books().await?;
    let login = format!("backup_part_{}", str::uuid().simple());
    admin_execute(format!(
        "CREATE ROLE {login} LOGIN PASSWORD 'local-test' NOSUPERUSER NOBYPASSRLS;
         GRANT pg_read_all_data, app_runtime TO {login}"
    ))
    .await?;

    let folder = Folder::new();
    let (copied, text) = run(command(script("bin/books-copy"))
        .envs([("PGUSER", login.as_str()), ("PGPASSWORD", "local-test")])
        .arg(&books.database.0)
        .arg(&folder.0));
    admin_execute(format!("DROP ROLE {login}")).await?;

    assert!(!copied, "{text}");
    assert!(text.contains("row-level security"), "{text}");
    assert_eq!(fs::read_dir(&folder.0)?.count(), 0, "a part of a copy was kept");
    Ok(())
}
