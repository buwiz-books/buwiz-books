use laravel::crypt;
use laravel::db;
use laravel::str::{self, Uuid};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::jobs::{DeliverWebhookJob, ProcessInboundWebhookJob};
use crate::lock_order::lock_workspace_no_key_update;
use crate::models::{WebhookDelivery, WebhookEndpoint, WorkspaceRole};
use crate::tenancy::{with_admin_context, with_workspace_context};

pub const DEFAULT_REPLAY_WINDOW_SECS: i64 = 300;

/// Every saved entry writes one delivery for each active webhook before the request ends.
const MAX_ACTIVE_ENDPOINTS: i64 = 20;

/// How long a delivery may stay without a job before the scheduler queues it.
const QUEUE_AGAIN_AFTER: &str = "5 minutes";

pub const ALLOWED_WEBHOOK_EVENTS: &[&str] = &[
    "journal.posted",
    "journal.voided",
    "journal.amended",
    "reconciliation.updated",
    "reconciliation.finalized",
    "period.closed",
    "period.reopened",
    "account.updated",
    "category_mapping.updated",
    "member.updated",
];

/// Pure RFC 2104 HMAC-SHA256 using `sha2::Sha256`.
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut key_block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let digest = Sha256::digest(key);
        key_block[..32].copy_from_slice(&digest);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut o_key_pad = [0x5cu8; BLOCK_SIZE];
    let mut i_key_pad = [0x36u8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        o_key_pad[i] ^= key_block[i];
        i_key_pad[i] ^= key_block[i];
    }

    let mut inner = Sha256::new();
    inner.update(i_key_pad);
    inner.update(message);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(o_key_pad);
    outer.update(inner_hash);
    let final_hash = outer.finalize();

    let mut out = [0u8; 32];
    out.copy_from_slice(&final_hash);
    out
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn sign_payload(secret: &str, timestamp: i64, raw_body: &str) -> String {
    let signed_input = format!("{timestamp}.{raw_body}");
    let mac = hmac_sha256(secret.as_bytes(), signed_input.as_bytes());
    format!("t={timestamp},v1={}", hex::encode(mac))
}

pub fn verify_signature(
    secret: &str,
    signature_header: &str,
    raw_body: &str,
    now_unix: i64,
    max_skew_secs: i64,
) -> laravel::Result<i64> {
    let mut parsed_ts: Option<i64> = None;
    let mut parsed_v1: Option<&str> = None;

    for part in signature_header.split(',') {
        let part = part.trim();
        if let Some(ts_str) = part.strip_prefix("t=") {
            parsed_ts = ts_str.parse::<i64>().ok();
        } else if let Some(sig_str) = part.strip_prefix("v1=") {
            parsed_v1 = Some(sig_str);
        }
    }

    let ts = parsed_ts.ok_or_else(|| laravel::Error::msg("Missing or invalid timestamp in X-Books-Signature"))?;
    let v1 = parsed_v1.ok_or_else(|| laravel::Error::msg("Missing v1 signature in X-Books-Signature"))?;

    if (now_unix - ts).abs() > max_skew_secs {
        return Err(laravel::Error::msg(
            "Webhook signature timestamp outside allowed replay window",
        ));
    }

    let provided_bytes = hex::decode(v1).map_err(|_| laravel::Error::msg("Invalid hex in webhook signature"))?;
    let expected = hmac_sha256(secret.as_bytes(), format!("{ts}.{raw_body}").as_bytes());

    if !constant_time_eq(&provided_bytes, &expected) {
        return Err(laravel::Error::msg("Invalid webhook signature"));
    }

    Ok(ts)
}

pub use crate::http::outbound::{ParsedOutboundUrl as ParsedWebhookUrl, is_blocked_ip};

pub fn validate_webhook_url(raw_url: &str, allow_local_dev: bool) -> laravel::Result<ParsedWebhookUrl> {
    crate::http::outbound::validate_outbound_url(raw_url, allow_local_dev)
}

