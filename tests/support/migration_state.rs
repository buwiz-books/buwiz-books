use laravel::db;
use laravel::str::Uuid;

/// Puts the workspace in a migration state without the migration that leads to it.
pub async fn set_migration_state(workspace_id: Uuid, mode: &str, write_policy: Option<&str>) -> laravel::Result<()> {
    let system = match mode {
        "normal" | "books_authoritative" => "books",
        _ => "quickbooks_online",
    };
    db::query!("ALTER TABLE workspace_migration_states DISABLE TRIGGER USER")
        .statement()
        .await?;
    db::query!(
        "UPDATE workspace_migration_states
         SET current_authoritative_system = {system}, migration_interaction_mode = {mode},
             parallel_run_write_policy = {write_policy}
         WHERE workspace_id = {workspace_id}"
    )
    .update()
    .await?;
    db::query!("ALTER TABLE workspace_migration_states ENABLE TRIGGER USER")
        .statement()
        .await?;
    Ok(())
}
