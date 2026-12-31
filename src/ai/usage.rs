use laravel::db::{self, DatabaseError};
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};

use crate::ai::errors::AiError;
use crate::config::services::AiLimits;
use crate::tenancy::with_admin_context;

#[derive(db::FromRow)]
struct LimitsRow {
    requests_left: Option<i64>,
    over_spend: bool,
    over_day_alone: bool,
    over_day: bool,
    day_is_held: bool,
}

#[derive(db::FromRow)]
struct ReservedModel {
    name: String,
    estimated_cost: Option<Decimal>,
}

/// The most tokens that one request is expected to use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenEstimate {
    pub tokens_in: i64,
    pub tokens_out: i64,
}

impl TokenEstimate {
    const TOKENS_PER_PICTURE: usize = 25_000;

    /// Counts letters in bytes, because a letter outside the Latin alphabet takes more tokens.
    pub(crate) fn new(letters: usize, pictures: usize, longest_answer: usize) -> Self {
        let count = |tokens: usize| i64::try_from(tokens).unwrap_or(i64::MAX);
        Self {
            tokens_in: count(letters.div_ceil(3) + pictures * Self::TOKENS_PER_PICTURE),
            tokens_out: count(longest_answer),
        }
    }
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
    pub estimate: TokenEstimate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReservationOutcome {
    Reserved {
        invocation_id: Uuid,
        /// How often this call may be sent before the workspace reaches its request cap.
        requests_left: Option<u32>,
    },
    /// A limit is reached. The error says which one.
    Rejected(AiError),
    /// The model has no price for its tokens, so nobody can say what the call may cost.
    Unpriced,
    /// The model or its connection was deleted after the caller read it.
    ModelGone,
    /// Another transaction held the workspace for longer than `LOCK_WAIT`, or the estimates of calls in progress
    /// hold the money that this call needs. It can fit when they end.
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

/// The time zone in which the day of the workspace starts. Reads in the caller's transaction.
async fn day_zone(workspace_id: Uuid) -> laravel::Result<String> {
    let zone: Option<String> = db::query!("SELECT ai_day_zone(timezone) FROM workspaces WHERE id = {workspace_id}")
        .scalar()
        .await?;
    Ok(zone.unwrap_or_else(|| "UTC".to_string()))
}

/// Atomically reserves one call, or records a rejected invocation when this calendar month's usage
/// is already at the workspace's request cap or dollar budget. The cap counts HTTP requests, so
/// a call that was sent three times uses three.
///
/// It also rejects a call that could take the money of a day past one of three limits. A call counts with its
/// estimate until its real cost is known.
/// - The day of the workspace starts at its own midnight, or at midnight UTC when PostgreSQL does not know its
///   time zone. Its limit is the lowest of its own amount, `BOOKS_AI_BUSINESS_DAILY_MAX_USD` and the limit of the
///   server.
/// - In one UTC day a workspace reserves at most twice `BOOKS_AI_BUSINESS_DAILY_MAX_USD`, whatever its time zone
///   is. A UTC day touches at most two days of a workspace, so only a change of the time zone or calls that cost
///   more than their estimate reach this.
/// - The day of the server is the UTC day. Each workspace counts for it with at most that same amount, so the
///   prices and token counts of one workspace cannot use up what the others have left.
///
/// The answer is the limit only when the calls that ended leave no room. When only the estimates of calls in
/// progress are in the way, the answer is `Busy`.
///
/// A call whose estimate is 0 passes every check of money, also the one of the month.
/// A call that is larger than a whole limit gets an error of its own, because waiting for a day does not help.
///
/// Reservations of one workspace wait for each other with the `ai-usage` token, only for the short
/// count-and-insert transaction. They do not lock the workspace row, so an import that holds it does not hold
/// them up. Provider calls happen after that transaction commits; a `reserved` row left behind by cancellation or
/// process failure remains counted, because recovery cannot prove the provider was not called.
pub async fn reserve(reservation: Reservation<'_>) -> laravel::Result<ReservationOutcome> {
    let id = str::uuid();
    let Reservation {
        workspace_id,
        user_id,
        connection_id,
        model_id,
        estimate: TokenEstimate { tokens_in, tokens_out },
        ..
    } = reservation;
    let limits = laravel::config().section::<AiLimits>().clone();
    let (server_limit, business_max) = (limits.for_server(), limits.for_business());
    let server_day_max = limits.for_business_in_server_day();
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
        let model: Option<ReservedModel> = db::query!(
            "SELECT model_id AS name,
                    round(({tokens_in}::numeric * input_price_per_mtok
                         + {tokens_out}::numeric * output_price_per_mtok) / 1000000, 8) AS estimated_cost
             FROM ai_models
             WHERE workspace_id = {workspace_id} AND id = {model_id}
             FOR KEY SHARE"
        )
        .select_one_as()
        .await?;
        let (Some(kind), Some(model)) = (kind, model) else {
            return Ok(ReservationOutcome::ModelGone);
        };
        let ReservedModel {
            name: model_name,
            estimated_cost: Some(estimated_cost),
        } = model
        else {
            return Ok(ReservationOutcome::Unpriced);
        };
        let lock_key = format!("ai-usage:{workspace_id}");
        db::query!("SELECT pg_advisory_xact_lock(hashtextextended({lock_key}, 0))")
            .statement()
            .await?;
        let reserved_at: String = db::query!("SELECT clock_timestamp()::text")
            .scalar()
            .await?
            .ok_or_else(|| laravel::Error::msg("database clock missing"))?;
        let zone = day_zone(workspace_id).await?;

        let limits: Option<LimitsRow> = db::query!(
            "SELECT
                 w.ai_monthly_request_cap - usage.requests AS requests_left,
                 {estimated_cost}::numeric > 0 AND COALESCE(w.ai_monthly_budget_usd <= usage.spend, false) AS over_spend,
                 {estimated_cost}::numeric > w.ai_daily_budget_usd AS over_day_alone,
                 {estimated_cost}::numeric > 0 AND (
                     today.ended + {estimated_cost}::numeric > LEAST(w.ai_daily_budget_usd, {business_max}::numeric)
                     OR server_day.ended + {estimated_cost}::numeric > {server_day_max}::numeric
                 ) AS over_day,
                 {estimated_cost}::numeric > 0 AND (
                     today.spend + {estimated_cost}::numeric > LEAST(w.ai_daily_budget_usd, {business_max}::numeric)
                     OR server_day.spend + {estimated_cost}::numeric > {server_day_max}::numeric
                 ) AS day_is_held
             FROM workspaces w
             CROSS JOIN LATERAL (
                 SELECT COALESCE(SUM(http_attempts), 0)::bigint AS requests, COALESCE(SUM(cost_usd), 0) AS spend
                 FROM ai_invocations i
                 WHERE i.workspace_id = w.id
                   AND i.status <> 'rejected'
                   AND i.created_at >= date_trunc('month', {reserved_at}::timestamptz)
             ) usage
             CROSS JOIN LATERAL (
                 SELECT COALESCE(SUM(day_cost_usd), 0) AS spend,
                        COALESCE(SUM(day_cost_usd) FILTER (WHERE status <> 'reserved'), 0) AS ended
                 FROM ai_invocations i
                 WHERE i.workspace_id = w.id
                   AND i.status <> 'rejected'
                   AND i.created_at >= date_trunc('day', {reserved_at}::timestamptz, {zone})
             ) today
             CROSS JOIN LATERAL (
                 SELECT COALESCE(SUM(day_cost_usd), 0) AS spend,
                        COALESCE(SUM(day_cost_usd) FILTER (WHERE status <> 'reserved'), 0) AS ended
                 FROM ai_invocations i
                 WHERE i.workspace_id = w.id
                   AND i.status <> 'rejected'
                   AND i.created_at >= date_trunc('day', {reserved_at}::timestamptz, 'UTC')
             ) server_day
             WHERE w.id = {workspace_id}"
        )
        .select_one_as()
        .await?;

        let requests_left = limits.as_ref().and_then(|limits| limits.requests_left);
        let day_is_held = limits.as_ref().is_some_and(|limits| limits.day_is_held);
        let reached = match limits {
            Some(limits) if limits.over_spend || requests_left.is_some_and(|left| left <= 0) => Some(AiError::Budget),
            _ if estimated_cost > business_max => Some(AiError::OverServerLimit),
            Some(limits) if limits.over_day_alone => Some(AiError::OverDailyLimit),
            Some(limits) if limits.over_day => Some(AiError::DailyLimit),
            _ => None,
        };
        if reached.is_none() && day_is_held {
            return Ok(ReservationOutcome::Busy);
        }
        let rejected = reached.is_some();
        let status = if rejected { "rejected" } else { "reserved" };
        let error_class = reached.as_ref().map(|error| error.class().to_string());
        let latency_ms = rejected.then_some(0);
        let http_attempts = i32::from(!rejected);

        db::query!(
            "INSERT INTO ai_invocations
                 (id, workspace_id, user_id, task, capability, connection_id, model_id, provider_kind, model_name,
                  prompt_fingerprint, status, error_class, http_attempts, latency_ms, estimated_cost_usd,
                  unknown_requests, created_at)
             VALUES ({id}, {workspace_id}, {user_id}, {task}, {capability}, {connection_id}, {model_id}, {kind},
                     {model_name}, {prompt_fingerprint}, {status}, {error_class}, {http_attempts}, {latency_ms},
                     {estimated_cost}, {http_attempts}, {reserved_at}::timestamptz)"
        )
        .insert()
        .await?;
        if let Some(error) = reached {
            return Ok(ReservationOutcome::Rejected(error));
        }

        // The row is saved first, so nothing waits for another workspace while the token of the server is held.
        let server_day = server_day(id, &server_limit, &server_day_max).await?;
        if server_day.over {
            db::query!(
                "UPDATE ai_invocations
                 SET status = 'rejected', error_class = 'server_limit', http_attempts = 0, unknown_requests = 0,
                     latency_ms = 0
                 WHERE id = {id}"
            )
            .update()
            .await?;
            return Ok(ReservationOutcome::Rejected(AiError::ServerLimit));
        }
        if server_day.held {
            db::query!("DELETE FROM ai_invocations WHERE id = {id}")
                .delete()
                .await?;
            return Ok(ReservationOutcome::Busy);
        }

        Ok(ReservationOutcome::Reserved {
            invocation_id: id,
            requests_left: requests_left.map(|left| u32::try_from(left).unwrap_or(u32::MAX)),
        })
    })
    .await;
    match outcome {
        Err(error) if waited_too_long(&error) => Ok(ReservationOutcome::Busy),
        outcome => outcome,
    }
}