pub async fn verify_delivery_target_ssrf(raw_url: &str, allow_local_dev: bool) -> laravel::Result<ParsedWebhookUrl> {
    crate::http::outbound::verify_outbound_target(raw_url, allow_local_dev).await
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateWebhookEndpointInput {
    pub url: String,
    pub description: Option<String>,
    pub events: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WebhookEndpointView {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub url: String,
    pub description: Option<String>,
    pub events: Vec<String>,
    pub secret_set: bool,
    pub secret_last4: String,
    pub is_active: bool,
    pub deleted_at: Option<Timestamp>,
    pub created_by: Option<String>,
    pub created_by_name: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, Clone, Serialize)]
pub struct CreatedWebhookEndpoint {
    pub endpoint: WebhookEndpointView,
    /// Plaintext signing secret returned ONCE at creation/rotation.
    pub signing_secret: String,
}

#[derive(db::FromRow)]
struct EndpointWithEventsRow {
    id: Uuid,
    workspace_id: Uuid,
    url: String,
    description: Option<String>,
    #[db(json)]
    events: Vec<String>,
    secret_last4: String,
    is_active: bool,
    deleted_at: Option<Timestamp>,
    created_by: Option<String>,
    created_by_name: Option<String>,
    created_at: Timestamp,
    updated_at: Timestamp,
}

impl From<EndpointWithEventsRow> for WebhookEndpointView {
    fn from(r: EndpointWithEventsRow) -> Self {
        Self {
            id: r.id,
            workspace_id: r.workspace_id,
            url: r.url,
            description: r.description,
            events: r.events,
            secret_set: true,
            secret_last4: r.secret_last4,
            is_active: r.is_active,
            deleted_at: r.deleted_at,
            created_by: r.created_by,
            created_by_name: r.created_by_name,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

fn generate_secret(prefix: &str) -> String {
    let bytes: [u8; 24] = rand::random();
    format!("{prefix}_{}", hex::encode(bytes))
}

fn sha256_hex(input: &str) -> String {
    hex::encode(Sha256::digest(input.as_bytes()))
}

fn validate_events(events: &[String]) -> laravel::Result<Vec<String>> {
    if events.is_empty() {
        return Err(laravel::Error::msg("At least one webhook event must be subscribed"));
    }
    let mut out = Vec::with_capacity(events.len());
    for ev in events {
        let trimmed = ev.trim();
        if trimmed != "*" && !ALLOWED_WEBHOOK_EVENTS.contains(&trimmed) {
            return Err(laravel::Error::msg(format!("Unsupported webhook event '{trimmed}'")));
        }
        if !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    Ok(out)
}

/// Decided: a practice business makes no key and no address for another program, so nothing that is made up in it goes
/// out. The price is that a connection can only be tried in a real business.
async fn assert_not_practice(workspace_id: Uuid) -> laravel::Result<()> {
    let is_practice: Option<bool> = db::query!("SELECT is_practice FROM workspaces WHERE id = {workspace_id}")
        .scalar()
        .await?;
    match is_practice {
        Some(false) => Ok(()),
        Some(true) => Err(laravel::Error::msg(
            "This business is only for practice. Nothing goes out.",
        )),
        None => Err(laravel::Error::msg("Workspace not found")),
    }
}

pub struct WebhookService;

impl WebhookService {
    pub async fn list_endpoints(workspace_id: Uuid) -> laravel::Result<Vec<WebhookEndpointView>> {
        let rows: Vec<EndpointWithEventsRow> = db::query!(
            "SELECT id, workspace_id, url, description, to_json(events) AS events, secret_last4, is_active, deleted_at, created_at, updated_at,
                    created_by::text AS created_by, (SELECT name FROM users WHERE users.id = created_by) AS created_by_name
             FROM webhook_endpoints
             WHERE workspace_id = {workspace_id} AND deleted_at IS NULL
             ORDER BY created_at DESC"
        )
        .select_as()
        .await?;
        Ok(rows.into_iter().map(WebhookEndpointView::from).collect())
    }

    pub async fn create_endpoint(
        workspace_id: Uuid,
        actor_user_id: i64,
        input: CreateWebhookEndpointInput,
    ) -> laravel::Result<CreatedWebhookEndpoint> {
        assert_not_practice(workspace_id).await?;
        let parsed = validate_webhook_url(&input.url, false)?;
        let events = validate_events(&input.events)?;
        let events_csv = events.join(",");

        let signing_secret = generate_secret("whsec");
        let secret_hash = sha256_hex(&signing_secret);
        let secret_last4 = signing_secret[signing_secret.len() - 4..].to_string();
        let signing_secret_encrypted = crypt::encrypt_string(&signing_secret)?;

        let id = str::uuid();
        let url = parsed.normalized;
        let description = input.description;

        let row: EndpointWithEventsRow = db::query!(
            "INSERT INTO webhook_endpoints (
                 id, workspace_id, url, description, secret_hash, signing_secret_encrypted,
                 secret_last4, events, is_active, created_by
             )
             VALUES (
                 {id}, {workspace_id}, {url}, {description}, {secret_hash}, {signing_secret_encrypted},
                 {secret_last4}, string_to_array({events_csv}, ','), TRUE, {actor_user_id}
             )
             RETURNING id, workspace_id, url, description, to_json(events) AS events, secret_last4, is_active, deleted_at, created_at, updated_at,
                       created_by::text AS created_by, (SELECT name FROM users WHERE users.id = created_by) AS created_by_name"
        )
        .insert_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Failed to create webhook endpoint"))?;
        Self::ensure_active_endpoints_fit(workspace_id).await?;

        Ok(CreatedWebhookEndpoint {
            endpoint: row.into(),
            signing_secret,
        })
    }

    /// Also tells whether the webhook changed between active and paused.
    pub async fn set_endpoint_active(
        workspace_id: Uuid,
        endpoint_id: Uuid,
        is_active: bool,
    ) -> laravel::Result<(WebhookEndpointView, bool)> {
        // A full `FOR UPDATE` would hold up an import that queues a delivery to this webhook.
        let was_active: Option<bool> = db::query!(
            "SELECT is_active FROM webhook_endpoints
             WHERE id = {endpoint_id} AND workspace_id = {workspace_id} AND deleted_at IS NULL
             FOR NO KEY UPDATE"
        )
        .scalar()
        .await?;
        let changed = was_active != Some(is_active);
        let row: EndpointWithEventsRow = db::query!(
            "UPDATE webhook_endpoints
             SET is_active = {is_active}, updated_at = now()
             WHERE id = {endpoint_id} AND workspace_id = {workspace_id} AND deleted_at IS NULL
             RETURNING id, workspace_id, url, description, to_json(events) AS events, secret_last4, is_active, deleted_at, created_at, updated_at,
                       created_by::text AS created_by, (SELECT name FROM users WHERE users.id = created_by) AS created_by_name"
        )
        .update_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Webhook endpoint not found"))?;
        if is_active && changed {
            Self::ensure_active_endpoints_fit(workspace_id).await?;
        }
        Ok((row.into(), changed))
    }

    /// Refuses the change that this transaction has just made if it leaves too many active webhooks. Changes at the
    /// same time wait for each other, so that each one counts the others.
    async fn ensure_active_endpoints_fit(workspace_id: Uuid) -> laravel::Result<()> {
        lock_workspace_no_key_update(workspace_id).await?;
        let active: i64 = db::query!(
            "SELECT COUNT(*) FROM webhook_endpoints
             WHERE workspace_id = {workspace_id} AND is_active AND deleted_at IS NULL"
        )
        .scalar()
        .await?
        .unwrap_or(0);
        if active > MAX_ACTIVE_ENDPOINTS {
            return Err(laravel::Error::msg(format!(
                "You can have up to {MAX_ACTIVE_ENDPOINTS} active webhooks. Pause or delete one first."
            )));
        }
        Ok(())
    }

    /// Pauses what a removed member set up. An admin can check each webhook and resume it.
    pub async fn pause_all_by(workspace_id: Uuid, creator_user_id: i64, actor_user_id: i64) -> laravel::Result<()> {
        db::query!(
            "WITH paused AS (
                 UPDATE webhook_endpoints
                 SET is_active = FALSE, updated_at = now()
                 WHERE workspace_id = {workspace_id} AND created_by = {creator_user_id}
                   AND is_active AND deleted_at IS NULL
                 RETURNING id, url
             )
             INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type, entity_id, metadata)
             SELECT gen_random_uuid(), {workspace_id}, {actor_user_id}, 'webhook_endpoint.paused', 'webhook_endpoint', id,
                    jsonb_build_object('url', url)
             FROM paused"
        )
        .insert()
        .await?;
        Ok(())
    }

    pub async fn delete_endpoint(workspace_id: Uuid, endpoint_id: Uuid) -> laravel::Result<WebhookEndpointView> {
        let row: EndpointWithEventsRow = db::query!(
            "UPDATE webhook_endpoints
             SET is_active = FALSE, deleted_at = now(), updated_at = now()
             WHERE id = {endpoint_id} AND workspace_id = {workspace_id} AND deleted_at IS NULL
             RETURNING id, workspace_id, url, description, to_json(events) AS events, secret_last4, is_active, deleted_at, created_at, updated_at,
                       created_by::text AS created_by, (SELECT name FROM users WHERE users.id = created_by) AS created_by_name"
        )
        .update_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Webhook endpoint not found"))?;
        Ok(row.into())
    }

    pub async fn list_deliveries(
        workspace_id: Uuid,
        endpoint_id: Option<Uuid>,
    ) -> laravel::Result<Vec<WebhookDelivery>> {
        if let Some(ep_id) = endpoint_id {
            db::query!(
                "SELECT id, workspace_id, webhook_endpoint_id, event_name, status, attempt_count,
                        last_http_status, last_error, next_retry_at, delivered_at, created_at, updated_at
                 FROM webhook_deliveries
                 WHERE workspace_id = {workspace_id} AND webhook_endpoint_id = {ep_id}
                 ORDER BY created_at DESC
                 LIMIT 100"
            )
            .select_as()
            .await
        } else {
            db::query!(
                "SELECT id, workspace_id, webhook_endpoint_id, event_name, status, attempt_count,
                        last_http_status, last_error, next_retry_at, delivered_at, created_at, updated_at
                 FROM webhook_deliveries
                 WHERE workspace_id = {workspace_id}
                 ORDER BY created_at DESC
                 LIMIT 100"
            )
            .select_as()
            .await
        }
    }

    /// Writes a delivery for each active webhook that subscribes to `event_name`, in the caller's transaction, and
    /// queues their jobs once it commits.
    pub async fn enqueue_for_event(workspace_id: Uuid, event_name: &str, payload: Value) -> laravel::Result<usize> {
        // A long import commits long after its transaction began, so the wait starts at the clock and not at `now()`.
        let delivery_ids: Vec<Uuid> = db::query!(
            "INSERT INTO webhook_deliveries (id, workspace_id, webhook_endpoint_id, event_name, payload, queue_again_at)
             SELECT delivery.id, {workspace_id}, delivery.endpoint_id, {event_name},
                    jsonb_build_object('delivery_id', delivery.id, 'event', {event_name}::text,
                                       'workspace_id', {workspace_id}::uuid, 'data', {payload}::jsonb),
                    clock_timestamp() + {QUEUE_AGAIN_AFTER}::interval
             FROM (
                 SELECT gen_random_uuid() AS id, id AS endpoint_id
                 FROM webhook_endpoints
                 WHERE workspace_id = {workspace_id} AND is_active AND deleted_at IS NULL
                   AND events && ARRAY['*', {event_name}::text]
             ) delivery
             RETURNING id"
        )
        .insert_returning_all_as()
        .await?;

        let count = delivery_ids.len();
        if count > 0 {
            db::after_commit(async move || {
                Self::queue_deliveries(workspace_id, delivery_ids).await;
                Ok(())
            })
            .await?;
        }
        Ok(count)
    }

    /// Queues a job for each delivery. The change behind them is saved already, so a failure is only logged:
    /// `queue_waiting_deliveries` tries again.
    async fn queue_deliveries(workspace_id: Uuid, delivery_ids: Vec<Uuid>) {
        let mut queued = Vec::with_capacity(delivery_ids.len());
        for delivery_id in delivery_ids {
            let job = DeliverWebhookJob {
                workspace_id,
                delivery_id,
            };
            match job.dispatch().await {
                Ok(_) => queued.push(delivery_id),
                Err(error) => tracing::error!(%delivery_id, %error, "webhook delivery not queued"),
            }
        }
        if queued.is_empty() {
            return;
        }
        let marked = with_workspace_context(workspace_id, None, WorkspaceRole::Owner, async move |_ctx| {
            db::query!(
                "UPDATE webhook_deliveries SET queue_again_at = NULL
                 WHERE workspace_id = {workspace_id} AND id IN ({...queued})"
            )
            .update()
            .await
        })
        .await;
        if let Err(error) = marked {
            tracing::error!(%workspace_id, %error, "queued webhook deliveries not marked");
        }
    }

    /// Queues the deliveries whose job never reached the queue. Each run takes its rows for a few minutes, so two runs
    /// at the same time share them, and a run that stops halfway leaves its rows to a later one.
    pub async fn queue_waiting_deliveries() -> laravel::Result<usize> {
        #[derive(db::FromRow)]
        struct WaitingDelivery {
            workspace_id: Uuid,
            id: Uuid,
        }

        let waiting: Vec<WaitingDelivery> = with_admin_context(async || {
            db::query!(
                "UPDATE webhook_deliveries
                 SET queue_again_at = clock_timestamp() + {QUEUE_AGAIN_AFTER}::interval
                 WHERE id IN (
                     SELECT id FROM webhook_deliveries
                     WHERE status = 'pending' AND queue_again_at <= now()
                     ORDER BY queue_again_at
                     LIMIT 500
                     FOR UPDATE SKIP LOCKED
                 )
                 RETURNING workspace_id, id"
            )
            .update_returning_all_as()
            .await
        })
        .await?;

        let count = waiting.len();
        for delivery in waiting {
            Self::queue_deliveries(delivery.workspace_id, vec![delivery.id]).await;
        }
        Ok(count)
    }

    pub async fn replay_delivery(
        workspace_id: Uuid,
        endpoint_id: Uuid,
        delivery_id: Uuid,
    ) -> laravel::Result<WebhookDelivery> {
        #[derive(db::FromRow)]
        struct EndpointReplayState {
            is_active: bool,
            deleted_at: Option<Timestamp>,
        }

        // A full `FOR UPDATE` would hold up an import that queues a delivery to this webhook.
        let state: Option<EndpointReplayState> = db::query!(
            "SELECT e.is_active, e.deleted_at
             FROM webhook_deliveries d
             INNER JOIN webhook_endpoints e ON e.id = d.webhook_endpoint_id
             WHERE d.id = {delivery_id}
               AND d.workspace_id = {workspace_id}
               AND d.webhook_endpoint_id = {endpoint_id}
               AND e.workspace_id = {workspace_id}
             FOR NO KEY UPDATE OF e"
        )
        .select_one_as()
        .await?;

        let Some(state) = state else {
            return Err(laravel::Error::msg("Webhook delivery not found"));
        };
        if state.deleted_at.is_some() {
            return Err(laravel::Error::msg("Webhook endpoint is deleted"));
        }
        if !state.is_active {
            return Err(laravel::Error::msg("Webhook endpoint is inactive"));
        }

        let updated: WebhookDelivery = db::query!(
            "UPDATE webhook_deliveries
             SET status = 'pending', attempt_count = 0, last_error = NULL, next_retry_at = NULL,
                 queue_again_at = clock_timestamp() + {QUEUE_AGAIN_AFTER}::interval, updated_at = now()
             WHERE id = {delivery_id} AND workspace_id = {workspace_id} AND webhook_endpoint_id = {endpoint_id}
             RETURNING id, workspace_id, webhook_endpoint_id, event_name, status, attempt_count,
                       last_http_status, last_error, next_retry_at, delivered_at, created_at, updated_at"
        )
        .update_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Webhook delivery not found"))?;

        db::after_commit(async move || {
            Self::queue_deliveries(workspace_id, vec![delivery_id]).await;
            Ok(())
        })
        .await?;

        Ok(updated)
    }

    /// Ends a delivery that still waits for its job after the job gave up, and keeps the reason of its last try. Any
    /// other delivery stays as it is.
    pub async fn abandon_delivery(workspace_id: Uuid, delivery_id: Uuid) -> laravel::Result<()> {
        db::query!(
            "UPDATE webhook_deliveries
             SET status = 'failed',
                 last_error = COALESCE(last_error, 'This delivery did not finish. Replay it to try again.'),
                 next_retry_at = NULL, updated_at = now()
             WHERE id = {delivery_id} AND workspace_id = {workspace_id} AND status = 'pending'"
        )
        .update()
        .await?;
        Ok(())
    }

    pub async fn fetch_endpoint_for_delivery(
        workspace_id: Uuid,
        endpoint_id: Uuid,
    ) -> laravel::Result<WebhookEndpoint> {
        db::query!(
            "SELECT id, workspace_id, url, description, secret_hash, signing_secret_encrypted,
                    secret_last4, is_active, deleted_at, created_at, updated_at
             FROM webhook_endpoints
             WHERE id = {endpoint_id} AND workspace_id = {workspace_id}"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Webhook endpoint not found"))
    }

    /// Verifies and deduplicates an inbound webhook event, then dispatches `ProcessInboundWebhookJob`.
    /// Returns `(inbound_event_id, deduplicated)`.
    pub async fn accept_inbound(
        provider: &str,
        external_event_id: &str,
        event_type: &str,
        workspace_id: Option<Uuid>,
        payload: Value,
    ) -> laravel::Result<(Uuid, bool)> {
        let provider = provider.trim().to_ascii_lowercase();
        let external_event_id = external_event_id.trim().to_string();
        let event_type = event_type.trim().to_string();
        if provider.is_empty() || external_event_id.is_empty() || event_type.is_empty() {
            return Err(laravel::Error::msg(
                "Inbound webhook requires non-empty provider, external_event_id, and event_type",
            ));
        }

        let new_id = str::uuid();
        let inserted: Option<Uuid> = with_admin_context(async move || {
            let row: Option<Uuid> = db::query!(
                "INSERT INTO inbound_webhook_events (
                     id, provider, external_event_id, workspace_id, event_type, payload, status
                 )
                 VALUES ({new_id}, {provider}, {external_event_id}, {workspace_id}, {event_type}, {payload}, 'received')
                 ON CONFLICT (provider, external_event_id) DO NOTHING
                 RETURNING id"
            )
            .scalar()
            .await?;
            Ok(row)
        })
        .await?;

        if let Some(event_id) = inserted {
            ProcessInboundWebhookJob {
                inbound_event_id: event_id,
            }
            .dispatch()
            .await?;
            Ok((event_id, false))
        } else {
            Ok((new_id, true))
        }
    }
}

