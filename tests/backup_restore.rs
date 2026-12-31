//! A copy of the database comes back with the same totals. These tests run the scripts of `deploy/`.
#![cfg(unix)]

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

/// An executable that takes the place of `name` for the commands that get this folder first on their PATH.
fn stand_in(folder: &Folder, name: &str, script: &str) -> laravel::Result<()> {
    let path = folder.0.join(name);
    fs::write(&path, format!("#!/usr/bin/env bash\nset -euo pipefail\n{script}"))?;
    Ok(fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?)
}

fn path_with(folders: &[&Path]) -> std::ffi::OsString {
    let path = std::env::var_os("PATH").unwrap();
    let folders = folders.iter().map(|folder| folder.to_path_buf());
    std::env::join_paths(folders.chain(std::env::split_paths(&path))).unwrap()
}

/// The scripts as they are on a server, with another totals.sql.
fn installed_with(totals: &str) -> laravel::Result<Folder> {
    let installed = Folder::new();
    fs::create_dir_all(installed.0.join("bin"))?;
    fs::create_dir_all(installed.0.join("share/books"))?;
    fs::copy(script("bin/books-copy"), installed.0.join("bin/books-copy"))?;
    fs::write(installed.0.join("share/books/totals.sql"), totals)?;
    Ok(installed)
}

#[laravel::test]
async fn a_backup_is_stored_when_its_totals_fail() -> laravel::Result<()> {
    let books = books().await?;
    let installed = installed_with("SELECT 'rows', 1;\nSELECT 1 / 0;\n")?;
    let server = Folder::new();
    for folder in [
        "etc/books",
        "srv/books/live",
        "var/lib/books/live/app",
        "bucket",
        "tools",
    ] {
        fs::create_dir_all(server.0.join(folder))?;
    }
    fs::write(server.0.join("etc/books/server.conf"), "BACKUP_BUCKET=backups\n")?;
    fs::write(server.0.join("etc/books/live.env"), "APP_KEY=kept\n")?;
    std::os::unix::fs::symlink("release", server.0.join("srv/books/live/current"))?;

    let tools = Folder::new();
    stand_in(&tools, "runuser", "shift 3\nexec \"$@\"\n")?;
    stand_in(&tools, "aws", &format!("cp \"$4\" '{}/bucket/'\n", server.0.display()))?;
    let root = server.0.display();
    let backup = fs::read_to_string(script("bin/books-backup"))?
        .replace("/etc/books", &format!("{root}/etc/books"))
        .replace("/srv/books", &format!("{root}/srv/books"))
        .replace("/var/lib/books", &format!("{root}/var/lib/books"))
        .replace("books_live", &books.database.0);
    fs::write(tools.0.join("books-backup"), backup)?;

    let backup = || {
        let output = command("bash")
            .env("PATH", path_with(&[&tools.0, &installed.0.join("bin")]))
            .arg(tools.0.join("books-backup"))
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };
    let (code, text) = backup();
    assert_eq!(code, Some(2), "{text}");
    assert!(text.contains("This backup has no totals."), "{text}");

    let mut stored: Vec<_> = fs::read_dir(server.0.join("bucket"))?
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    stored.sort();
    assert_eq!(stored, ["database.dump", "files.tar.gz", "live.env", "totals.sql"]);
    let (readable, text) = run(command("pg_restore")
        .arg("--list")
        .arg(server.0.join("bucket/database.dump")));
    assert!(readable, "{text}");

    // Totals that can't be uploaded are missing too, and everything else is uploaded before them...
    fs::write(installed.0.join("share/books/totals.sql"), "SELECT 'rows', 1;\n")?;
    let uploads = server.0.join("uploads");
    stand_in(
        &tools,
        "aws",
        &format!(
            "echo \"${{4##*/}}\" >> '{}'\n[[ $4 != */totals.* ]] || exit 1\n",
            uploads.display()
        ),
    )?;
    let (code, text) = backup();
    assert_eq!(code, Some(2), "{text}");
    assert_eq!(
        fs::read_to_string(uploads)?.lines().collect::<Vec<_>>(),
        ["database.dump", "files.tar.gz", "live.env", "totals.sql", "totals.txt"]
    );

    // A backup that is not stored never ends with the same code, also when a command of it does...
    stand_in(&tools, "aws", "exit 2\n")?;
    let (code, text) = backup();
    assert_eq!(code, Some(1), "{text}");
    Ok(())
}