#[derive(db::FromRow)]
struct ServerDay {
    /// The calls that ended and this call are more than the server allows.
    over: bool,
    /// They fit, but not together with the estimates of the other calls in progress.
    held: bool,
}

/// Whether this call fits in what the server allows all workspaces on the day in which it was made. A call whose
/// estimate is 0 always fits. Holds the token of the server until the caller's transaction ends.
async fn server_day(
    invocation_id: Uuid,
    server_limit: &Decimal,
    server_day_max: &Decimal,
) -> laravel::Result<ServerDay> {
    db::query!("SELECT pg_advisory_xact_lock(hashtextextended('ai-usage-server', 0))")
        .statement()
        .await?;
    let day: Option<ServerDay> = db::query!(
        "SELECT COALESCE(SUM(LEAST(workspace.ended, {server_day_max}::numeric)), 0) > {server_limit}::numeric AS over,
                COALESCE(SUM(LEAST(workspace.spend, {server_day_max}::numeric)), 0) > {server_limit}::numeric AS held
         FROM (
             SELECT SUM(i.day_cost_usd) AS spend,
                    COALESCE(SUM(i.day_cost_usd) FILTER (WHERE i.status <> 'reserved' OR i.id = call.id), 0) AS ended
             FROM ai_invocations call
             INNER JOIN ai_invocations i
                 ON i.created_at >= date_trunc('day', call.created_at, 'UTC')
                AND i.created_at < date_trunc('day', call.created_at, 'UTC') + INTERVAL '24 hours'
             WHERE call.id = {invocation_id} AND call.estimated_cost_usd > 0 AND i.status <> 'rejected'
             GROUP BY i.workspace_id
         ) workspace"
    )
    .select_one_as()
    .await?;
    day.ok_or_else(|| laravel::Error::msg("AI usage of the server missing"))
}

