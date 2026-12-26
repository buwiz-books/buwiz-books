use laravel::db::{self, DatabaseError};
use laravel::str::{self, Uuid};

use crate::ai::errors::AiError;
use crate::tenancy::with_admin_context;

#[derive(db::FromRow)]
struct LimitsRow {
    requests_left: Option<i64>,
    over_spend: bool,
}

/// The reservation of one call to one model. The row is committed before the provider call so concurrent
/// calls of a workspace cannot both pass a monthly-cap check before either is counted.
pub struct Reservation<'a> {
    pub workspace_id: Uuid,
    pub user_id: Option<i64>,
    pub task: &'a str,
    pub capability: &'a str,
    pub connection_id: Uuid,
    pub model_id: Uuid,
    /// Tells apart the versions of our own prompt. It never covers what a user wrote.
    pub prompt_fingerprint: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReservationOutcome {
    Reserved {
        invocation_id: Uuid,
        /// How often this call may be sent before the workspace reaches its request cap.
        requests_left: Option<u32>,
    },
    Rejected(Uuid),
    /// The model or its connection was deleted after the caller read it.
    ModelGone,
    /// Another transaction held the workspace for longer than `LOCK_WAIT`.
    Busy,
}

/// How long a reservation waits for a lock. A normal reservation holds the `ai-usage` token for a few milliseconds.
const LOCK_WAIT: &str = "3s";

fn waited_too_long(error: &laravel::Error) -> bool {
    error
        .downcast_ref::<DatabaseError>()
        .and_then(DatabaseError::as_server_error)
        .is_some_and(|error| error.code.as_deref() == Some("55P03"))
}

/// Atomically reserves one call, or records a rejected invocation when this calendar month's usage
/// is already at the workspace's request cap or dollar budget. The cap counts HTTP requests, so
/// a call that was sent three times uses three.
///
/// Reservations of one workspace wait for each other with the `ai-usage` token, only for the short
/// count-and-insert transaction. They do not lock the workspace row, so an import that holds it does not hold
/// them up. Provider calls happen after that transaction commits; a `reserved` row left behind by cancellation or process
/// failure remains counted, because recovery cannot prove the provider was not called.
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
    let prompt_fingerprint = reservation.prompt_fingerprint.map(str::to_string);

    let outcome = with_admin_context(async move || {
        db::query!("SELECT set_config('lock_timeout', {LOCK_WAIT}, true)")
            .statement()
            .await?;
        // The deletion of a connection locks the connection, then its models, then the workspace. The same
        // order here keeps the two from waiting for each other.
        let kind: Option<String> = db::query!(
            "SELECT kind FROM ai_connections
             WHERE workspace_id = {workspace_id} AND id = {connection_id} AND revoked_at IS NULL
             FOR KEY SHARE"
        )
        .scalar()
        .await?;
        let model_name: Option<String> = db::query!(
            "SELECT model_id FROM ai_models
             WHERE workspace_id = {workspace_id} AND id = {model_id}
             FOR KEY SHARE"
        )
        .scalar()
        .await?;
        let (Some(kind), Some(model_name)) = (kind, model_name) else {
            return Ok(ReservationOutcome::ModelGone);
        };
        let lock_key = format!("ai-usage:{workspace_id}");
        db::query!("SELECT pg_advisory_xact_lock(hashtextextended({lock_key}, 0))")
            .statement()
            .await?;
        let reserved_at: String = db::query!("SELECT clock_timestamp()::text")
            .scalar()
            .await?
            .ok_or_else(|| laravel::Error::msg("database clock missing"))?;

        let limits: Option<LimitsRow> = db::query!(
            "SELECT
                 w.ai_monthly_request_cap - usage.requests AS requests_left,
                 COALESCE(w.ai_monthly_budget_usd <= usage.spend, false) AS over_spend
             FROM workspaces w
             CROSS JOIN LATERAL (
                 SELECT COALESCE(SUM(http_attempts), 0)::bigint AS requests, COALESCE(SUM(cost_usd), 0) AS spend
                 FROM ai_invocations i
                 WHERE i.workspace_id = w.id
                   AND i.status <> 'rejected'
                   AND i.created_at >= date_trunc('month', {reserved_at}::timestamptz)
             ) usage
             WHERE w.id = {workspace_id}"
        )
        .select_one_as()
        .await?;

        let requests_left = limits.as_ref().and_then(|limits| limits.requests_left);
        let rejected = requests_left.is_some_and(|left| left <= 0) || limits.is_some_and(|limits| limits.over_spend);
        let status = if rejected { "rejected" } else { "reserved" };
        let error_class = rejected.then(|| AiError::Budget.class().to_string());
        let latency_ms = rejected.then_some(0);
        let http_attempts = i32::from(!rejected);

        db::query!(
            "INSERT INTO ai_invocations
                 (id, workspace_id, user_id, task, capability, connection_id, model_id, provider_kind, model_name,
                  prompt_fingerprint, status, error_class, http_attempts, latency_ms, created_at)
             VALUES ({id}, {workspace_id}, {user_id}, {task}, {capability}, {connection_id}, {model_id}, {kind},
                     {model_name}, {prompt_fingerprint}, {status}, {error_class}, {http_attempts}, {latency_ms},
                     {reserved_at}::timestamptz)"
        )
        .insert()
        .await?;

        Ok(if rejected {
            ReservationOutcome::Rejected(id)
        } else {
            ReservationOutcome::Reserved {
                invocation_id: id,
                requests_left: requests_left.map(|left| u32::try_from(left).unwrap_or(u32::MAX)),
            }
        })
    })
    .await;
    match outcome {
        Err(error) if waited_too_long(&error) => Ok(ReservationOutcome::Busy),
        outcome => outcome,
    }
}