/// Releases build-2 to a live copy that runs build-1, with a backup that ends with `code`.
/// Returns whether that succeeded, what it said, the version that runs, and whether build-2 is marked as failed.
fn release_after_backup_ends_with(code: i32) -> laravel::Result<(bool, String, PathBuf, bool)> {
    let (server, bundle, tools) = (Folder::new(), Folder::new(), Folder::new());
    let root = server.0.display();
    for folder in ["etc/books", "run", "srv/books/test/passed", "srv/books/live/passed"] {
        fs::create_dir_all(server.0.join(folder))?;
    }
    fs::create_dir_all(server.0.join("srv/books/live/failed"))?;
    fs::create_dir_all(server.0.join("srv/books/live/releases/build-1"))?;
    fs::write(server.0.join("srv/books/test/passed/build-2"), "")?;
    fs::write(server.0.join("etc/books/server.conf"), "RELEASES_URL=releases\n")?;
    fs::write(server.0.join("etc/books/live.env"), "SERVER_PORT=8000\n")?;
    let current = server.0.join("srv/books/live/current");
    std::os::unix::fs::symlink("releases/build-1", &current)?;

    stand_in(&bundle, "books", "")?;
    let archive = server.0.join("books.tar.gz");
    let (packed, text) = run(command("tar")
        .arg("-czf")
        .arg(&archive)
        .arg("-C")
        .arg(&bundle.0)
        .arg("."));
    assert!(packed, "{text}");

    stand_in(&tools, "books-backup", &format!("exit {code}\n"))?;
    // An email that can't be sent doesn't stop a release...
    stand_in(&tools, "books-alert", "echo \"alert: $*\"\nexit 1\n")?;
    stand_in(&tools, "runuser", "shift 3\nexec \"$@\"\n")?;
    for quiet in ["flock", "psql", "systemctl", "sha256sum", "find"] {
        stand_in(&tools, quiet, "")?;
    }
    stand_in(
        &tools,
        "curl",
        &format!(
            "case \"$*\" in
    *channels/live*) echo build-2 {} ;;
    *books.tar.gz*) cp '{}' \"${{@: -1}}\" ;;
esac
",
            "0".repeat(64),
            archive.display()
        ),
    )?;
    // Only GNU's mv can replace a link to a folder...
    stand_in(
        &tools,
        "mv",
        "[[ $1 == -T ]] || exec /bin/mv \"$@\"\nrm \"$3\"\nexec /bin/mv \"$2\" \"$3\"\n",
    )?;
    let release = fs::read_to_string(script("bin/books-release"))?
        .replace("/etc/books", &format!("{root}/etc/books"))
        .replace("/srv/books", &format!("{root}/srv/books"))
        .replace("\"/run/", &format!("\"{root}/run/"));
    fs::write(tools.0.join("books-release"), release)?;

    let (released, text) = run(command("bash")
        .env("PATH", path_with(&[&tools.0]))
        .arg(tools.0.join("books-release"))
        .arg("live"));
    let failed = server.0.join("srv/books/live/failed/build-2").exists();
    Ok((released, text, fs::read_link(current)?, failed))
}

#[laravel::test]
async fn a_release_goes_on_without_totals_but_not_without_a_backup() -> laravel::Result<()> {
    let (released, text, running, failed) = release_after_backup_ends_with(2)?;
    assert!(released, "{text}");
    assert!(
        text.contains("The backup is stored without its totals. build-2 goes on."),
        "{text}"
    );
    assert!(
        text.contains("alert: books-release@live Storing the totals of a backup"),
        "{text}"
    );
    assert_eq!(running, Path::new("releases/build-2"));
    assert!(!failed);

    let (released, text, running, failed) = release_after_backup_ends_with(1)?;
    assert!(!released, "{text}");
    assert!(text.contains("the backup failed"), "{text}");
    assert_eq!(running, Path::new("releases/build-1"));
    assert!(failed);
    Ok(())
}

#[laravel::test]
async fn a_copy_is_made_without_the_file_that_counts() -> laravel::Result<()> {
    let books = books().await?;
    let installed = installed_with("")?;
    fs::remove_file(installed.0.join("share/books/totals.sql"))?;

    let folder = Folder::new();
    let (complete, text) = run(command(installed.0.join("bin/books-copy"))
        .arg(&books.database.0)
        .arg(&folder.0));
    assert!(!complete, "{text}");
    let kept: Vec<_> = fs::read_dir(&folder.0)?.map(|file| file.unwrap().file_name()).collect();
    assert_eq!(kept, ["database.dump"]);
    Ok(())
}

