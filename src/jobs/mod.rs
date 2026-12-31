use laravel::cache;
use laravel::crypt;
use laravel::db;
use laravel::http::{StatusCode, client};
use laravel::queue::{Job, Queueable, job};
use laravel::str::{self, Uuid};
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

use crate::http::outbound::send_for_status;
use crate::mail::EmailOtpMailable;
use crate::migration::write_authority::assert_operational_write_allowed;
use crate::models::{EmailOtpCode, WorkspaceRole};
use crate::proposals::{MAX_APPLY_ATTEMPTS, ProposalService};
use crate::sign_up;
use crate::tenancy::{with_admin_context, with_workspace_context};
use crate::webhooks::{WebhookService, sign_payload, verify_delivery_target_ssrf};

/// Emails a sign-in code to an address that may get one. Each try makes a new code.
#[derive(Debug, Clone, Queueable)]
pub struct SendSignInCodeJob {
    pub email: String,
}

#[job(queue = "sign-in", tries = 3, backoff = [10.seconds(), 1.minutes()])]
impl SendSignInCodeJob {
    pub async fn handle(self) -> laravel::Result<()> {
        if !sign_up::may_get_code(&self.email).await? {
            return Ok(());
        }
        // One at a time for each address, so the code of the newest email is also the last one stored.
        cache::lock(&format!("sign-in-code:{}", self.email), 2.minutes())?
            .block(30.seconds())
            .get(async || EmailOtpCode::send(&self.email, EmailOtpMailable::new).await)
            .await
    }
}

#[derive(Debug, Clone, Queueable)]
pub struct DeliverWebhookJob {
    pub workspace_id: Uuid,
    pub delivery_id: Uuid,
}

