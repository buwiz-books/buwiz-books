#![allow(dead_code)]

use laravel::foundation::Application;
use laravel::str;
use laravel::testing::MakesConsoleRequests;

pub mod raw_postgres;
use raw_postgres::{PgConnection, query_scalar};

pub async fn admin_execute(sql: String) -> laravel::Result<()> {
    let base_url =
        std::env::var("DATABASE_URL").unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1/laravel".into());
    let (prefix, _) = base_url
        .rsplit_once('/')
        .ok_or_else(|| laravel::Error::msg("DATABASE_URL does not name a database"))?;
    let admin_url = format!("{prefix}/postgres");
    let mut connection = raw_postgres::PgConnection::connect(&admin_url).await?;
    connection.batch(&sql).await?;
    Ok(())
}

pub fn database_url(database: &str) -> laravel::Result<String> {
    let base_url =
        std::env::var("DATABASE_URL").unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1/laravel".into());
    let (prefix, _) = base_url
        .rsplit_once('/')
        .ok_or_else(|| laravel::Error::msg("DATABASE_URL does not name a database"))?;
    Ok(format!("{prefix}/{database}"))
}

pub async fn migrated_app(database_prefix: &str) -> laravel::Result<(Application, String)> {
    let database = format!("{database_prefix}_{}", str::uuid().simple());
    admin_execute(format!("CREATE DATABASE {database}")).await?;
    let url = database_url(&database)?;
    let external_app = app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("DATABASE_URL", url.clone()),
            ("ADMIN_DATABASE_URL", url),
            ("BOOKS_QUICKBOOKS_MIGRATION", "true".into()),
        ])
        .create();
    external_app.command("migrate").await.assert_successful();
    Ok((external_app, database))
}

pub async fn drop_database(database: String) -> laravel::Result<()> {
    admin_execute(format!("DROP DATABASE IF EXISTS {database} WITH (FORCE)")).await
}

/// Runs `last_words` in the colleague's open transaction and commits it, once `count` requests wait for a lock.
/// Without them it ends the transaction, so that a request that comes late does not wait for it.
pub async fn finish_once_waited_for(colleague: &mut PgConnection, count: i64, last_words: &str) -> laravel::Result<()> {
    for _ in 0..1500 {
        // A transaction keeps seeing the connections of its first look, unless it clears them.
        colleague.batch("SELECT pg_stat_clear_snapshot()").await?;
        let waiting: i64 = query_scalar(
            "SELECT COUNT(*) FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_one(colleague)
        .await?;
        if waiting == count {
            colleague.batch(last_words).await?;
            return Ok(colleague.batch("COMMIT").await?);
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    colleague.batch("ROLLBACK").await?;
    Err(laravel::Error::msg(
        "the requests never waited for the open transaction",
    ))
}
