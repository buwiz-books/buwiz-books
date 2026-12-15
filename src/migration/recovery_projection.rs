use laravel::db;
use laravel::str::Uuid;
use serde_json::Value;

pub(crate) struct ExceptionRecoveryProjection {
    pub(crate) acceptance_eligibility: Value,
    pub(crate) resolution_candidates: Value,
}

#[derive(db::FromRow)]
struct ExceptionRecoveryProjectionRow {
    acceptance_eligibility: Value,
    resolution_candidates: Value,
}

pub(crate) async fn load_exception_recovery_projection(
    workspace_id: Uuid,
    exception_id: Uuid,
    linked_exact_evidence: &Value,
) -> laravel::Result<ExceptionRecoveryProjection> {
    let row: ExceptionRecoveryProjectionRow = db::query!(
        "SELECT migration_parallel_acceptance_eligibility_projection(
                    {workspace_id}, {exception_id}, {linked_exact_evidence}::jsonb
                ) AS acceptance_eligibility,
                migration_parallel_resolution_candidates_projection(
                    {workspace_id}, {exception_id}
                ) AS resolution_candidates"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("parallel recovery projection missing"))?;

    Ok(ExceptionRecoveryProjection {
        acceptance_eligibility: row.acceptance_eligibility,
        resolution_candidates: row.resolution_candidates,
    })
}