#[job(queue = "webhooks", tries = 5, backoff = [30.seconds(), 2.minutes(), 10.minutes(), 1.hours()])]
impl DeliverWebhookJob {
    pub async fn handle(self) -> laravel::Result<()> {
        let ws_id = self.workspace_id;
        let delivery_id = self.delivery_id;

        #[derive(db::FromRow)]
        struct DeliveryRow {
            webhook_endpoint_id: Uuid,
            event_name: String,
            payload: Value,
            attempt_count: i32,
        }

        let loaded = with_workspace_context(ws_id, None, WorkspaceRole::Owner, async move |_ctx| {
            let delivery: Option<DeliveryRow> = db::query!(
                "SELECT webhook_endpoint_id, event_name, payload, attempt_count
                 FROM webhook_deliveries
                 WHERE id = {delivery_id} AND workspace_id = {ws_id} AND status <> 'delivered'"
            )
            .select_one_as()
            .await?;

            let Some(delivery) = delivery else {
                return Ok(None);
            };
            let endpoint = WebhookService::fetch_endpoint_for_delivery(ws_id, delivery.webhook_endpoint_id).await?;
            Ok(Some((delivery, endpoint)))
        })
        .await?;

        let Some((delivery, endpoint)) = loaded else {
            return Ok(());
        };

        if endpoint.deleted_at.is_some() || !endpoint.is_active {
            let inactive_reason = if endpoint.deleted_at.is_some() {
                "Webhook endpoint is deleted"
            } else {
                "Webhook endpoint is inactive"
            };
            with_workspace_context(ws_id, None, WorkspaceRole::Owner, async move |_ctx| {
                db::query!(
                    "UPDATE webhook_deliveries
                     SET status = 'failed', last_error = {inactive_reason}, next_retry_at = NULL, updated_at = now()
                     WHERE id = {delivery_id} AND workspace_id = {ws_id} AND status <> 'delivered'"
                )
                .update()
                .await?;
                Ok(())
            })
            .await?;
            return Ok(());
        }

        let target = match verify_delivery_target_ssrf(&endpoint.url, false).await {
            Ok(target) => target,
            Err(ssrf_err) => {
                tracing::warn!(%delivery_id, error = %ssrf_err, "webhook address refused");
                let err_msg = "This address cannot be used.";
                with_workspace_context(ws_id, None, WorkspaceRole::Owner, async move |_ctx| {
                    db::query!(
                        "UPDATE webhook_deliveries
                     SET status = 'failed',
                         attempt_count = attempt_count + 1,
                         last_error = {err_msg},
                         next_retry_at = NULL,
                         updated_at = now()
                     WHERE id = {delivery_id} AND workspace_id = {ws_id} AND status <> 'delivered'"
                    )
                    .update()
                    .await?;
                    Ok(())
                })
                .await?;
                return Ok(());
            }
        };

        let secret = crypt::decrypt_string(&endpoint.signing_secret_encrypted)?;
        let raw_body = serde_json::to_string(&delivery.payload)?;
        let ts = Timestamp::now().as_second();
        let signature = sign_payload(&secret, ts, &raw_body);

        let request = client::post(&endpoint.url)
            .redact_url()
            .header("x-books-event", &delivery.event_name)
            .header("x-books-delivery-id", delivery_id.to_string())
            .header("x-books-timestamp", ts.to_string())
            .header("x-books-signature", signature)
            .body(raw_body, "application/json");

        let next_attempt = delivery.attempt_count + 1;
        match send_for_status(request, &target).await {
            Ok(status) if status.is_success() => {
                let code = status.as_u16() as i16;
                with_workspace_context(ws_id, None, WorkspaceRole::Owner, async move |_ctx| {
                    db::query!(
                        "UPDATE webhook_deliveries
                         SET status = 'delivered',
                             attempt_count = {next_attempt},
                             last_http_status = {code},
                             last_error = NULL,
                             next_retry_at = NULL,
                             delivered_at = now(),
                             updated_at = now()
                         WHERE id = {delivery_id} AND workspace_id = {ws_id}"
                    )
                    .update()
                    .await?;
                    Ok(())
                })
                .await?;
                Ok(())
            }
            Ok(status) => {
                let status_u16 = status.as_u16();
                let code = status_u16 as i16;
                let retryable = status_u16 >= 500 || matches!(status_u16, 408 | 409 | 429);
                let err_msg = format!("Webhook target returned HTTP {status_u16}");
                let next_retry_at = if retryable {
                    Self::next_retry_at(next_attempt)
                } else {
                    None
                };
                let new_status = if next_retry_at.is_some() { "pending" } else { "failed" };

                with_workspace_context(ws_id, None, WorkspaceRole::Owner, async move |_ctx| {
                    db::query!(
                        "UPDATE webhook_deliveries
                         SET status = {new_status},
                             attempt_count = {next_attempt},
                             last_http_status = {code},
                             last_error = {err_msg},
                             next_retry_at = {next_retry_at},
                             updated_at = now()
                         WHERE id = {delivery_id} AND workspace_id = {ws_id} AND status <> 'delivered'"
                    )
                    .update()
                    .await?;
                    Ok(())
                })
                .await?;

                if retryable {
                    Err(laravel::Error::msg(format!(
                        "Retryable webhook delivery failure (HTTP {status_u16})"
                    )))
                } else {
                    // Fail fast on non-retryable 4xx
                    Ok(())
                }
            }
            Err(err) => {
                let err_msg = err.to_string();
                let next_retry_at = Self::next_retry_at(next_attempt);
                let new_status = if next_retry_at.is_some() { "pending" } else { "failed" };
                with_workspace_context(ws_id, None, WorkspaceRole::Owner, async move |_ctx| {
                    db::query!(
                        "UPDATE webhook_deliveries
                         SET status = {new_status},
                             attempt_count = {next_attempt},
                             last_error = {err_msg},
                             next_retry_at = {next_retry_at},
                             updated_at = now()
                         WHERE id = {delivery_id} AND workspace_id = {ws_id} AND status <> 'delivered'"
                    )
                    .update()
                    .await?;
                    Ok(())
                })
                .await?;
                Err(laravel::Error::msg(format!("Webhook transport error: {err}")))
            }
        }
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        let workspace_id = self.workspace_id;
        let delivery_id = self.delivery_id;
        with_workspace_context(workspace_id, None, WorkspaceRole::Owner, async move |_ctx| {
            WebhookService::abandon_delivery(workspace_id, delivery_id).await
        })
        .await
    }
}