#[laravel::test]
async fn a_copy_is_checked_with_the_totals_that_it_was_made_with() -> laravel::Result<()> {
    let books = books().await?;
    let installed = installed_with("SELECT 'people', count(*) FROM users;\n")?;
    let folder = Folder::new();
    let (copied, text) = run(command(installed.0.join("bin/books-copy"))
        .arg(&books.database.0)
        .arg(&folder.0));
    assert!(copied, "{text}");
    assert_eq!(folder.totals(), "people|1\n");

    // The totals.sql of this version counts much more...
    assert_eq!(restore_check(&folder), (true, "Same\n".into()));

    fs::remove_file(folder.0.join("totals.sql"))?;
    let (same, text) = restore_check(&folder);
    assert!(!same, "{text}");
    assert!(text.contains("This backup can't be checked"), "{text}");
    assert!(text.contains("totals.sql is missing"), "{text}");
    Ok(())
}

#[laravel::test]
async fn a_table_change_waits_until_the_totals_are_written() -> laravel::Result<()> {
    let books = books().await?;
    let tools = Folder::new();
    // After pg_dump let go of its own locks, only those of the script are left...
    stand_in(
        &tools,
        "pg_dump",
        &format!(
            "PATH=${{PATH#*:}}
pg_dump \"$@\"
if psql -Xq -d '{}' -c \"SET lock_timeout = '200ms'\" -c 'ALTER TABLE users ADD COLUMN late INT' 2> '{}'; then exit 1; fi
",
            database_url(&books.database.0)?,
            tools.0.join("change").display()
        ),
    )?;
    let folder = Folder::new();
    let (copied, text) = run(command(script("bin/books-copy"))
        .env("PATH", path_with(&[&tools.0]))
        .arg(&books.database.0)
        .arg(&folder.0));
    assert!(copied, "{text}");
    let refused = fs::read_to_string(tools.0.join("change"))?;
    assert!(refused.contains("lock timeout"), "{refused}");

    change(&books.database, "ALTER TABLE users ADD COLUMN late INT").await?;
    assert_eq!(restore_check(&folder), (true, "Same\n".into()));
    Ok(())
}