#[derive(Debug, Clone, Serialize, db::FromRow)]
pub struct WorkspaceApiTokenView {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    pub token_last4: String,
    #[db(json)]
    pub scopes: Vec<String>,
    pub last_used_at: Option<Timestamp>,
    pub expires_at: Option<Timestamp>,
    pub revoked_at: Option<Timestamp>,
    pub created_by: Option<String>,
    pub created_by_name: Option<String>,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone, Serialize)]
pub struct CreatedWorkspaceApiToken {
    pub token: WorkspaceApiTokenView,
    /// Plaintext bearer token returned ONCE on creation.
    pub plaintext_token: String,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
pub enum ApiTokenLifetime {
    #[serde(rename = "90_days")]
    NinetyDays,
    #[default]
    #[serde(rename = "1_year")]
    OneYear,
    #[serde(rename = "never")]
    NoEnd,
}

impl ApiTokenLifetime {
    fn interval(self) -> Option<&'static str> {
        match self {
            Self::NinetyDays => Some("90 days"),
            Self::OneYear => Some("1 year"),
            Self::NoEnd => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AuthenticatedApiToken {
    pub id: Uuid,
    pub workspace_id: Uuid,
}

pub struct WorkspaceApiTokenService;

// Adding a scope here is a security contract change: pair it with a consuming endpoint, tests and a migration that adds
// it to `workspace_api_tokens_scopes_check`.
pub const TAX_READ_API_TOKEN_SCOPE: &str = "tax:read";
pub const CANONICAL_API_TOKEN_SCOPES: &[&str] = &[TAX_READ_API_TOKEN_SCOPE];

pub(crate) fn canonicalize_api_token_scopes(scopes: Vec<String>) -> Result<Vec<String>, String> {
    if scopes.is_empty() {
        return Ok(vec![TAX_READ_API_TOKEN_SCOPE.to_string()]);
    }

    for scope in &scopes {
        if scope == "*" {
            return Err(format!(
                "Wildcard API token scope `*` is not supported; supported scopes: {}",
                CANONICAL_API_TOKEN_SCOPES.join(", ")
            ));
        }
        if !CANONICAL_API_TOKEN_SCOPES.contains(&scope.as_str()) {
            return Err(format!(
                "Unsupported API token scope `{scope}`; supported scopes: {}",
                CANONICAL_API_TOKEN_SCOPES.join(", ")
            ));
        }
    }

    Ok(scopes)
}

impl WorkspaceApiTokenService {
    pub async fn create(
        workspace_id: Uuid,
        actor_user_id: i64,
        name: &str,
        scopes: Vec<String>,
        lifetime: ApiTokenLifetime,
    ) -> laravel::Result<CreatedWorkspaceApiToken> {
        assert_not_practice(workspace_id).await?;
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err(laravel::Error::msg("API token name cannot be empty"));
        }
        let scopes = canonicalize_api_token_scopes(scopes).map_err(laravel::Error::msg)?;

        let plaintext_token = generate_secret("bks");
        let token_hash = sha256_hex(&plaintext_token);
        let token_last4 = plaintext_token[plaintext_token.len() - 4..].to_string();
        let id = str::uuid();

        let scopes_csv = scopes.join(",");
        let interval = lifetime.interval();
        let token: WorkspaceApiTokenView = db::query!(
            "INSERT INTO workspace_api_tokens (
                 id, workspace_id, name, token_hash, token_last4, scopes, expires_at, created_by
             )
             VALUES ({id}, {workspace_id}, {name}, {token_hash}, {token_last4}, string_to_array({scopes_csv}, ','),
                     now() + {interval}::interval, {actor_user_id})
             RETURNING id, workspace_id, name, token_last4, to_json(scopes) AS scopes, last_used_at, expires_at, revoked_at, created_at,
                       created_by::text AS created_by, (SELECT name FROM users WHERE users.id = created_by) AS created_by_name"
        )
        .insert_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Failed to create workspace API token"))?;

        Ok(CreatedWorkspaceApiToken { token, plaintext_token })
    }

