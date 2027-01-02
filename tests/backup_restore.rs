//! A copy of the database comes back with the same totals. These tests run the scripts of `deploy/`.
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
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

/// Sends a signal to a process, or to a process group with a minus before its number. Returns whether it exists.
fn signal(signal: &str, target: &str) -> bool {
    run(Command::new("kill").args([signal, "--", target])).0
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

/// How the scripts of this version count.
fn counting() -> String {
    fs::read_to_string(script("share/books/totals.sql")).unwrap()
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

/// macOS has no flock.
fn provide_flock(tools: &Folder) -> laravel::Result<()> {
    if run(Command::new("sh").args(["-c", "command -v flock"])).0 {
        return Ok(());
    }
    stand_in(
        tools,
        "flock",
        "exec perl -MFcntl=:flock -e 'open(my $lock, \">&=\", $ARGV[-1]) or die $!;
if ($ARGV[0] eq \"-n\") { exit(flock($lock, LOCK_EX | LOCK_NB) ? 0 : 1) }
if ($ARGV[0] eq \"-w\") { alarm($ARGV[1]) }
exit(flock($lock, LOCK_EX) ? 0 : 1)' -- \"$@\"\n",
    )
}

/// A live copy in a folder, with the real scripts that back it up and restore it.
struct Server {
    root: Folder,
    tools: Folder,
    installed: Folder,
    /// How the names of its checking databases start. The other tests check on the same PostgreSQL server.
    checks: String,
}

impl Server {
    fn new(database: &Database, totals: &str) -> laravel::Result<Self> {
        let server = Self {
            root: Folder::new(),
            tools: Folder::new(),
            installed: installed_with(totals)?,
            checks: format!("c{}_check_", str::uuid().simple()),
        };
        for folder in ["etc/books", "run", "srv/books/live", "var/lib/books/live/app", "bucket"] {
            fs::create_dir_all(server.path(folder))?;
        }
        fs::write(
            server.path("etc/books/server.conf"),
            "BACKUP_BUCKET=backups\nMAIL_REGION=here\nMAIL_FROM=books@example.com\nFOUNDERS=owner@example.com\n",
        )?;
        fs::write(server.path("etc/books/live.env"), "APP_KEY=kept\n")?;
        std::os::unix::fs::symlink("release", server.path("srv/books/live/current"))?;

        let root = server.root.0.display();
        for name in ["bin/books-backup", "bin/books-alert", "restore.sh", "restore-check.sh"] {
            let path = server.tools.0.join(Path::new(name).file_name().unwrap());
            let text = fs::read_to_string(script(name))?
                .replace("$EUID == 0", "0 == 0")
                .replace("/etc/books", &format!("{root}/etc/books"))
                .replace("/run/books", &format!("{root}/run/books"))
                .replace("/srv/books", &format!("{root}/srv/books"))
                .replace("/var/lib/books", &format!("{root}/var/lib/books"))
                .replace(
                    "/usr/local/share",
                    &server.installed.0.join("share").display().to_string(),
                )
                .replace("books_check_", &server.checks)
                .replace("books_live", &database.0);
            fs::write(&path, text)?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        }
        fs::create_dir(server.tools.0.join("bin"))?;
        fs::copy(script("bin/books-keys"), server.tools.0.join("bin/books-keys"))?;
        stand_in(&server.tools, "runuser", "shift 3\nexec \"$@\"\n")?;
        provide_flock(&server.tools)?;
        server.on_upload("cp \"$4\" \"$bucket/\"\n")?;
        server.free_space(1 << 40)?;
        Ok(server)
    }

    /// The PostgreSQL server of the tests can be on another machine, so its disk is never asked.
    fn free_space(&self, kilobytes: u64) -> laravel::Result<()> {
        stand_in(
            &self.tools,
            "df",
            &format!(
                "echo 'Filesystem 1024-blocks Used Available Capacity Mounted'\necho 'disk 0 0 {kilobytes} 0% /'\n"
            ),
        )
    }

    /// How many checking databases it has.
    async fn checking_databases(&self) -> laravel::Result<i64> {
        let mut connection = raw::PgConnection::connect(&database_url("postgres")?).await?;
        let count = raw::query_scalar("SELECT count(*) FROM pg_database WHERE starts_with(datname::text, $1)")
            .bind(self.checks.clone())
            .fetch_one(&mut connection)
            .await?;
        Ok(count)
    }

    fn path(&self, path: &str) -> PathBuf {
        self.root.0.join(path)
    }

    /// Sets what sending a file to the bucket does. The emails are only noted.
    fn on_upload(&self, upload: &str) -> laravel::Result<()> {
        let root = self.root.0.display();
        stand_in(
            &self.tools,
            "aws",
            &format!(
                "bucket='{root}/bucket'
if [[ $1 == ses ]]; then echo \"email: $*\" >> '{root}/emails'; exit; fi
{upload}"
            ),
        )
    }

    fn command(&self, name: &str) -> Command {
        let mut command = command(self.tools.0.join(name));
        command.env("PATH", path_with(&[&self.tools.0, &self.installed.0.join("bin")]));
        command
    }

    fn back_up(&self) -> (Option<i32>, String) {
        let output = self.command("books-backup").output().unwrap();
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }

    /// Starts a backup in its own process group and returns once a stand-in says that it is held open.
    fn start_backup_until_held(&self) -> laravel::Result<std::process::Child> {
        let mut backup = self
            .command("books-backup")
            .stdout(Stdio::piped())
            .process_group(0)
            .spawn()?;
        let output = BufReader::new(backup.stdout.take().unwrap());
        let held = output.lines().any(|line| line.unwrap() == "held");
        assert!(held, "the backup was not held open");
        Ok(backup)
    }

    fn lock_is_free(&self) -> laravel::Result<bool> {
        let lock = fs::File::open(self.path("run/books-release-live.lock"))?;
        Ok(lock.try_lock().is_ok())
    }

    fn stored(&self) -> Vec<String> {
        let mut stored: Vec<_> = fs::read_dir(self.path("bucket"))
            .unwrap()
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        stored.sort();
        stored
    }

    /// The emails since the last look.
    fn emails(&self) -> String {
        let emails = fs::read_to_string(self.path("emails")).unwrap_or_default();
        let _ = fs::remove_file(self.path("emails"));
        emails
    }
}

#[laravel::test]
async fn a_backup_is_stored_when_its_totals_fail() -> laravel::Result<()> {
    let books = books().await?;
    let server = Server::new(&books.database, "SELECT 'rows', 1;\nSELECT 1 / 0;\n")?;

    let (code, text) = server.back_up();
    assert_eq!(code, Some(10), "{text}");
    assert!(text.contains("This backup has no totals."), "{text}");
    assert!(text.contains("division by zero"), "{text}");
    assert_eq!(
        server.stored(),
        ["database.dump", "files.tar.gz", "live.env", "totals.sql"]
    );
    let emails = server.emails();
    assert_eq!(emails.matches("email: ").count(), 1, "{emails}");
    assert!(
        emails.contains("Books server: Storing the totals of a backup failed"),
        "{emails}"
    );
    assert!(emails.contains("division by zero"), "{emails}");
    assert!(!emails.contains("journalctl"), "{emails}");
    let (readable, text) = run(command("pg_restore")
        .arg("--list")
        .arg(server.path("bucket/database.dump")));
    assert!(readable, "{text}");

    // Totals that can't be uploaded are missing too, and everything else is uploaded before them...
    fs::write(server.installed.0.join("share/books/totals.sql"), "SELECT 'rows', 1;\n")?;
    server.on_upload(
        "echo \"${4##*/}\" >> \"$bucket/../uploads\"
[[ $4 != */totals.* ]] || { echo 'the bucket is full' >&2; exit 1; }\n",
    )?;
    let (code, text) = server.back_up();
    assert_eq!(code, Some(10), "{text}");
    assert_eq!(
        fs::read_to_string(server.path("uploads"))?.lines().collect::<Vec<_>>(),
        ["database.dump", "files.tar.gz", "live.env", "totals.sql", "totals.txt"]
    );
    let emails = server.emails();
    assert_eq!(emails.matches("email: ").count(), 1, "{emails}");
    assert!(emails.contains("the bucket is full"), "{emails}");
    assert!(text.contains("the bucket is full"), "{text}");
    assert!(text.contains("This backup has no totals."), "{text}");

    // Without only the file that says how it was counted, the backup has its totals...
    fs::remove_file(server.path("bucket/totals.sql"))?;
    server.on_upload("[[ $4 != */totals.sql ]] || exit 1\ncp \"$4\" \"$bucket/\"\n")?;
    let (code, text) = server.back_up();
    assert_eq!(code, Some(10), "{text}");
    let lacks = "This backup has its totals, but its totals.sql is missing.";
    assert!(text.contains(lacks), "{text}");
    assert!(!text.contains("no totals"), "{text}");
    assert_eq!(
        server.stored(),
        ["database.dump", "files.tar.gz", "live.env", "totals.txt"]
    );
    let emails = server.emails();
    assert_eq!(emails.matches("email: ").count(), 1, "{emails}");
    assert!(emails.contains(lacks), "{emails}");

    // An email that can't be sent has its own code...
    fs::create_dir(server.path("emails"))?;
    let (code, text) = server.back_up();
    assert_eq!(code, Some(11), "{text}");
    assert!(text.contains("The founders got no email about it."), "{text}");
    fs::remove_dir(server.path("emails"))?;

    // A backup that is not stored ends with another code...
    server.on_upload("exit 2\n")?;
    let (code, text) = server.back_up();
    assert_eq!(code, Some(1), "{text}");
    assert_eq!(server.emails(), "", "systemd sends the general email");
    Ok(())
}

#[laravel::test]
async fn a_backup_accepts_a_file_that_changes_while_it_is_read() -> laravel::Result<()> {
    let books = books().await?;
    let server = Server::new(&books.database, "SELECT 'rows', 1;\n")?;
    let changed = "A file changed while it was read. The backup goes on.";
    for (tar, code) in [(1, 0), (2, 1)] {
        stand_in(
            &server.tools,
            "tar",
            &format!("PATH=${{PATH#*:}}\ntar \"$@\"\nexit {tar}\n"),
        )?;
        let output = server.command("books-backup").output()?;
        let text = String::from_utf8_lossy(&[output.stdout, output.stderr].concat()).into_owned();
        assert_eq!(output.status.code(), Some(code), "{text}");
        assert_eq!(text.contains(changed), tar == 1, "{text}");
        assert_eq!(server.stored().len(), if tar == 1 { 5 } else { 0 }, "{text}");
        for file in server.stored() {
            fs::remove_file(server.path("bucket").join(file))?;
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_backup_with_broken_settings_is_a_failure() -> laravel::Result<()> {
    let books = books().await?;
    let server = Server::new(&books.database, "SELECT 'rows', 1;\n")?;
    for broken in [
        "BACKUP_BUCKET=(\n",
        "BACKUP_BUCKET=$NOWHERE\n",
        "exit_with_two() { return 2; }; exit_with_two\n",
    ] {
        fs::write(server.path("etc/books/server.conf"), broken)?;
        let (code, text) = server.back_up();
        assert!(!matches!(code, None | Some(0 | 10 | 11)), "{broken}: {code:?} {text}");
        assert!(server.stored().is_empty(), "{broken}");
    }
    Ok(())
}

/// Starts setup.sh in a folder, with stand-ins for everything that changes a server. They note what they do in `calls`.
fn start_setup(root: &Folder, tools: &Folder) -> laravel::Result<std::process::Child> {
    let path = |path: &str| root.0.join(path);
    for folder in [
        "etc/books",
        "etc/apt/sources.list.d",
        "etc/apt/apt.conf.d",
        "etc/caddy",
        "run",
    ] {
        fs::create_dir_all(path(folder))?;
    }
    fs::create_dir_all(path("etc/postgresql/18/main/conf.d"))?;
    let example = fs::read_to_string(script("server.conf.example"))?;
    fs::write(
        path("etc/books/server.conf"),
        format!("{example}\nBACKUP_BUCKET=backups\n"),
    )?;
    for file in ["etc/books/live.env", "etc/books/test.env", "swapfile"] {
        fs::write(path(file), "")?;
    }

    let note = format!("echo \"${{0##*/}} $*\" >> '{}'\n", path("calls").display());
    for name in [
        "install",
        "systemctl",
        "apt-get",
        "curl",
        "gpg",
        "caddy",
        "chmod",
        "id",
        "aws",
    ] {
        stand_in(tools, name, &note)?;
    }
    provide_flock(tools)?;
    let mut setup = fs::read_to_string(script("setup.sh"))?.replace("$EUID == 0", "0 == 0");
    for folder in ["/etc/", "/usr/", "/run/", "/var/", "/srv/", "/swapfile"] {
        for before in [" ", "="] {
            setup = setup.replace(&format!("{before}{folder}"), &format!("{before}<root>{folder}"));
        }
    }
    let setup = setup.replace("<root>", &root.0.display().to_string());
    let deploy = tools.0.join("setup.sh");
    fs::write(&deploy, setup)?;
    Ok(command("bash")
        .env("PATH", path_with(&[&tools.0]))
        .arg(deploy)
        .stdout(Stdio::piped())
        .spawn()?)
}

#[laravel::test]
async fn a_setup_waits_until_the_locks_are_free() -> laravel::Result<()> {
    for copy in ["test", "live"] {
        let (root, tools) = (Folder::new(), Folder::new());
        fs::create_dir(root.0.join("run"))?;
        let running = fs::File::create(root.0.join(format!("run/books-release-{copy}.lock")))?;
        running.lock()?;

        let mut setup = start_setup(&root, &tools)?;
        let mut output = BufReader::new(setup.stdout.take().unwrap());
        let mut said = String::new();
        output.read_line(&mut said)?;
        assert_eq!(
            said,
            "Waiting until the release, backup, restore, check or setup that runs now is done.\n"
        );
        let calls = || fs::read_to_string(root.0.join("calls"));
        assert!(calls().is_err(), "{copy}: the setup did not wait: {}", calls()?);

        drop(running);
        output.read_to_string(&mut said)?;
        assert!(setup.wait()?.success(), "{said}");
        assert!(calls()?.contains("apt-get install"), "{copy}: {}", calls()?);
        assert!(calls()?.contains("/usr/local/bin/"), "{copy}: {}", calls()?);
        assert!(calls()?.contains("systemctl daemon-reload"), "{copy}: {}", calls()?);
    }
    Ok(())
}

#[laravel::test]
async fn a_backup_waits_until_the_lock_is_free() -> laravel::Result<()> {
    let books = books().await?;
    let server = Server::new(&books.database, "SELECT 'rows', 1;\n")?;
    let release = fs::File::create(server.path("run/books-release-live.lock"))?;
    release.lock()?;

    let mut backup = server.command("books-backup").stdout(Stdio::piped()).spawn()?;
    let mut output = BufReader::new(backup.stdout.take().unwrap());
    let mut said = String::new();
    output.read_line(&mut said)?;
    assert_eq!(
        said,
        "Waiting until the release, backup, restore, check or setup that runs now is done.\n"
    );
    assert!(server.stored().is_empty(), "the backup did not wait");

    drop(release);
    output.read_to_string(&mut said)?;
    assert!(backup.wait()?.success(), "{said}");
    assert_eq!(
        server.stored(),
        ["database.dump", "files.tar.gz", "live.env", "totals.sql", "totals.txt"]
    );
    Ok(())
}

#[laravel::test]
async fn a_person_can_stop_a_backup() -> laravel::Result<()> {
    let books = books().await?;
    let server = Server::new(&books.database, "SELECT 'rows', 1;\n")?;
    server.on_upload("echo held\nexec sleep 60\n")?;
    let mut backup = server.start_backup_until_held()?;

    // Ctrl-C reaches the process group that the terminal started...
    signal("-INT", &format!("-{}", backup.id()));
    assert_eq!(backup.wait()?.signal(), Some(2), "Ctrl-C did not end it");
    assert!(server.lock_is_free()?, "the lock is still held");
    Ok(())
}

#[laravel::test]
async fn an_upload_or_an_email_that_outlives_the_backup_does_not_hold_the_lock() -> laravel::Result<()> {
    let books = books().await?;
    let server = Server::new(&books.database, "SELECT 1 / 0;\n")?;
    for call in ["s3", "ses"] {
        stand_in(
            &server.tools,
            "aws",
            &format!("[[ $1 == {call} ]] || exit 0\necho held\nexec sleep 60\n"),
        )?;
        let mut backup = server.start_backup_until_held()?;
        let group = format!("-{}", backup.id());
        backup.kill()?;
        backup.wait()?;

        let alive = signal("-0", &group);
        let free = server.lock_is_free()?;
        signal("-KILL", &group);
        assert!(alive, "{call}: nothing outlived the backup");
        assert!(free, "{call}: the lock is still held");
    }
    Ok(())
}

#[laravel::test]
async fn a_restore_is_refused_while_a_backup_runs() -> laravel::Result<()> {
    let books = books().await?;
    let server = Server::new(&books.database, "SELECT 'rows', 1;\n")?;
    let downloaded = Folder::new();
    for file in ["database.dump", "files.tar.gz"] {
        fs::write(downloaded.0.join(file), "")?;
    }
    fs::write(downloaded.0.join("live.env"), "APP_KEY=kept\n")?;
    stand_in(
        &server.tools,
        "systemctl",
        &format!("echo \"$*\" >> '{}'\n", server.path("services").display()),
    )?;
    // Somebody starts a restore while the backup uploads its first file...
    server.on_upload(&format!(
        "cp \"$4\" \"$bucket/\"
[[ $4 != */database.dump ]] || restore.sh '{}' > '{}' 2>&1 || true\n",
        downloaded.0.display(),
        server.path("restore").display()
    ))?;

    let (code, text) = server.back_up();
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(
        fs::read_to_string(server.path("restore"))?,
        "A release, a backup, a restore, a check or a setup is running. Try again when it is done.\n"
    );
    assert!(
        !server.path("services").exists(),
        "a refused restore touched the services"
    );
    Ok(())
}

#[laravel::test]
async fn a_restore_is_refused_without_the_key_of_the_backup() -> laravel::Result<()> {
    let books = books().await?;
    let server = Server::new(&books.database, "")?;
    let downloaded = Folder::new();
    for file in ["database.dump", "files.tar.gz"] {
        fs::write(downloaded.0.join(file), "")?;
    }
    stand_in(
        &server.tools,
        "systemctl",
        &format!("echo \"$*\" >> '{}'\n", server.path("services").display()),
    )?;
    for settings in ["", "APP_KEY=\n", "APP_KEY=\"\"\n", "APP_PREVIOUS_KEYS=old\n"] {
        fs::write(downloaded.0.join("live.env"), settings)?;
        let (restored, text) = run(server.command("restore.sh").arg(&downloaded.0));
        assert!(!restored, "{settings}: {text}");
        assert!(text.contains("has no APP_KEY"), "{settings}: {text}");
        assert!(
            !server.path("services").exists(),
            "{settings}: the services were touched"
        );
    }

    // Its keys come into settings that the shell reads...
    for settings in [
        "APP_KEY=$(id)\n",
        "APP_KEY=\"`id`\"\n",
        "APP_KEY=kept id\n",
        "APP_KEY=kept;id\n",
        "APP_KEY=kept\nAPP_PREVIOUS_KEYS='old'$(id)\n",
    ] {
        fs::write(downloaded.0.join("live.env"), settings)?;
        let (restored, text) = run(server.command("restore.sh").arg(&downloaded.0));
        assert!(!restored, "{settings}: {text}");
        assert!(text.contains("something else than keys"), "{settings}: {text}");
        assert!(!server.path("services").exists(), "{settings}");
    }
    // These are keys, so the restore goes on until it needs the lock...
    let backup = fs::File::create(server.path("run/books-release-live.lock"))?;
    backup.lock()?;
    for settings in [
        "APP_KEY=base64:aB3+/x-_=\nAPP_PREVIOUS_KEYS=base64:old=,base64:older=\n",
        "APP_KEY=\"base64:new=\"\nAPP_PREVIOUS_KEYS=''\nAPP_NAME=\"$(id)\"\n",
    ] {
        fs::write(downloaded.0.join("live.env"), settings)?;
        let (_, text) = run(server.command("restore.sh").arg(&downloaded.0));
        assert!(text.contains("Try again when it is done."), "{settings}: {text}");
    }
    Ok(())
}

#[laravel::test]
async fn a_check_waits_until_the_lock_is_free() -> laravel::Result<()> {
    let books = books().await?;
    let server = Server::new(&books.database, &counting())?;
    let folder = copy(&books.database);
    let backup = fs::File::create(server.path("run/books-release-live.lock"))?;
    backup.lock()?;

    let mut check = server
        .command("restore-check.sh")
        .arg(&folder.0)
        .stdout(Stdio::piped())
        .spawn()?;
    let mut output = BufReader::new(check.stdout.take().unwrap());
    let mut said = String::new();
    output.read_line(&mut said)?;
    assert_eq!(
        said,
        "Waiting until the release, backup, restore, check or setup that runs now is done.\n"
    );

    drop(backup);
    said.clear();
    output.read_to_string(&mut said)?;
    assert!(check.wait()?.success(), "{said}");
    assert_eq!(said, "Same\n");
    Ok(())
}

#[laravel::test]
async fn a_check_removes_what_a_stopped_check_left() -> laravel::Result<()> {
    let books = books().await?;
    let server = Server::new(&books.database, &counting())?;
    let folder = copy(&books.database);
    let left = Database(format!("{}20270101000000_1", server.checks));
    admin_execute(format!("CREATE DATABASE {}", left.0)).await?;

    let (same, text) = run(server.command("restore-check.sh").arg(&folder.0));
    assert!(same, "{text}");
    assert_eq!(
        text,
        format!(
            "Removing {}, which a check that was stopped left behind.\nSame\n",
            left.0
        )
    );
    assert_eq!(server.checking_databases().await?, 0);
    Ok(())
}

#[laravel::test]
async fn a_check_needs_room_for_its_database() -> laravel::Result<()> {
    let books = books().await?;
    let server = Server::new(&books.database, &counting())?;
    let folder = copy(&books.database);
    let mut connection = raw::PgConnection::connect(&database_url("postgres")?).await?;
    let size: i64 = raw::query_scalar("SELECT pg_database_size($1::text::name) / 1024")
        .bind(books.database.0.clone())
        .fetch_one(&mut connection)
        .await?;
    let size = u64::try_from(size).unwrap();

    let journal = 64 * 1024;
    stand_in(
        &server.tools,
        "psql",
        &format!(
            "[[ $* != *pg_size_bytes*max_wal_size* ]] || {{ echo {}; exit; }}\nPATH=${{PATH#*:}}\nexec psql \"$@\"\n",
            journal * 1024
        ),
    )?;

    // There is room for the database or for the journal, but not for both...
    for free in [size * 2, journal + size] {
        server.free_space(free)?;
        let (same, text) = run(server.command("restore-check.sh").arg(&folder.0));
        assert!(!same, "{text}");
        assert!(text.starts_with("The check needs "), "{text}");
        assert!(
            text.contains(" MB for the database and 64 MB for PostgreSQL's journal, and only "),
            "{text}"
        );
        assert_eq!(text.lines().count(), 1, "{text}");
        assert_eq!(server.checking_databases().await?, 0);
    }

    server.free_space(journal + size * 2)?;
    let checked = run(server.command("restore-check.sh").arg(&folder.0));
    assert_eq!(checked, (true, "Same\n".into()));

    // The database in the backup can be larger than the live one...
    let megabytes = |size: u64| format!("The check needs {} MB", size * 3 / 2 / 1024 / 1024 + 1);
    let totals = folder.totals();
    let (stored, counted) = totals.split_once('\n').unwrap();
    assert!(stored.starts_with("database size|"), "{totals}");
    let larger = size * 1024 * 4;
    fs::write(
        folder.0.join("totals.txt"),
        format!("database size|{larger}\n{counted}"),
    )?;
    let (same, text) = run(server.command("restore-check.sh").arg(&folder.0));
    assert!(!same, "{text}");
    assert!(text.starts_with(&megabytes(larger)), "{text}");

    // Without its size, the size of the dump says how much room is needed...
    let guess = "This backup doesn't say how large its database is, so the check counts ten times its database.dump.\n";
    fs::write(folder.0.join("totals.txt"), counted)?;
    let checked = run(server.command("restore-check.sh").arg(&folder.0));
    assert_eq!(checked, (true, format!("{guess}Same\n")));
    let ran = server.path("ran");
    let command = format!("a[$(touch '{}')]", ran.display());
    for other in [command.as_str(), "live", "-1", "1 1", "08", "99999999999999999999"] {
        fs::write(folder.0.join("totals.txt"), format!("database size|{other}\n{counted}"))?;
        let checked = run(server.command("restore-check.sh").arg(&folder.0));
        assert_eq!(checked, (true, format!("{guess}Same\n")), "{other}");
    }
    assert!(!ran.exists(), "the check ran a command of the backup");
    let dump = size * 1024;
    fs::File::options()
        .write(true)
        .open(folder.0.join("database.dump"))?
        .set_len(dump)?;
    let (same, text) = run(server.command("restore-check.sh").arg(&folder.0));
    assert!(!same, "{text}");
    assert!(text.contains(&megabytes(dump * 10)), "{text}");
    assert_eq!(server.checking_databases().await?, 0);
    Ok(())
}

#[laravel::test]
async fn a_check_never_runs_the_counting_file_of_a_backup() -> laravel::Result<()> {
    let books = books().await?;
    let server = Server::new(&books.database, &counting())?;
    let folder = copy(&books.database);
    let ran = server.path("ran");
    let ran_by = ran.display();
    fs::write(
        folder.0.join("totals.sql"),
        format!("\\! touch '{ran_by}'\nCOPY (SELECT 1) TO PROGRAM 'touch ''{ran_by}''';\n"),
    )?;
    for mut check in [server.command("restore-check.sh"), command(script("restore-check.sh"))] {
        let output = check.arg(&folder.0).output()?;
        assert_eq!(output.status.code(), Some(3), "{output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "This backup was counted by another version of totals.sql, so differences may come from that.\n"
        );
        assert!(!ran.exists(), "the check ran a file of the backup");
    }
    Ok(())
}

#[laravel::test]
async fn a_rule_that_postgresql_prints_in_another_way_is_the_same() -> laravel::Result<()> {
    let books = books().await?;
    change(
        &books.database,
        "CREATE TABLE printed (status VARCHAR(10));
         ALTER TABLE printed ENABLE ROW LEVEL SECURITY;
         CREATE POLICY printed_rule ON printed FOR SELECT TO app_runtime USING (status IN ('x', 'y'))",
    )
    .await?;
    let folder = copy(&books.database);
    assert!(
        folder
            .totals()
            .contains("row rule public.printed.printed_rule|SELECT|app_runtime\n"),
        "{}",
        folder.totals()
    );
    assert_eq!(restore_check(&folder), (true, "Same\n".into()));
    Ok(())
}

#[laravel::test]
async fn a_backup_is_stored_when_its_count_takes_too_long() -> laravel::Result<()> {
    let books = books().await?;
    let url = database_url(&books.database.0)?;
    let server = Server::new(&books.database, "SELECT count(*) FROM users;\n")?;
    let script = server.installed.0.join("bin/books-copy");
    let text = fs::read_to_string(&script)?;
    assert!(text.contains("lock_timeout = '30s'") && text.contains("statement_timeout = '15min'"));
    fs::write(&script, text.replace("'30s'", "'1s'").replace("'15min'", "'3s'"))?;

    // Somebody locks a table as soon as the copy is made...
    stand_in(
        &server.tools,
        "pg_dump",
        &format!(
            "PATH=${{PATH#*:}}
pg_dump \"$@\"
PGAPPNAME=locker psql -Xq -d '{url}' -c 'BEGIN; LOCK TABLE users; SELECT pg_sleep(60)' > /dev/null 2>&1 &
for _ in {{1..200}}; do [[ $(psql -XAt -d '{url}' -c \"SELECT count(*) FROM pg_locks
    WHERE granted AND mode = 'AccessExclusiveLock' AND relation = 'users'::regclass\") == 1 ]] && break; sleep 0.05; done
"
        ),
    )?;
    let (code, text) = server.back_up();
    assert_eq!(code, Some(10), "{text}");
    assert!(text.contains("lock timeout"), "{text}");
    assert_eq!(
        server.stored(),
        ["database.dump", "files.tar.gz", "live.env", "totals.sql"]
    );

    change(
        &books.database,
        "SELECT pg_terminate_backend(pid, 5000) FROM pg_stat_activity
         WHERE application_name = 'locker' AND datname = current_database()",
    )
    .await?;
    fs::remove_file(server.tools.0.join("pg_dump"))?;
    fs::write(
        server.installed.0.join("share/books/totals.sql"),
        "SELECT pg_sleep(30);\n",
    )?;
    let (code, text) = server.back_up();
    assert_eq!(code, Some(10), "{text}");
    assert!(text.contains("statement timeout"), "{text}");

    // Each statement is short enough, but all of them together are not...
    let text = fs::read_to_string(&script)?;
    assert!(text.contains("transaction_timeout = '30min'"));
    fs::write(&script, text.replace("'30min'", "'4s'"))?;
    fs::write(
        server.installed.0.join("share/books/totals.sql"),
        "SELECT pg_sleep(1);\n".repeat(10),
    )?;
    for file in server.stored() {
        fs::remove_file(server.path("bucket").join(file))?;
    }
    let (code, text) = server.back_up();
    assert_eq!(code, Some(10), "{text}");
    assert!(text.contains("transaction timeout"), "{text}");
    assert_eq!(
        server.stored(),
        ["database.dump", "files.tar.gz", "live.env", "totals.sql"]
    );
    Ok(())
}

#[laravel::test]
async fn a_check_needs_an_installed_version() -> laravel::Result<()> {
    let books = books().await?;
    let folder = copy(&books.database);
    let tools = Folder::new();
    // The PostgreSQL server of the tests has the roles...
    stand_in(
        &tools,
        "psql",
        "[[ $* != *pg_roles* ]] || { echo app_runtime; exit; }\necho 'went on'\nexit 1\n",
    )?;
    let (same, text) = run(command(script("restore-check.sh"))
        .env("PATH", path_with(&[&tools.0]))
        .arg(&folder.0));
    assert!(!same, "{text}");
    assert_eq!(
        text,
        "Install a version of Books on this server first: it lacks the roles app_runtime.\n"
    );
    Ok(())
}

#[laravel::test]
async fn a_check_names_the_database_that_it_could_not_remove() -> laravel::Result<()> {
    let books = books().await?;
    let folder = copy(&books.database);
    let tools = Folder::new();
    stand_in(
        &tools,
        "psql",
        "[[ $* != *'DROP DATABASE'* ]] || exit 1\nPATH=${PATH#*:}\nexec psql \"$@\"\n",
    )?;
    let (_, text) = run(command(script("restore-check.sh"))
        .env("PATH", path_with(&[&tools.0]))
        .arg(&folder.0));
    let name = text
        .split_once("The database ")
        .and_then(|(_, rest)| rest.split_once(" is left."))
        .map(|(name, _)| name.to_string());
    let left = Database(name.expect(&text));
    assert!(left.0.starts_with("books_check_"), "{text}");
    raw::PgConnection::connect(&database_url(&left.0)?).await?;
    Ok(())
}

/// A live copy that runs build-1 and can get build-2, with stand-ins for the backup and the server.
struct Release {
    server: Folder,
    tools: Folder,
}

impl Release {
    fn new(backup: &str) -> laravel::Result<Self> {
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

        stand_in(&tools, "books-backup", backup)?;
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
        let ended = fs::read_to_string(script("bin/books-release-ended"))?;
        fs::write(
            tools.0.join("books-release-ended"),
            ended.replace("/srv/books", &format!("{root}/srv/books")),
        )?;

        Ok(Self { server, tools })
    }

    fn command(&self) -> Command {
        let mut command = command("bash");
        command
            .env("PATH", path_with(&[&self.tools.0]))
            .arg(self.tools.0.join("books-release"))
            .arg("live");
        command
    }

    /// What systemd runs after the release.
    fn end(&self, result: &str) {
        let (ended, text) = run(Command::new("bash")
            .env("SERVICE_RESULT", result)
            .arg(self.tools.0.join("books-release-ended"))
            .arg("live"));
        assert!(ended, "{text}");
    }

    /// Starts the release and stops it like systemd does, once a stand-in says that it is held open.
    fn stop_when_held(&self) -> laravel::Result<()> {
        let mut release = self.command().stdout(Stdio::piped()).process_group(0).spawn()?;
        let output = BufReader::new(release.stdout.take().unwrap());
        let held = output.lines().any(|line| line.unwrap() == "held");
        assert!(held, "the release was not held open");
        // The script hears it first, and then everything that it started...
        for target in [release.id().to_string(), format!("-{}", release.id())] {
            signal("-TERM", &target);
        }
        assert!(!release.wait()?.success());
        Ok(())
    }

    fn running(&self) -> PathBuf {
        fs::read_link(self.server.0.join("srv/books/live/current")).unwrap()
    }

    /// How build-2 is marked.
    fn marks(&self) -> Vec<&'static str> {
        let live = self.server.0.join("srv/books/live");
        let marks = ["passed", "failed"].into_iter();
        marks.filter(|mark| live.join(mark).join("build-2").exists()).collect()
    }
}

/// Returns whether the release succeeded, what it said, the version that runs, and how build-2 is marked.
fn release_after_backup_ends_with(code: i32) -> laravel::Result<(bool, String, PathBuf, Vec<&'static str>)> {
    let release = Release::new(&format!("echo \"backup $*\"\nexit {code}\n"))?;
    let (released, text) = run(&mut release.command());
    Ok((released, text, release.running(), release.marks()))
}

#[laravel::test]
async fn a_release_that_is_stopped_is_tried_again() -> laravel::Result<()> {
    let release = Release::new("echo held\nexec sleep 60\n")?;
    release.stop_when_held()?;
    for result in ["success", "signal", "exit-code"] {
        release.end(result);
        assert!(release.marks().is_empty(), "{result}: {:?}", release.marks());
    }
    assert_eq!(release.running(), Path::new("releases/build-1"));

    stand_in(&release.tools, "books-backup", "")?;
    let (released, text) = run(&mut release.command());
    assert!(released, "{text}");
    assert_eq!(release.marks(), ["passed"]);
    assert_eq!(release.running(), Path::new("releases/build-2"));
    Ok(())
}

#[laravel::test]
async fn a_release_that_takes_too_long_is_not_tried_again() -> laravel::Result<()> {
    let release = Release::new("echo held\nexec sleep 60\n")?;
    release.stop_when_held()?;
    release.end("timeout");
    assert_eq!(release.marks(), ["failed"]);

    assert_eq!(run(&mut release.command()), (true, String::new()));
    assert_eq!(release.running(), Path::new("releases/build-1"));
    Ok(())
}

#[laravel::test]
async fn an_installed_build_is_not_marked_as_failed_later() -> laravel::Result<()> {
    let release = Release::new("")?;
    stand_in(&release.tools, "find", "exit 1\n")?;
    let (released, text) = run(&mut release.command());
    assert!(released, "{text}");
    assert!(text.contains("Not every old release could be removed."), "{text}");
    // It keeps its mark when another version runs again...
    let live = release.server.0.join("srv/books/live");
    fs::write(live.join("installing"), "build-2\n")?;
    fs::remove_file(live.join("current"))?;
    std::os::unix::fs::symlink("releases/build-1", live.join("current"))?;
    release.end("timeout");
    assert_eq!(release.marks(), ["passed"]);

    // The last line that it says can fail too...
    let release = Release::new("")?;
    let script = release.tools.0.join("books-release");
    let text = fs::read_to_string(&script)?;
    let said = "echo \"$build runs on the $copy copy.\"";
    assert!(text.contains(said));
    fs::write(&script, text.replace(said, "false"))?;
    assert!(!run(&mut release.command()).0);
    assert_eq!(release.marks(), ["passed"]);
    Ok(())
}

#[laravel::test]
async fn a_release_that_is_stopped_after_the_switch_is_finished_later() -> laravel::Result<()> {
    let release = Release::new("")?;
    stand_in(&release.tools, "systemctl", "echo held\nexec sleep 60\n")?;
    release.stop_when_held()?;
    release.end("timeout");
    assert!(release.marks().is_empty(), "{:?}", release.marks());
    assert_eq!(release.running(), Path::new("releases/build-2"));

    stand_in(&release.tools, "systemctl", "")?;
    let (released, text) = run(&mut release.command());
    assert!(released, "{text}");
    assert_eq!(release.marks(), ["passed"]);
    Ok(())
}

#[laravel::test]
async fn a_release_goes_on_without_totals_but_not_without_a_backup() -> laravel::Result<()> {
    for code in [10, 11] {
        let (released, text, running, marks) = release_after_backup_ends_with(code)?;
        // The founders got no email after 11, so the unit has to send one...
        assert_eq!(released, code == 10, "{code}: {text}");
        assert_eq!(text.contains("no email told the founders"), code == 11, "{text}");
        assert!(
            text.contains("The backup is stored without its totals. build-2 goes on."),
            "{code}: {text}"
        );
        assert!(
            text.contains("backup --locked\n"),
            "the release already holds the lock: {text}"
        );
        assert_eq!(running, Path::new("releases/build-2"));
        assert_eq!(marks, ["passed"]);
    }

    for code in [1, 2] {
        let (released, text, running, marks) = release_after_backup_ends_with(code)?;
        assert!(!released, "{code}: {text}");
        assert!(text.contains("the backup failed"), "{code}: {text}");
        assert_eq!(running, Path::new("releases/build-1"));
        assert_eq!(marks, ["failed"]);
    }
    Ok(())
}

#[laravel::test]
async fn a_release_says_that_it_does_nothing_while_the_lock_is_held() -> laravel::Result<()> {
    let (server, tools) = (Folder::new(), Folder::new());
    let root = server.0.display();
    for folder in ["etc/books", "run"] {
        fs::create_dir_all(server.0.join(folder))?;
    }
    fs::write(server.0.join("etc/books/server.conf"), "RELEASES_URL=releases\n")?;
    provide_flock(&tools)?;
    stand_in(&tools, "curl", "echo 'looked for a release' >&2\nexit 1\n")?;
    let release = fs::read_to_string(script("bin/books-release"))?
        .replace("/etc/books", &format!("{root}/etc/books"))
        .replace("/srv/books", &format!("{root}/srv/books"))
        .replace("\"/run/", &format!("\"{root}/run/"))
        .replace("2> /dev/null) || exit 0", ") || exit 0");
    fs::write(tools.0.join("books-release"), release)?;
    let release = || {
        run(command("bash")
            .env("PATH", path_with(&[&tools.0]))
            .arg(tools.0.join("books-release"))
            .arg("live"))
    };

    let backup = fs::File::create(server.0.join("run/books-release-live.lock"))?;
    backup.lock()?;
    assert_eq!(
        release(),
        (
            true,
            "A release, a backup, a restore, a check or a setup is running. This run does nothing.\n".into()
        )
    );

    drop(backup);
    assert_eq!(release(), (true, "looked for a release\n".into()));
    Ok(())
}

#[test]
fn a_backup_or_a_release_that_hangs_is_stopped() {
    let unit = fs::read_to_string(script("systemd/books-release@.service")).unwrap();
    assert!(unit.lines().any(|line| line == "TimeoutStartSec=3h"), "{unit}");
    let ended = "ExecStopPost=/usr/local/bin/books-release-ended %i";
    assert!(unit.lines().any(|line| line == ended), "{unit}");

    let unit = fs::read_to_string(script("systemd/books-backup.service")).unwrap();
    assert!(unit.lines().any(|line| line == "TimeoutStartSec=6h 15min"), "{unit}");
    let backup = fs::read_to_string(script("bin/books-backup")).unwrap();
    assert!(
        backup.contains("flock -w 11700 9"),
        "the wait is 3 hours and 15 minutes: {backup}"
    );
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
async fn a_check_that_cannot_count_is_a_failure() -> laravel::Result<()> {
    let books = books().await?;
    let server = Server::new(&books.database, "SELECT 1 / 0;\n")?;
    let folder = copy(&books.database);
    let output = server.command("restore-check.sh").arg(&folder.0).output()?;
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(
        text.contains("The totals of the restored copy could not be counted.\n"),
        "{text}"
    );
    assert_eq!(server.checking_databases().await?, 0);
    Ok(())
}

#[laravel::test]
async fn a_copy_is_checked_with_the_totals_that_are_installed() -> laravel::Result<()> {
    let books = books().await?;
    let installed = installed_with("SELECT 'people', count(*) FROM users;\n")?;
    let folder = Folder::new();
    let (copied, text) = run(command(installed.0.join("bin/books-copy"))
        .arg(&books.database.0)
        .arg(&folder.0));
    assert!(copied, "{text}");
    let totals = folder.totals();
    assert!(totals.starts_with("database size|"), "{totals}");
    assert_eq!(totals.lines().skip(1).collect::<Vec<_>>(), ["people|1"]);

    // The totals.sql of this version counts much more...
    let output = command(script("restore-check.sh")).arg(&folder.0).output()?;
    let text = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert!(text.contains("< people|1\n"), "{text}");
    assert!(text.contains("> rows public.users|1\n"), "{text}");
    assert!(
        text.ends_with("counted by another version of totals.sql, so differences may come from that.\n"),
        "{text}"
    );

    // Without it, nobody knows how the backup was counted...
    let unknown =
        "The folder has no totals.sql, so the check cannot tell whether another version counted this backup.\n";
    fs::remove_file(folder.0.join("totals.sql"))?;
    let output = command(script("restore-check.sh")).arg(&folder.0).output()?;
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout).starts_with(unknown),
        "{output:?}"
    );

    let folder = copy(&books.database);
    fs::remove_file(folder.0.join("totals.sql"))?;
    assert_eq!(restore_check(&folder), (true, format!("{unknown}Same\n")));
    Ok(())
}

#[laravel::test]
async fn a_copy_that_pg_dump_could_not_make_is_a_failure() -> laravel::Result<()> {
    let books = books().await?;
    let tools = Folder::new();
    stand_in(&tools, "pg_dump", "exit 1\n")?;
    let counted = tools.0.join("counted");
    let installed = installed_with(&format!("\\! touch '{}'\n", counted.display()))?;
    let folder = Folder::new();
    let (copied, text) = run(command(installed.0.join("bin/books-copy"))
        .env("PATH", path_with(&[&tools.0]))
        .arg(&books.database.0)
        .arg(&folder.0));
    assert!(!copied, "{text}");
    assert!(text.contains("pg_dump made no copy."), "{text}");
    assert!(!counted.exists(), "it counted without a copy");
    assert_eq!(fs::read_dir(&folder.0)?.count(), 0, "a part of a copy was kept");
    Ok(())
}

#[laravel::test]
async fn an_interrupted_check_leaves_no_database() -> laravel::Result<()> {
    // The check needs the roles that the migrations make...
    let _books = books().await?;
    let folder = Folder::new();
    for file in ["database.dump", "totals.txt"] {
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

/// What `books-keys` says, and the settings of the server after it, for a made-up backup.
fn carry(backup: &str, settings: &str) -> (bool, String, String) {
    let folder = Folder::new();
    let [from, to] = ["backup.env", "live.env"].map(|name| folder.0.join(name));
    fs::write(&from, backup).unwrap();
    fs::write(&to, settings).unwrap();
    fs::set_permissions(&to, fs::Permissions::from_mode(0o600)).unwrap();
    let (is_taken, mut said) = run(Command::new(script("bin/books-keys")).arg("check").arg(&from));
    if is_taken {
        let (is_carried, words) = run(Command::new(script("bin/books-keys")).arg("carry").arg(&from).arg(&to));
        assert!(is_carried, "{words}");
        said += &words;
    }
    assert_eq!(fs::metadata(&to).unwrap().permissions().mode() & 0o777, 0o600);
    (is_taken, said, fs::read_to_string(&to).unwrap())
}

/// The table "What a restore takes from the settings of a backup" of section 14 in `docs/plans/blueprint/steps/step-1.md`.
#[test]
fn a_restored_server_has_the_keys_of_its_phones() {
    const SERVER: &str = "APP_KEY=base64:new=\nDATABASE_URL=postgres://here\nWEB_PUSH_PUBLIC_KEY=new-public\n\
                          WEB_PUSH_PRIVATE_KEY=new-private\nWEB_PUSH_CONTACT=mailto:new@example.com\n";
    const OLD: &str = "APP_KEY=base64:old=\nAPP_PREVIOUS_KEYS=base64:older=\n";
    const OLD_PUSH: &str = "WEB_PUSH_PUBLIC_KEY=\"old-public\"\nWEB_PUSH_PRIVATE_KEY=old_private\nWEB_PUSH_CONTACT=mailto:help@example.com\n";
    const THERE: &str = "DATABASE_URL=postgres://there\n";
    let new_push = SERVER.split_once("here\n").unwrap().1;
    let here = "DATABASE_URL=postgres://here\n";
    for (backup, settings, expected) in [
        (
            format!("{OLD}{THERE}{OLD_PUSH}"),
            SERVER,
            format!("{here}{OLD}{OLD_PUSH}"),
        ),
        // A new server that never had push.
        (
            format!("{OLD}{THERE}{OLD_PUSH}"),
            here,
            format!("{here}{OLD}{OLD_PUSH}"),
        ),
        // A backup from before push, or while it was off.
        (format!("{OLD}{THERE}"), SERVER, format!("{here}{new_push}{OLD}")),
        (
            format!("{OLD}WEB_PUSH_PUBLIC_KEY=\n"),
            SERVER,
            format!("{here}{new_push}{OLD}"),
        ),
    ] {
        assert_eq!(carry(&backup, settings), (true, String::new(), expected));
    }
    for backup in [
        THERE.to_string(),
        "APP_KEY=\n".into(),
        "APP_KEY=$(a-secret)\n".into(),
        format!("{OLD}WEB_PUSH_PUBLIC_KEY=a\nWEB_PUSH_PRIVATE_KEY=a-secret;ls\n"),
        format!("{OLD}WEB_PUSH_PUBLIC_KEY=a\nWEB_PUSH_CONTACT=`a-secret`\n"),
    ] {
        let (is_taken, said, left) = carry(&backup, SERVER);
        assert!(!is_taken && !said.is_empty() && !said.contains("a-secret"), "{said}");
        assert_eq!(left, SERVER);
    }
}