impl DeliverWebhookJob {
    /// When the queue sends the delivery again, or `None` once every wait between the tries is used.
    fn next_retry_at(failed_tries: i32) -> Option<Timestamp> {
        let waits = Self::options().backoff;
        let wait = waits.get(usize::try_from(failed_tries - 1).ok()?)?;
        Some(Timestamp::now() + **wait)
    }
}

pub async fn queue_waiting_deliveries_task() -> laravel::Result<()> {
    WebhookService::queue_waiting_deliveries().await.map(|_| ())
}

#[derive(Debug, Clone, Queueable)]
pub struct ProcessInboundWebhookJob {
    pub inbound_event_id: Uuid,
}

#[job(queue = "webhooks", tries = 3)]
impl ProcessInboundWebhookJob {
    pub async fn handle(self) -> laravel::Result<()> {
        let event_id = self.inbound_event_id;

        #[derive(db::FromRow)]
        struct InboundRow {
            provider: String,
            external_event_id: String,
            workspace_id: Option<Uuid>,
            event_type: String,
        }

        let row: Option<InboundRow> = with_admin_context(async move || {
            db::query!(
                "SELECT provider, external_event_id, workspace_id, event_type
                 FROM inbound_webhook_events
                 WHERE id = {event_id}"
            )
            .select_one_as()
            .await
        })
        .await?;

        let Some(row) = row else {
            return Ok(());
        };

        if let Some(ws_id) = row.workspace_id {
            let log_id = str::uuid();
            let meta = json!({
                "inbound_event_id": event_id,
                "provider": row.provider,
                "external_event_id": row.external_event_id,
                "event_type": row.event_type,
                "started_by": "job",
                "job": "process_inbound_webhook",
            });
            with_workspace_context(ws_id, None, WorkspaceRole::Owner, async move |_ctx| {
                db::query!(
                    "INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type, entity_id, metadata)
                     VALUES ({log_id}, {ws_id}, NULL, 'webhook.inbound_processed', 'inbound_webhook', {event_id}, {meta})"
                )
                .insert()
                .await?;
                Ok(())
            })
            .await?;
        }

        with_admin_context(async move || {
            db::query!(
                "UPDATE inbound_webhook_events
                 SET status = 'processed', processed_at = now()
                 WHERE id = {event_id}"
            )
            .update()
            .await?;
            Ok(())
        })
        .await
    }
}

#[derive(Debug, Clone, Queueable)]
pub struct ExtractStatementJob {
    pub workspace_id: Uuid,
    pub extraction_id: Uuid,
}

// Pages are read one after another. A provider call is capped at four minutes including its
// internal retries, or at eight when it asks again for a page whose reply was cut off. A job retry
// resumes from the first unread page.
#[job(queue = "ai", tries = 3, backoff = 30.seconds(), timeout = 15.minutes())]
impl ExtractStatementJob {
    pub async fn handle(self) -> laravel::Result<()> {
        crate::statement_reading::StatementReading::run(self.workspace_id, self.extraction_id).await?;
        Ok(())
    }

    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        crate::statement_reading::StatementReading::abandon(self.workspace_id, self.extraction_id, error).await
    }
}

#[derive(Debug, Clone, Queueable)]
pub struct NormalizeStatementExtractionJob {
    pub workspace_id: Uuid,
    pub extraction_id: Uuid,
}

