use laravel::config::database::{ConnectionConfig, Database};
use laravel::config::{self, Env};
use laravel::db::SqlStr;

#[config::section]
fn database(env: &Env) -> Database {
    let mut database = Database::from_env(env);
    let default_url = env
        .get("DATABASE_URL")
        .unwrap_or_else(|| "postgres://postgres@127.0.0.1/laravel".to_string());
    let admin_url = env
        .get::<String>("ADMIN_DATABASE_URL")
        .filter(|admin_url| *admin_url != default_url);

    database.add_connection("postgres", ConnectionConfig::new(default_url));
    if let Some(admin_url) = admin_url {
        database.add_connection("admin", ConnectionConfig::new(admin_url));
    }
    database.apply_env(env);

    // Some of our SQL functions hash and sort dates as text, so the server's own date format must not matter.
    for connection in database.connections.values_mut() {
        connection
            .init_sql
            .push(SqlStr::from_static("SET datestyle = 'ISO, MDY'"));
    }

    database
}
