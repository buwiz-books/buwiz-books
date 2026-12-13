use laravel::db;
use laravel::http::StatusCode;
use laravel::str::Uuid;

/// Capability token for migration-owned production writes. The type is visible so accounting
/// services can require it, but its constructor is scoped to the migration module tree; HTTP
/// handlers and ordinary operational writers cannot issue one.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MigrationProductionWriteAuthority(());

impl MigrationProductionWriteAuthority {
    pub(super) fn issue() -> Self {
        Self(())
    }
}

/// Operational writes are frozen once migration control begins and remain frozen through the
/// hard-read-only shadow/cutover states. Migration-owned writes use explicit capability-token
/// service paths rather than weakening this workspace-wide guard.
pub(crate) async fn assert_operational_write_allowed(workspace_id: Uuid) -> laravel::Result<()> {
    let state: Option<(String, Option<String>)> = db::query!(
        "SELECT migration_interaction_mode, parallel_run_write_policy
         FROM workspace_migration_states
         WHERE workspace_id = {workspace_id}
         FOR SHARE"
    )
    .select_one_as()
    .await?;
    let Some((mode, write_policy)) = state else {
        return Err(laravel::Error::msg("workspace migration state missing"));
    };
    let hard_read_only_shadow =
        mode == "quickbooks_authoritative_shadow" && write_policy.as_deref() == Some("hard_read_only");
    if matches!(mode.as_str(), "migration_trial" | "cutover_frozen") || hard_read_only_shadow {
        return Err(laravel::abort_with(
            StatusCode::CONFLICT,
            "operational writes are hard-blocked while the workspace is a QuickBooks migration trial, hard-read-only shadow, or cutover freeze",
        ));
    }
    Ok(())
}
