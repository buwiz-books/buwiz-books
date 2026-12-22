//! The README's production database login works, and a login that skips row-level security is refused.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use laravel::db::sqlx::{self, Connection as _};
use laravel::str;

#[path = "support/external_database.rs"]
mod external_database;

/// The README's `CREATE ROLE` and `GRANT` statements, for a login with another name and password.
fn documented_login_sql(login: &str, password: &str) -> String {
    let readme = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/README.md")).unwrap();
    let start = readme
        .find("CREATE ROLE books_app")
        .expect("README creates the books_app login");
    let sql = &readme[start..];
    sql[..sql.find("```").unwrap()]
        .replace("books_app", login)
        .replace("<strong-password>", password)
}

/// Runs the built app in production, and stops it if it is still running after a minute.
fn books(database_url: &str, admin_url: &str, arguments: &[&str]) -> (bool, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_books"))
        .args(arguments)
        .envs([
            ("APP_ENV", "production"),
            ("APP_DEBUG", "false"),
            ("APP_KEY", "base64:MDEyMzQ1Njc4OTAxMjM0NTY3ODkwMTIzNDU2Nzg5MDE="),
            ("BROADCAST_CONNECTION", "log"),
            ("CACHE_STORE", "database"),
            ("DATABASE_URL", database_url),
            ("ADMIN_DATABASE_URL", admin_url),
            ("DB_CONNECTION", "postgres"),
            ("MAIL_MAILER", "log"),
            ("OTEL_SDK_DISABLED", "true"),
            ("QUEUE_CONNECTION", "database"),
            ("SESSION_DRIVER", "database"),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while child.try_wait().unwrap().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let output = child.wait_with_output().unwrap();
    let text = [output.stdout, output.stderr].concat();
    (output.status.success(), String::from_utf8_lossy(&text).into_owned())
}

async fn start_failures(login: &str, superuser_url: &str) -> laravel::Result<Vec<String>> {
    external_database::admin_execute(documented_login_sql(login, "local-test")).await?;
    let (_, host_and_database) = superuser_url.rsplit_once('@').unwrap();
    let login_url = format!("postgres://{login}:local-test@{host_and_database}");
    let drain = [
        "queue:work",
        "--queue",
        "webhooks,proposals,ingestion,default,ai",
        "--stop-when-empty",
    ];

    let mut failures = Vec::new();
    for arguments in [&drain[..], &["schedule:run"], &["serve", "--port", "0"], &[]] {
        let (started, text) = books(superuser_url, superuser_url, arguments);
        if started || !text.contains("superuser or has BYPASSRLS") {
            failures.push(format!("superuser {arguments:?}: {text}"));
        }
    }
    let (migrated, text) = books(superuser_url, superuser_url, &["migrate", "--force"]);
    if !migrated {
        failures.push(format!("migrate: {text}"));
    }
    for arguments in [&drain[..], &["schedule:run"]] {
        let (worked, text) = books(&login_url, superuser_url, arguments);
        if !worked {
            failures.push(format!("documented login {arguments:?}: {text}"));
        }
    }

    let mut connection = sqlx::postgres::PgConnection::connect(&login_url).await?;
    for role in ["app_runtime", "app_assistant_readonly"] {
        let assumed = sqlx::query(sqlx::AssertSqlSafe(format!("SET ROLE {role}")))
            .execute(&mut connection)
            .await;
        if let Err(error) = assumed {
            failures.push(format!("SET ROLE {role}: {error}"));
        }
        sqlx::query("RESET ROLE").execute(&mut connection).await?;
    }
    Ok(failures)
}

#[laravel::test]
async fn production_runs_with_the_documented_login_and_refuses_a_superuser() -> laravel::Result<()> {
    let (_app, database) = external_database::migrated_app("production_start").await?;
    let login = format!("books_app_{}", str::uuid().simple());
    let failures = start_failures(&login, &external_database::database_url(&database)?).await;

    external_database::drop_database(database).await?;
    external_database::admin_execute(format!("DROP ROLE IF EXISTS {login}")).await?;
    let failures = failures?;
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}
