use laravel::db;
use laravel::str::{self, Uuid};

use crate::ai::errors::AiError;
use crate::tenancy::with_admin_context;

#[derive(db::FromRow)]
struct BudgetRow {
    over_requests: bool,
    over_spend: bool,
}

/// One provider attempt reservation. The row is committed before the provider call so concurrent
/// workspaces cannot both pass a monthly-cap check before either attempt is counted.
pub struct Reservation<'a> {
    pub workspace_id: Uuid,
    pub user_id: Option<i64>,
    pub task: &'a str,
    pub capability: &'a str,
    pub connection_id: Option<Uuid>,
    pub model_id: Option<Uuid>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReservationOutcome {
    Reserved(Uuid),
    Rejected(Uuid),
}

/// Atomically reserves one monthly request slot, or records a rejected invocation when this
/// calendar month's usage is already at the workspace's request cap or dollar budget.
///
/// The workspace row is locked only for the short count-and-insert transaction. Provider calls
/// happen after that transaction commits; a `reserved` row left behind by cancellation or process
/// failure remains counted because existing usage semantics count every non-rejected provider
/// attempt, including provider errors, and crash recovery cannot prove the provider was not called.
pub async fn reserve(reservation: Reservation<'_>) -> laravel::Result<ReservationOutcome> {
    let id = str::uuid();
    let Reservation {
        workspace_id,
        user_id,
        connection_id,
        model_id,
        ..
    } = reservation;
    let task = reservation.task.to_string();
    let capability = reservation.capability.to_string();

    with_admin_context(async move || {
        let _workspace: Option<Uuid> = db::query!("SELECT id FROM workspaces WHERE id = {workspace_id} FOR UPDATE")
            .scalar()
            .await?;
        let reserved_at: String = db::query!("SELECT clock_timestamp()::text")
            .scalar()
            .await?
            .ok_or_else(|| laravel::Error::msg("database clock missing"))?;

        let row: Option<BudgetRow> = db::query!(
            "SELECT
                 COALESCE(w.ai_monthly_request_cap <= usage.requests, false) AS over_requests,
                 COALESCE(w.ai_monthly_budget_usd <= usage.spend, false) AS over_spend
             FROM workspaces w
             CROSS JOIN LATERAL (
                 SELECT COUNT(*)::bigint AS requests, COALESCE(SUM(cost_usd), 0) AS spend
                 FROM ai_invocations i
                 WHERE i.workspace_id = w.id
                   AND i.status <> 'rejected'
                   AND i.created_at >= date_trunc('month', {reserved_at}::timestamptz)
             ) usage
             WHERE w.id = {workspace_id}"
        )
        .select_one_as()
        .await?;

        let rejected = row.is_some_and(|row| row.over_requests || row.over_spend);
        let status = if rejected { "rejected" } else { "reserved" };
        let error_class = rejected.then(|| AiError::Budget.class().to_string());
        let latency_ms = rejected.then_some(0);

        db::query!(
            "INSERT INTO ai_invocations
                 (id, workspace_id, user_id, task, capability, connection_id, model_id, status,
                  error_class, tokens_in, tokens_out, cost_usd, latency_ms, created_at)
             VALUES ({id}, {workspace_id}, {user_id}, {task}, {capability}, {connection_id}, {model_id},
                     {status}, {error_class}, NULL, NULL, NULL, {latency_ms}, {reserved_at}::timestamptz)"
        )
        .insert()
        .await?;

        Ok(if rejected {
            ReservationOutcome::Rejected(id)
        } else {
            ReservationOutcome::Reserved(id)
        })
    })
    .await
}

/// The final outcome of one reserved provider attempt.
#[derive(Clone, Copy)]
pub struct Finalization<'a> {
    pub invocation_id: Uuid,
    pub workspace_id: Uuid,
    pub error: Option<&'a AiError>,
    pub tokens_in: Option<i32>,
    pub tokens_out: Option<i32>,
    pub latency_ms: i32,
}

#[derive(db::FromRow)]
struct FinalizedRow {
    status: String,
    error_class: Option<String>,
    tokens_in: Option<i32>,
    tokens_out: Option<i32>,
    latency_ms: Option<i32>,
}

/// Finalizes the reservation's single telemetry row in place. Replaying the exact same
/// finalization is idempotent; retrying the provider must reserve a new row because it is a new
/// potentially billable provider attempt.
pub async fn finalize(finalization: Finalization<'_>) -> laravel::Result<Uuid> {
    let Finalization {
        invocation_id,
        workspace_id,
        tokens_in,
        tokens_out,
        latency_ms,
        ..
    } = finalization;
    let status = match finalization.error {
        None => "ok",
        Some(AiError::Budget | AiError::Unconfigured(_) | AiError::TurnedOff) => "rejected",
        Some(_) => "error",
    }
    .to_string();
    let error_class = finalization.error.map(|error| error.class().to_string());

    with_admin_context(async move || {
        let updated: Option<Uuid> = db::query!(
            "UPDATE ai_invocations
             SET status = {status},
                 error_class = {error_class},
                 tokens_in = {tokens_in},
                 tokens_out = {tokens_out},
                 cost_usd = (SELECT (COALESCE({tokens_in}::numeric * m.input_price_per_mtok, 0)
                                   + COALESCE({tokens_out}::numeric * m.output_price_per_mtok, 0)) / 1000000
                             FROM ai_models m
                             WHERE m.id = ai_invocations.model_id
                               AND m.workspace_id = {workspace_id}
                               AND (m.input_price_per_mtok IS NOT NULL OR m.output_price_per_mtok IS NOT NULL)),
                 latency_ms = {latency_ms}
             WHERE id = {invocation_id}
               AND workspace_id = {workspace_id}
               AND status = 'reserved'
             RETURNING id"
        )
        .scalar()
        .await?;
        if updated.is_some() {
            return Ok(invocation_id);
        }

        let existing: Option<FinalizedRow> = db::query!(
            "SELECT status, error_class, tokens_in, tokens_out, latency_ms
             FROM ai_invocations
             WHERE id = {invocation_id} AND workspace_id = {workspace_id}"
        )
        .select_one_as()
        .await?;
        let same_finalization = existing.is_some_and(|row| {
            row.status != "reserved"
                && row.status == status
                && row.error_class == error_class
                && row.tokens_in == tokens_in
                && row.tokens_out == tokens_out
                && row.latency_ms == Some(latency_ms)
        });
        if same_finalization {
            return Ok(invocation_id);
        }

        Err(laravel::Error::msg(
            "AI invocation reservation is missing or already finalized with a different outcome",
        ))
    })
    .await
}