#[derive(db::FromRow)]
struct ResendRow {
    over_day: bool,
    day_is_held: bool,
}

/// Counts one more estimate for a reserved call that is sent again after a request that may cost money, or
/// returns the limit that leaves no room for it, or a timeout when calls in progress hold the room. The call belongs to the day in which it was made, also after
/// midnight.
pub(crate) async fn reserve_resend(workspace_id: Uuid, invocation_id: Uuid) -> laravel::Result<Result<(), AiError>> {
    let limits = laravel::config().section::<AiLimits>().clone();
    let (server_limit, business_max) = (limits.for_server(), limits.for_business());
    let server_day_max = limits.for_business_in_server_day();
    let outcome = with_admin_context(async move || {
        db::query!("SELECT set_config('lock_timeout', {LOCK_WAIT}, true)")
            .statement()
            .await?;
        let lock_key = format!("ai-usage:{workspace_id}");
        db::query!("SELECT pg_advisory_xact_lock(hashtextextended({lock_key}, 0))")
            .statement()
            .await?;
        let zone = day_zone(workspace_id).await?;
        let day: Option<ResendRow> = db::query!(
            "SELECT call.estimated_cost_usd > 0 AND (
                        call.estimated_cost_usd + today.ended > LEAST(w.ai_daily_budget_usd, {business_max}::numeric)
                        OR call.estimated_cost_usd + server_day.ended > {server_day_max}::numeric
                    ) AS over_day,
                    call.estimated_cost_usd > 0 AND (
                        call.estimated_cost_usd + today.spend > LEAST(w.ai_daily_budget_usd, {business_max}::numeric)
                        OR call.estimated_cost_usd + server_day.spend > {server_day_max}::numeric
                    ) AS day_is_held
             FROM ai_invocations call
             INNER JOIN workspaces w ON w.id = call.workspace_id
             CROSS JOIN LATERAL (
                 SELECT COALESCE(SUM(i.day_cost_usd), 0) AS spend,
                        COALESCE(SUM(i.day_cost_usd) FILTER (WHERE i.status <> 'reserved' OR i.id = call.id), 0) AS ended
                 FROM ai_invocations i
                 WHERE i.workspace_id = call.workspace_id
                   AND i.status <> 'rejected'
                   AND i.created_at >= date_trunc('day', call.created_at, {zone})
                   AND i.created_at < (date_trunc('day', call.created_at AT TIME ZONE {zone})
                                       + INTERVAL '1 day') AT TIME ZONE {zone}
             ) today
             CROSS JOIN LATERAL (
                 SELECT COALESCE(SUM(i.day_cost_usd), 0) AS spend,
                        COALESCE(SUM(i.day_cost_usd) FILTER (WHERE i.status <> 'reserved' OR i.id = call.id), 0) AS ended
                 FROM ai_invocations i
                 WHERE i.workspace_id = call.workspace_id
                   AND i.status <> 'rejected'
                   AND i.created_at >= date_trunc('day', call.created_at, 'UTC')
                   AND i.created_at < date_trunc('day', call.created_at, 'UTC') + INTERVAL '24 hours'
             ) server_day
             WHERE call.id = {invocation_id} AND call.workspace_id = {workspace_id}"
        )
        .select_one_as()
        .await?;
        match day {
            Some(day) if day.over_day => return Ok(Err(AiError::DailyLimit)),
            Some(day) if day.day_is_held => return Ok(Err(AiError::Timeout)),
            Some(_) => {}
            None => return Err(laravel::Error::msg("AI invocation reservation is missing")),
        }
        db::query!(
            "UPDATE ai_invocations SET unknown_requests = unknown_requests + 1
             WHERE id = {invocation_id} AND workspace_id = {workspace_id}"
        )
        .update()
        .await?;
        let server_day = server_day(invocation_id, &server_limit, &server_day_max).await?;
        if server_day.over || server_day.held {
            db::query!(
                "UPDATE ai_invocations SET unknown_requests = unknown_requests - 1
                 WHERE id = {invocation_id} AND workspace_id = {workspace_id}"
            )
            .update()
            .await?;
            return Ok(Err(if server_day.over {
                AiError::ServerLimit
            } else {
                AiError::Timeout
            }));
        }
        Ok(Ok(()))
    })
    .await;
    match outcome {
        Err(error) if waited_too_long(&error) => Ok(Err(AiError::Timeout)),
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
    /// How many of those requests the provider may ask money for: all but the ones it refused or never got.
    pub billable_attempts: u32,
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
/// reported both token counts and the model has both prices, or no request can cost anything.
///
/// The estimate counts for the day once for each request that may cost money and whose cost is unknown. So a
/// call that broke off twice before its answer came has a known cost and two estimates.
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
    let billable_attempts = i32::try_from(finalization.billable_attempts).unwrap_or(i32::MAX);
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
                 cost_usd = CASE WHEN {billable_attempts} = 0 THEN 0 ELSE answer.cost END,
                 unknown_requests =
                     GREATEST({billable_attempts} - CASE WHEN answer.cost IS NULL THEN 0 ELSE 1 END, 0),
                 latency_ms = {latency_ms}
             FROM (
                 SELECT (SELECT ({tokens_in}::numeric * m.input_price_per_mtok
                               + {tokens_out}::numeric * m.output_price_per_mtok) / 1000000
                         FROM ai_models m
                         INNER JOIN ai_invocations call ON call.model_id = m.id
                         WHERE call.id = {invocation_id}
                           AND m.workspace_id = {workspace_id}) AS cost
             ) answer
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

/// What counts for the daily limit of the workspace so far: the known costs, and the estimates of the other
/// calls. Reads in the caller's transaction.
pub async fn used_today(workspace_id: Uuid) -> laravel::Result<String> {
    let zone = day_zone(workspace_id).await?;
    let used: Option<String> = db::query!(
        "SELECT trim_scale(COALESCE(SUM(i.day_cost_usd), 0))::text
         FROM ai_invocations i
         WHERE i.workspace_id = {workspace_id}
           AND i.status <> 'rejected'
           AND i.created_at >= date_trunc('day', now(), {zone})"
    )
    .scalar()
    .await?;
    used.ok_or_else(|| laravel::Error::msg("AI usage missing"))
}