/// The final outcome of one reserved call.
#[derive(Clone, Copy)]
pub struct Finalization<'a> {
    pub invocation_id: Uuid,
    pub workspace_id: Uuid,
    pub error: Option<&'a AiError>,
    /// How many HTTP requests were sent. A call that failed before the first one is not counted.
    pub http_attempts: u32,
    pub tokens_in: Option<i32>,
    pub tokens_out: Option<i32>,
    pub latency_ms: i32,
}

#[derive(db::FromRow)]
struct FinalizedRow {
    status: String,
    error_class: Option<String>,
    http_attempts: i32,
    tokens_in: Option<i32>,
    tokens_out: Option<i32>,
    latency_ms: Option<i32>,
}

/// Finalizes the reservation's single telemetry row in place. Replaying the exact same
/// finalization is idempotent. The cost stays NULL, which means unknown, unless the provider
/// reported both token counts and the model has both prices.
pub async fn finalize(finalization: Finalization<'_>) -> laravel::Result<Uuid> {
    let Finalization {
        invocation_id,
        workspace_id,
        tokens_in,
        tokens_out,
        latency_ms,
        ..
    } = finalization;
    let http_attempts = i32::try_from(finalization.http_attempts).unwrap_or(i32::MAX);
    let status = match finalization.error {
        None => "ok",
        Some(_) if http_attempts == 0 => "rejected",
        Some(_) => "error",
    }
    .to_string();
    let error_class = finalization.error.map(|error| error.class().to_string());

    with_admin_context(async move || {
        let updated: Option<Uuid> = db::query!(
            "UPDATE ai_invocations
             SET status = {status},
                 error_class = {error_class},
                 http_attempts = {http_attempts},
                 tokens_in = {tokens_in},
                 tokens_out = {tokens_out},
                 cost_usd = (SELECT ({tokens_in}::numeric * m.input_price_per_mtok
                                   + {tokens_out}::numeric * m.output_price_per_mtok) / 1000000
                             FROM ai_models m
                             WHERE m.id = ai_invocations.model_id
                               AND m.workspace_id = {workspace_id}),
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
            "SELECT status, error_class, http_attempts, tokens_in, tokens_out, latency_ms
             FROM ai_invocations
             WHERE id = {invocation_id} AND workspace_id = {workspace_id}"
        )
        .select_one_as()
        .await?;
        let same_finalization = existing.is_some_and(|row| {
            row.status != "reserved"
                && row.status == status
                && row.error_class == error_class
                && row.http_attempts == http_attempts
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

/// Closes the calls whose process stopped before it saved the outcome. They still count, because
/// the provider may have done the work. No call runs for an hour.
pub async fn close_abandoned() -> laravel::Result<()> {
    with_admin_context(async || {
        db::query!(
            "UPDATE ai_invocations SET status = 'error', error_class = 'abandoned'
             WHERE status = 'reserved' AND created_at < now() - INTERVAL '1 hour'"
        )
        .update()
        .await?;
        Ok(())
    })
    .await
}

/// Whether the workspace has a money limit, so that a model needs both token prices. Reads in the
/// caller's transaction.
pub async fn has_money_limit(workspace_id: Uuid) -> laravel::Result<bool> {
    let limited: Option<bool> =
        db::query!("SELECT ai_monthly_budget_usd IS NOT NULL FROM workspaces WHERE id = {workspace_id}")
            .scalar()
            .await?;
    Ok(limited.unwrap_or(false))
}

#[derive(db::FromRow, serde::Serialize)]
pub struct MonthUsage {
    pub requests: i64,
    pub known_cost_usd: String,
    pub calls_without_cost: i64,
}

/// What the monthly limits count so far. Reads in the caller's transaction.
pub async fn this_month(workspace_id: Uuid) -> laravel::Result<MonthUsage> {
    let usage: Option<MonthUsage> = db::query!(
        "SELECT COALESCE(SUM(http_attempts), 0)::bigint AS requests,
                COALESCE(SUM(cost_usd), 0)::text AS known_cost_usd,
                COUNT(*) FILTER (WHERE cost_usd IS NULL) AS calls_without_cost
         FROM ai_invocations
         WHERE workspace_id = {workspace_id}
           AND status <> 'rejected'
           AND created_at >= date_trunc('month', now())"
    )
    .select_one_as()
    .await?;
    usage.ok_or_else(|| laravel::Error::msg("AI usage missing"))
}