    pub async fn list(workspace_id: Uuid) -> laravel::Result<Vec<WorkspaceApiTokenView>> {
        db::query!(
            "SELECT id, workspace_id, name, token_last4, to_json(scopes) AS scopes, last_used_at, expires_at, revoked_at, created_at,
                    created_by::text AS created_by, (SELECT name FROM users WHERE users.id = created_by) AS created_by_name
             FROM workspace_api_tokens
             WHERE workspace_id = {workspace_id}
             ORDER BY created_at DESC"
        )
        .select_as()
        .await
    }

    pub async fn revoke(workspace_id: Uuid, token_id: Uuid) -> laravel::Result<WorkspaceApiTokenView> {
        db::query!(
            "UPDATE workspace_api_tokens
             SET revoked_at = now()
             WHERE id = {token_id} AND workspace_id = {workspace_id} AND revoked_at IS NULL
             RETURNING id, workspace_id, name, token_last4, to_json(scopes) AS scopes, last_used_at, expires_at, revoked_at, created_at,
                       created_by::text AS created_by, (SELECT name FROM users WHERE users.id = created_by) AS created_by_name"
        )
        .update_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Active workspace API token not found"))
    }

    /// Revokes the tokens that a removed member may still hold.
    pub async fn revoke_all_by(workspace_id: Uuid, creator_user_id: i64, actor_user_id: i64) -> laravel::Result<()> {
        db::query!(
            "WITH revoked AS (
                 UPDATE workspace_api_tokens
                 SET revoked_at = now()
                 WHERE workspace_id = {workspace_id} AND created_by = {creator_user_id} AND revoked_at IS NULL
                 RETURNING id, name
             )
             INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type, entity_id, metadata)
             SELECT gen_random_uuid(), {workspace_id}, {actor_user_id}, 'api_token.revoked', 'workspace_api_token', id,
                    jsonb_build_object('name', name)
             FROM revoked"
        )
        .insert()
        .await?;
        Ok(())
    }

    /// Authenticates a Bearer token for a workspace slug and verifies it carries `required_scope`. The inner error is
    /// the reason for the client.
    pub async fn authenticate_for_workspace(
        workspace_slug: &str,
        bearer_token: &str,
        required_scope: &str,
    ) -> laravel::Result<Result<AuthenticatedApiToken, &'static str>> {
        let token_hash = sha256_hex(bearer_token.trim());
        let slug = workspace_slug.to_string();
        let required_scope = required_scope.to_string();

        with_admin_context(async move || {
            #[derive(db::FromRow)]
            struct VerifiedTokenRow {
                token_id: Uuid,
                workspace_id: Uuid,
                #[db(json)]
                scopes: Vec<String>,
                has_ended: bool,
            }

            let found: Option<VerifiedTokenRow> = db::query!(
                "SELECT t.id AS token_id, t.workspace_id, to_json(t.scopes) AS scopes,
                        COALESCE(t.expires_at <= now(), FALSE) AS has_ended
                 FROM workspace_api_tokens t
                 INNER JOIN workspaces w ON w.id = t.workspace_id
                 WHERE w.slug = {slug}
                   AND t.token_hash = {token_hash}
                   AND t.revoked_at IS NULL"
            )
            .select_one_as()
            .await?;

            let Some(found) = found.filter(|token| token.scopes.contains(&required_scope)) else {
                return Ok(Err("Invalid or revoked workspace API token"));
            };
            if found.has_ended {
                return Ok(Err("This API token has ended. Create a new one in Settings."));
            }

            let token_id = found.token_id;
            db::query!("UPDATE workspace_api_tokens SET last_used_at = now() WHERE id = {token_id}")
                .update()
                .await?;

            Ok(Ok(AuthenticatedApiToken {
                id: token_id,
                workspace_id: found.workspace_id,
            }))
        })
        .await
    }
}