#[laravel::test]
async fn a_table_change_that_comes_before_pg_dump_goes_first() -> laravel::Result<()> {
    let books = books().await?;
    let tools = Folder::new();
    // The first pg_dump starts when a table change already waits for the locks of the script...
    stand_in(
        &tools,
        "pg_dump",
        &format!(
            "PATH=${{PATH#*:}}
if mkdir '{}' 2> /dev/null; then
    psql -Xq -d '{url}' -c 'ALTER TABLE users ADD COLUMN early INT' > /dev/null 2>&1 &
    for _ in {{1..200}}; do [[ $(psql -XAt -d '{url}' -c \"SELECT count(*) FROM pg_stat_activity
        WHERE datname = current_database() AND wait_event_type = 'Lock'\") == 1 ]] && break; sleep 0.05; done
fi
exec pg_dump \"$@\"
",
            tools.0.join("tried").display(),
            url = database_url(&books.database.0)?
        ),
    )?;
    let folder = Folder::new();
    let (copied, text) = run(command(script("bin/books-copy"))
        .env("PATH", path_with(&[&tools.0]))
        .arg(&books.database.0)
        .arg(&folder.0));
    assert!(copied, "{text}");
    assert!(
        text.contains("pg_dump made no copy"),
        "the first try was not stopped: {text}"
    );

    let (listed, text) = run(command("pg_restore")
        .args(["--schema-only", "--table=users", "--file=-"])
        .arg(folder.0.join("database.dump")));
    assert!(listed && text.contains("early integer"), "{text}");
    assert_eq!(restore_check(&folder), (true, "Same\n".into()));
    Ok(())
}

#[laravel::test]
async fn a_copy_whose_connection_was_ended_is_not_tried_again() -> laravel::Result<()> {
    let books = books().await?;
    let tools = Folder::new();
    let tries = tools.0.join("tries");
    // A restore ends every connection to the database that it replaces...
    stand_in(
        &tools,
        "pg_dump",
        &format!(
            "PATH=${{PATH#*:}}
echo try >> '{}'
psql -Xq -d postgres -c \"SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{}'\" > /dev/null
exec pg_dump \"$@\"
",
            tries.display(),
            books.database.0
        ),
    )?;
    let folder = Folder::new();
    let (copied, text) = run(command(script("bin/books-copy"))
        .env("PATH", path_with(&[&tools.0]))
        .arg(&books.database.0)
        .arg(&folder.0));
    assert!(!copied, "{text}");
    assert_eq!(fs::read_to_string(tries)?, "try\n", "{text}");
    assert_eq!(fs::read_dir(&folder.0)?.count(), 0, "a part of a copy was kept");
    Ok(())
}

/// Runs restore.sh with the exit codes of the release lock and of loading the copy.
/// Returns whether it succeeded, and the server commands that it ran.
fn restore(lock: i32, load: i32) -> laravel::Result<(bool, String)> {
    let (server, tools, backup) = (Folder::new(), Folder::new(), Folder::new());
    let root = server.0.display();
    for folder in ["etc/books", "run", "srv/books/live/releases", "var/lib/books/live/app"] {
        fs::create_dir_all(server.0.join(folder))?;
    }
    std::os::unix::fs::symlink("releases", server.0.join("srv/books/live/current"))?;
    fs::write(server.0.join("etc/books/live.env"), "APP_KEY=new\n")?;

    fs::create_dir(backup.0.join("app"))?;
    fs::write(backup.0.join("database.dump"), "")?;
    fs::write(backup.0.join("live.env"), "APP_KEY=kept\n")?;
    let (packed, text) = run(command("tar")
        .arg("-czf")
        .arg(backup.0.join("files.tar.gz"))
        .arg("-C")
        .arg(&backup.0)
        .arg("app"));
    assert!(packed, "{text}");

    let calls = tools.0.join("calls");
    let note = format!("echo \"${{0##*/}} $*\" >> '{}'\n", calls.display());
    fs::write(&calls, "")?;
    stand_in(&tools, "flock", &format!("exit {lock}\n"))?;
    stand_in(&tools, "systemctl", &note)?;
    stand_in(
        &tools,
        "runuser",
        &format!("{note}[[ $* != *pg_restore* ]] || exit {load}\n"),
    )?;
    // These need root, or GNU's version...
    for quiet in ["chown", "sed"] {
        stand_in(&tools, quiet, "")?;
    }
    let restore = fs::read_to_string(script("restore.sh"))?
        .replace("$EUID == 0", "0 == 0")
        .replace("/etc/books", &format!("{root}/etc/books"))
        .replace("/srv/books", &format!("{root}/srv/books"))
        .replace("/var/lib/books", &format!("{root}/var/lib/books"))
        .replace("> /run/", &format!("> {root}/run/"));
    fs::write(tools.0.join("restore.sh"), restore)?;

    let (restored, text) = run(command("bash")
        .env("PATH", path_with(&[&tools.0]))
        .arg(tools.0.join("restore.sh"))
        .arg(&backup.0));
    Ok((restored, format!("{}{text}", fs::read_to_string(calls)?)))
}

#[laravel::test]
async fn a_restore_stops_a_backup_only_when_it_replaces_the_database() -> laravel::Result<()> {
    let stop = "systemctl stop books-backup.service";

    let (restored, text) = restore(1, 0)?;
    assert!(!restored, "{text}");
    assert!(text.contains("A release is running."), "{text}");
    assert!(!text.contains("systemctl"), "{text}");

    let (restored, text) = restore(0, 1)?;
    assert!(!restored, "{text}");
    assert!(text.contains("pg_restore"), "{text}");
    assert!(!text.contains(stop), "{text}");
    assert!(
        text.contains("systemctl start books-release@live.timer books-backup.timer"),
        "{text}"
    );

    let (restored, text) = restore(0, 0)?;
    assert!(restored, "{text}");
    let (before, after) = text.split_once(stop).expect("the backup is stopped");
    assert!(before.contains("migrate --force"), "{text}");
    assert!(!before.contains("pg_terminate_backend"), "{text}");
    assert!(after.contains("pg_terminate_backend"), "{text}");
    Ok(())
}

#[laravel::test]
async fn an_interrupted_check_leaves_no_database() -> laravel::Result<()> {
    let folder = Folder::new();
    for file in ["database.dump", "totals.txt", "totals.sql"] {
        fs::write(folder.0.join(file), "")?;
    }
    let tools = Folder::new();
    let name = tools.0.join("name");
    // The check is stopped while something is still connected to its database...
    stand_in(
        &tools,
        "pg_restore",
        &format!(
            "echo -n \"$3\" > '{}'
psql -Xq -d \"$3\" -c 'SELECT pg_sleep(20)' > /dev/null 2>&1 &
for _ in {{1..200}}; do [[ $(psql -XAt -d postgres -c \"SELECT count(*) FROM pg_stat_activity WHERE datname = '$3'\") == 1 ]] && break; sleep 0.05; done
kill -TERM $PPID
",
            name.display()
        ),
    )?;
    let (same, text) = run(command(script("restore-check.sh"))
        .env("PATH", path_with(&[&tools.0]))
        .arg(&folder.0));
    let database = Database(fs::read_to_string(&name)?);
    assert!(!same, "{text}");

    let mut connection = raw::PgConnection::connect(&database_url("postgres")?).await?;
    let left: i64 = raw::query_scalar("SELECT count(*) FROM pg_database WHERE datname = $1")
        .bind(database.0.clone())
        .fetch_one(&mut connection)
        .await?;
    assert_eq!(left, 0, "{text}");
    Ok(())
}