// The bridge performs no provider or network calls. Its extraction-row lock serializes concurrent
// attempts and the partial unique envelope index makes the completed extraction bridge exactly-once.
#[job(queue = "ingestion", tries = 3, backoff = 10.seconds(), timeout = 10.minutes())]
impl NormalizeStatementExtractionJob {
    pub async fn handle(self) -> laravel::Result<()> {
        let workspace_id = self.workspace_id;
        let extraction_id = self.extraction_id;
        with_workspace_context(workspace_id, None, WorkspaceRole::Owner, async move |_ctx| {
            match assert_operational_write_allowed(workspace_id).await {
                // The scheduler sends the read again once the workspace takes these writes.
                Err(refused) if refused.status() == StatusCode::CONFLICT => return Ok(()),
                allowed => allowed?,
            }
            crate::statement_reading::bridge::StatementExtractionBridge::bridge(workspace_id, extraction_id).await?;
            Ok(())
        })
        .await
    }
}

pub async fn recover_completed_extraction_bridges_task() -> laravel::Result<()> {
    recover_completed_extraction_bridges().await.map(|_| ())
}

/// Redispatch bridge jobs for completed extractions whose post-completion dispatch was lost. Those of a workspace
/// that `assert_operational_write_allowed` refuses wait until it allows them.
pub async fn recover_completed_extraction_bridges() -> laravel::Result<usize> {
    #[derive(db::FromRow)]
    struct MissingBridgeRow {
        workspace_id: Uuid,
        id: Uuid,
    }

    let rows: Vec<MissingBridgeRow> = with_admin_context(async move || {
        db::query!(
            "SELECT e.workspace_id, e.id
             FROM statement_extractions e
             INNER JOIN workspace_migration_states m ON m.workspace_id = e.workspace_id
             LEFT JOIN ingestion_envelopes i
                 ON i.workspace_id = e.workspace_id AND i.source_extraction_id = e.id
             WHERE e.status = 'completed' AND i.id IS NULL
               AND (e.file_data IS NOT NULL OR EXISTS (
                   SELECT 1 FROM statement_extraction_pages page
                   WHERE page.workspace_id = e.workspace_id AND page.extraction_id = e.id
               ))
               AND NOT EXISTS (
                   SELECT 1 FROM statement_extraction_pages page
                   WHERE page.workspace_id = e.workspace_id AND page.extraction_id = e.id
                     AND page.status = 'completed' AND page.result IS NULL
               )
               AND lower(e.content_type) IN ('application/pdf', 'image/png', 'image/jpeg')
               AND m.migration_interaction_mode NOT IN ('migration_trial', 'cutover_frozen')
               AND (m.migration_interaction_mode <> 'quickbooks_authoritative_shadow'
                    OR m.parallel_run_write_policy <> 'hard_read_only')
             ORDER BY e.workspace_id, e.id
             LIMIT 100"
        )
        .select_as()
        .await
    })
    .await?;

    let count = rows.len();
    for row in rows {
        NormalizeStatementExtractionJob {
            workspace_id: row.workspace_id,
            extraction_id: row.id,
        }
        .dispatch()
        .await?;
    }
    Ok(count)
}

#[derive(Debug, Clone, Queueable)]
pub struct ApplyProposalJob {
    pub workspace_id: Uuid,
    pub proposal_id: Uuid,
    pub apply_token: Uuid,
    pub attempt: i32,
    pub worker_id: Uuid,
}

#[job(queue = "proposals", tries = 1, timeout = 10.minutes())]
impl ApplyProposalJob {
    pub async fn handle(self) -> laravel::Result<()> {
        loop {
            let workspace_id = self.workspace_id;
            let proposal_id = self.proposal_id;
            let apply_token = self.apply_token;
            let worker_id = self.worker_id;
            let attempt = self.attempt;
            let outcome = with_workspace_context(workspace_id, None, WorkspaceRole::Owner, async move |_ctx| {
                ProposalService::apply_next_chunk(workspace_id, proposal_id, apply_token, worker_id, attempt).await
            })
            .await?;
            if !outcome.claimed || outcome.complete || outcome.processed_count == 0 {
                return Ok(());
            }
        }
    }

    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        if self.attempt < MAX_APPLY_ATTEMPTS {
            return Ok(());
        }
        let workspace_id = self.workspace_id;
        let proposal_id = self.proposal_id;
        let apply_token = self.apply_token;
        let attempt = self.attempt;
        let reason = format!("apply_attempt_exhausted: {error}");
        with_workspace_context(workspace_id, None, WorkspaceRole::Owner, async move |_ctx| {
            ProposalService::fail_apply_attempt(workspace_id, proposal_id, apply_token, attempt, reason)
                .await
                .map(|_| ())
        })
        .await
    }
}

