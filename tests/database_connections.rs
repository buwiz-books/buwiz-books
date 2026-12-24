//! The app reads dates the way it writes them, whatever date format the PostgreSQL server is set to.

use laravel::db;
use laravel::str;

#[path = "support/external_database.rs"]
mod external_database;

async fn date_as_text(connection: &'static str) -> laravel::Result<Option<String>> {
    db::using_connection(connection, async {
        db::query!("SELECT '2026-03-04'::date::text").scalar().await
    })
    .await
}

#[laravel::test]
async fn every_connection_uses_iso_dates_on_a_server_that_does_not() -> laravel::Result<()> {
    let database = format!("date_format_{}", str::uuid().simple());
    external_database::admin_execute(format!("CREATE DATABASE {database}")).await?;
    external_database::admin_execute(format!("ALTER DATABASE {database} SET datestyle = 'SQL, DMY'")).await?;
    let url = external_database::database_url(&database)?;
    let admin_url = format!("{url}?application_name=admin");
    let app = app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("DATABASE_URL", url), ("ADMIN_DATABASE_URL", admin_url)])
        .create();

    let dates = app
        .scope(async || Ok::<_, laravel::Error>([date_as_text("postgres").await?, date_as_text("admin").await?]))
        .await;

    external_database::drop_database(database).await?;
    let iso = Some("2026-03-04".to_string());
    assert_eq!(dates?, [iso.clone(), iso]);
    Ok(())
}
