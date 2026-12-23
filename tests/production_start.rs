//! The README's production database logins work, and a runtime login that skips row-level security is refused.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use app::mail::EmailVerificationMailable;
use laravel::mail;
use laravel::str;
use laravel::testing::prelude::*;

#[path = "support/external_database.rs"]
mod external_database;
use external_database::raw_postgres as raw;

/// The README's `CREATE ROLE` and `GRANT` statements for `role`, for a login with another name and password.
fn documented_login_sql(role: &str, login: &str, password: &str) -> laravel::Result<String> {
    let readme = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/README.md"))?;
    let start = readme
        .find(&format!("CREATE ROLE {role}"))
        .ok_or_else(|| laravel::Error::msg(format!("README does not create the {role} login")))?;
    let sql = &readme[start..];
    Ok(sql[..sql.find("```").unwrap()]
        .replace(role, login)
        .replace("<strong-password>", password))
}

/// Creates the README's logins, named with `suffix`, and returns the values of `DATABASE_URL` and `ADMIN_DATABASE_URL`.
async fn create_documented_logins(suffix: &str, superuser_url: &str) -> laravel::Result<(String, String)> {
    let (_, host_and_database) = superuser_url.rsplit_once('@').unwrap();
    let (login, admin) = (format!("books_app_{suffix}"), format!("books_admin_{suffix}"));
    external_database::admin_execute(documented_login_sql("books_app", &login, "local-test")?).await?;
    external_database::admin_execute(documented_login_sql("books_admin", &admin, "local-test")?).await?;
    Ok((
        format!("postgres://{login}:local-test@{host_and_database}"),
        format!("postgres://{admin}:local-test@{host_and_database}"),
    ))
}

async fn drop_documented_logins(suffix: &str) -> laravel::Result<()> {
    external_database::admin_execute(format!("DROP ROLE IF EXISTS books_app_{suffix}, books_admin_{suffix}")).await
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

async fn start_failures(suffix: &str, superuser_url: &str) -> laravel::Result<Vec<String>> {
    let (login_url, admin_url) = create_documented_logins(suffix, superuser_url).await?;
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
        let (worked, text) = books(&login_url, &admin_url, arguments);
        if !worked {
            failures.push(format!("documented logins {arguments:?}: {text}"));
        }
    }

    let mut connection = raw::PgConnection::connect(&login_url).await?;
    for role in ["app_runtime", "app_assistant_readonly"] {
        let assumed = raw::query(format!("SET ROLE {role}")).execute(&mut connection).await;
        if let Err(error) = assumed {
            failures.push(format!("SET ROLE {role}: {}", raw::reason(&error)));
        }
        raw::query("RESET ROLE").execute(&mut connection).await?;
    }
    Ok(failures)
}

#[laravel::test]
async fn production_runs_with_the_documented_logins_and_refuses_a_superuser() -> laravel::Result<()> {
    let (_app, database) = external_database::migrated_app("production_start").await?;
    let suffix = str::uuid().simple().to_string();
    let failures = start_failures(&suffix, &external_database::database_url(&database)?).await;

    external_database::drop_database(database).await?;
    drop_documented_logins(&suffix).await?;
    let failures = failures?;
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

/// Signs up, confirms the email, creates a workspace and opens it, and returns the status of each response.
async fn open_a_first_workspace(app: &Application) -> [u16; 4] {
    app.scope(async || {
        let mail = mail::fake();
        let registered = app
            .post("/auth/register")
            .json(json!({
                "name": "Workspace Owner",
                "email": "founder@books.test",
                "password": "password123",
                "password_confirmation": "password123"
            }))
            .await;
        let sent = mail.sent::<EmailVerificationMailable>();
        let confirmed = app
            .post("/verify-email")
            .with_cookies_from(&registered)
            .json(json!({ "code": sent.first().map(|email| &email.mailable().code) }))
            .await;
        let created = app
            .post("/workspaces")
            .with_cookies_from(&registered)
            .json(json!({ "name": "First Workspace", "slug": "first-workspace" }))
            .await;
        let opened = app.get("/w/first-workspace").with_cookies_from(&registered).await;
        [registered, confirmed, created, opened].map(|response| response.status().as_u16())
    })
    .await
}

/// Renames the workspace in admin work that then fails, and returns the name the workspace has afterwards.
async fn name_after_failed_admin_work(app: &Application) -> laravel::Result<Option<String>> {
    app.scope(async || {
        let failed: laravel::Result<()> = app::tenancy::with_admin_context(async || {
            laravel::db::query!("UPDATE workspaces SET name = 'Half saved' WHERE slug = 'first-workspace'")
                .update()
                .await?;
            Err(laravel::Error::msg("the rest of the work failed"))
        })
        .await;
        if failed.is_ok() {
            return Err(laravel::Error::msg("failed admin work was reported as a success"));
        }

        app::tenancy::with_admin_context(async || {
            laravel::db::query!("SELECT name FROM workspaces WHERE slug = 'first-workspace'")
                .scalar()
                .await
        })
        .await
    })
    .await
}

/// Uses the app with the README's logins, and returns the results of the two helpers above.
async fn use_documented_logins(suffix: &str, superuser_url: &str) -> laravel::Result<([u16; 4], Option<String>)> {
    let (login_url, admin_url) = create_documented_logins(suffix, superuser_url).await?;
    let app = app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("DATABASE_URL", login_url), ("ADMIN_DATABASE_URL", admin_url)])
        .create();
    let statuses = open_a_first_workspace(&app).await;
    Ok((statuses, name_after_failed_admin_work(&app).await?))
}

#[laravel::test]
async fn the_documented_logins_create_and_open_a_workspace() -> laravel::Result<()> {
    let (_app, database) = external_database::migrated_app("documented_logins").await?;
    let suffix = str::uuid().simple().to_string();
    let outcome = use_documented_logins(&suffix, &external_database::database_url(&database)?).await;

    external_database::drop_database(database).await?;
    drop_documented_logins(&suffix).await?;
    let (statuses, name) = outcome?;
    assert_eq!(statuses, [201, 200, 201, 200], "sign up, confirm, create and open");
    assert_eq!(
        name.as_deref(),
        Some("First Workspace"),
        "failed admin work is rolled back"
    );
    Ok(())
}