#[derive(db::FromRow)]
struct StaleApplyingProposalRow {
    workspace_id: Uuid,
    id: Uuid,
    apply_token: Option<Uuid>,
    apply_attempts: i32,
}

pub async fn sweep_stale_apply_proposals_task() -> laravel::Result<()> {
    sweep_stale_apply_proposals().await.map(|_| ())
}

/// Requeues stale `applying` proposals after lease expiry, or terminally fails them after three attempts.
pub async fn sweep_stale_apply_proposals() -> laravel::Result<usize> {
    let rows: Vec<StaleApplyingProposalRow> = with_admin_context(async move || {
        db::query!(
            "SELECT workspace_id, id, apply_token, apply_attempts
             FROM proposals
             WHERE status = 'applying'
               AND (apply_lease_expires_at IS NULL OR apply_lease_expires_at <= now())
             ORDER BY workspace_id, id"
        )
        .select_as()
        .await
    })
    .await?;

    let mut handled = 0;
    for row in rows {
        let workspace_id = row.workspace_id;
        let proposal_id = row.id;
        let Some(apply_token) = row.apply_token else {
            continue;
        };
        if row.apply_attempts >= MAX_APPLY_ATTEMPTS {
            let failed = with_workspace_context(workspace_id, None, WorkspaceRole::Owner, async move |_ctx| {
                ProposalService::fail_stale_apply_attempt_generation(
                    workspace_id,
                    proposal_id,
                    apply_token,
                    row.apply_attempts,
                    "apply_attempt_exhausted: maximum 3 attempts reached".into(),
                )
                .await
            })
            .await?;
            if failed {
                handled += 1;
            }
            continue;
        }
        let next_attempt = row.apply_attempts + 1;
        let claimed: Option<Uuid> =
            with_workspace_context(workspace_id, None, WorkspaceRole::Owner, async move |_ctx| {
                let claimed: Option<Uuid> = db::query!(
                    "UPDATE proposals
                 SET apply_attempts = {next_attempt}, apply_worker_id = NULL, apply_heartbeat_at = NULL,
                     apply_lease_expires_at = now() + INTERVAL '120 seconds', updated_at = now()
                 WHERE workspace_id = {workspace_id}
                   AND id = {proposal_id}
                   AND status = 'applying'
                   AND apply_token = {apply_token}
                   AND apply_attempts = {row.apply_attempts}
                   AND (apply_lease_expires_at IS NULL OR apply_lease_expires_at <= now())
                 RETURNING id"
                )
                .scalar()
                .await?;
                if claimed.is_some() {
                    ApplyProposalJob {
                        workspace_id,
                        proposal_id,
                        apply_token,
                        attempt: next_attempt,
                        worker_id: str::uuid(),
                    }
                    .dispatch()
                    .await?;
                }
                Ok(claimed)
            })
            .await?;
        if claimed.is_some() {
            handled += 1;
        }
    }
    Ok(handled)
}

#[derive(Debug, Clone, Queueable)]
pub struct ExecuteAssistantRunJob {
    pub workspace_id: Uuid,
    pub actor_id: i64,
    pub run_id: Uuid,
}

#[job(queue = "ai", tries = 3)]
impl ExecuteAssistantRunJob {
    pub async fn handle(self) -> laravel::Result<()> {
        crate::assistant::runs::execute_run(self.workspace_id, self.actor_id, self.run_id).await
    }
}

pub async fn recover_stale_assistant_runs_task() -> laravel::Result<()> {
    let _ = crate::assistant::runs::recover_stale_runs().await?;
    Ok(())
}
