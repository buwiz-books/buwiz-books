use std::time::Duration;

use laravel::auth::{Auth, Authorizable};
use laravel::db::{self, Json as DbJson};
use laravel::http::{Json, Request};
use laravel::numeric::Decimal;
use laravel::rate_limit::{self, Limit};
use laravel::str::Uuid;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::ai::{AiError, ROUTABLE_TASKS, providers, usage};
use crate::config::services::AiLimits;
use crate::http::handlers::ai_models::sent;
use crate::http::handlers::ai_switches::switches_payload;
use crate::http::handlers::workspaces::current_workspace;
use crate::models::{
    AiCapability, AiCapabilityDefault, AiConnection, AiModel, AiProviderKind, User, WorkspacePolicy, WorkspaceRole,
};
use crate::tenancy::with_workspace_context;

/// The workspace owner or admin managing AI settings for the current request.
#[derive(Clone, Copy)]
pub struct AiAdmin {
    pub ws_id: Uuid,
    pub user_id: i64,
    pub role: WorkspaceRole,
}

impl AiAdmin {
    pub async fn from_request(auth: &Auth<User>, request: &Request) -> laravel::Result<Self> {
        let Some(user) = auth.user().await? else {
            laravel::abort!(401, "Authentication required");
        };
        let current = current_workspace(request)?;
        user.authorize(WorkspacePolicy::manage_settings, &current.workspace)
            .await?;
        Ok(Self {
            ws_id: current.workspace.id,
            user_id: user.id as i64,
            role: current.role,
        })
    }

    /// Connection tests and verifications call the provider on the workspace's key, so they are
    /// throttled per user and per workspace even when no monthly cap is set.
    pub async fn throttle_provider_calls(&self) -> laravel::Result<()> {
        rate_limit::attempt(&format!("ai-checks:user:{}", self.user_id), Limit::per_minute(10)).await??;
        rate_limit::attempt(&format!("ai-checks:workspace:{}", self.ws_id), Limit::per_hour(60)).await??;
        Ok(())
    }

    /// Runs a read in the workspace's transaction; it does not queue behind writes.
    pub async fn read<T, F, Fut>(self, f: F) -> laravel::Result<T>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = laravel::Result<T>>,
    {
        with_workspace_context(self.ws_id, Some(self.user_id), self.role, async move |_ctx| f().await).await
    }

    /// Runs a write in the workspace's transaction, one AI settings write per workspace at a time.
    /// A chain save checks its models and then writes, and a model or connection change prunes
    /// chains after it lands; interleaved, the save would keep a model that had just been pruned.
    pub async fn run<T, F, Fut>(self, f: F) -> laravel::Result<T>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = laravel::Result<T>>,
    {
        let lock_key = format!("ai-settings:{}", self.ws_id);
        self.read(async move || {
            db::query!("SELECT pg_advisory_xact_lock(hashtextextended({lock_key}, 0))")
                .statement()
                .await?;
            f().await
        })
        .await
    }
}

/// How long a settings request waits for a provider, retries included. It ends early enough for the
/// request to save what happened.
const PROVIDER_WAIT: Duration = Duration::from_secs(25);

pub async fn wait_for_provider<T>(call: impl Future<Output = Result<T, AiError>>) -> Result<T, AiError> {
    tokio::time::timeout(PROVIDER_WAIT, call)
        .await
        .unwrap_or(Err(AiError::Timeout))
}

pub fn parse_json<T: serde::de::DeserializeOwned>(request: &Request) -> laravel::Result<T> {
    crate::http::json::parse_json(request)
}

#[derive(db::FromRow)]
struct BudgetRow {
    daily_budget_usd: String,
    daily_limit_usd: String,
    server_limits_day: bool,
    budget_usd: Option<String>,
    request_cap: Option<i32>,
}

#[derive(db::FromRow)]
struct TaskOverrideRow {
    task: String,
    model_ids: DbJson<Vec<Uuid>>,
}

/// Everything the Settings → AI tab renders. Keys are never included: connections carry only their mask.
pub async fn settings_payload(ws_id: Uuid) -> laravel::Result<Value> {
    let connections: Vec<AiConnection> = db::query!(
        "SELECT * FROM ai_connections
         WHERE workspace_id = {ws_id} AND revoked_at IS NULL
         ORDER BY created_at, id"
    )
    .select_as()
    .await?;
    let models: Vec<AiModel> = db::query!(
        "SELECT m.* FROM ai_models m
         INNER JOIN ai_connections c ON c.id = m.connection_id AND c.revoked_at IS NULL
         WHERE m.workspace_id = {ws_id}
         ORDER BY m.created_at, m.id"
    )
    .select_as()
    .await?;
    let defaults: Vec<AiCapabilityDefault> =
        db::query!("SELECT * FROM ai_capability_defaults WHERE workspace_id = {ws_id}")
            .select_as()
            .await?;
    let task_override_rows: Vec<TaskOverrideRow> =
        db::query!("SELECT task, model_ids FROM ai_task_overrides WHERE workspace_id = {ws_id}")
            .select_as()
            .await?;
    let business_max = laravel::config().section::<AiLimits>().for_business();
    let budget: Option<BudgetRow> = db::query!(
        "SELECT ai_daily_budget_usd::text AS daily_budget_usd,
                LEAST(ai_daily_budget_usd, {business_max}::numeric)::text AS daily_limit_usd,
                {business_max}::numeric < ai_daily_budget_usd AS server_limits_day,
                ai_monthly_budget_usd::text AS budget_usd,
                ai_monthly_request_cap AS request_cap
         FROM workspaces WHERE id = {ws_id}"
    )
    .select_one_as()
    .await?;
    let budget = budget.ok_or_else(|| laravel::Error::msg("AI limits missing"))?;

    let model_items: Vec<Value> = models
        .iter()
        .map(|model| {
            let kind = connections
                .iter()
                .find(|connection| connection.id == model.connection_id)
                .and_then(AiConnection::provider_kind);
            let servable: Vec<&str> = AiCapability::ALL
                .into_iter()
                .filter(|capability| kind.is_some_and(|kind| providers::serves(kind, &model.model_id, *capability)))
                .map(AiCapability::as_str)
                .collect();
            let mut item = json!(model);
            item["servable_capabilities"] = json!(servable);
            item
        })
        .collect();

    let defaults: serde_json::Map<String, Value> = AiCapability::ALL
        .iter()
        .map(|capability| {
            let ids: Vec<Uuid> = defaults
                .iter()
                .find(|row| row.capability == capability.as_str())
                .map(|row| {
                    row.model_ids
                        .0
                        .iter()
                        .copied()
                        .filter(|id| models.iter().any(|m| m.id == *id && m.declares(*capability)))
                        .collect()
                })
                .unwrap_or_default();
            (capability.as_str().to_string(), json!(ids))
        })
        .collect();

    let task_overrides: serde_json::Map<String, Value> = ROUTABLE_TASKS
        .iter()
        .map(|spec| {
            let ids: Vec<Uuid> = task_override_rows
                .iter()
                .find(|row| row.task == spec.name.as_str())
                .map(|row| {
                    row.model_ids
                        .0
                        .iter()
                        .copied()
                        .filter(|id| models.iter().any(|m| m.id == *id && m.declares(spec.capability)))
                        .collect()
                })
                .unwrap_or_default();
            (spec.name.as_str().to_string(), json!(ids))
        })
        .collect();

    Ok(json!({
        "switches": switches_payload(ws_id).await?,
        "connections": connections,
        "models": model_items,
        "defaults": defaults,
        "task_overrides": task_overrides,
        "tasks": ROUTABLE_TASKS
            .iter()
            .map(|spec| json!({
                "name": spec.name.as_str(),
                "capability": spec.capability.as_str(),
                "label": spec.label,
                "hint": spec.hint,
            }))
            .collect::<Vec<_>>(),
        "budget": {
            "daily_budget_usd": budget.daily_budget_usd,
            "daily_limit_usd": budget.daily_limit_usd,
            "server_limits_day": budget.server_limits_day,
            "monthly_budget_usd": budget.budget_usd,
            "monthly_request_cap": budget.request_cap,
        },
        "usage": usage::this_month(ws_id).await?,
        "used_today_usd": usage::used_today(ws_id).await?,
        "provider_kinds": AiProviderKind::ALL
            .iter()
            .filter(|kind| **kind != AiProviderKind::Classifier)
            .map(|kind| json!({
                "kind": kind.as_str(),
                "requires_base_url": kind.requires_base_url(),
                "default_base_url": kind.default_base_url(),
            }))
            .collect::<Vec<_>>(),
        "capabilities": AiCapability::ALL.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
    }))
}

pub async fn show(auth: Auth<User>, request: Request) -> laravel::Result<Json<Value>> {
    let admin = AiAdmin::from_request(&auth, &request).await?;
    let payload = admin.read(async move || settings_payload(admin.ws_id).await).await?;
    Ok(Json(payload))
}

#[derive(Deserialize)]
struct UpdateBudgetPayload {
    #[serde(default, deserialize_with = "sent")]
    daily_budget_usd: Option<Option<String>>,
    #[serde(default, deserialize_with = "sent")]
    monthly_budget_usd: Option<Option<String>>,
    #[serde(default, deserialize_with = "sent")]
    monthly_request_cap: Option<Option<i32>>,
}

/// Changes the workspace's AI limits. A limit that was left out stays as it is. `null` removes a monthly
/// limit; the daily limit always has an amount.
pub async fn update(auth: Auth<User>, request: Request) -> laravel::Result<Json<Value>> {
    let admin = AiAdmin::from_request(&auth, &request).await?;
    let payload: UpdateBudgetPayload = parse_json(&request)?;

    let daily_budget: Option<Decimal> = match payload.daily_budget_usd {
        None => None,
        Some(raw) => match raw
            .as_deref()
            .map(|raw| raw.trim().parse::<Decimal>().map(|value| value.round(2)))
        {
            Some(Ok(value)) if value >= Decimal::from(0) && value < Decimal::from(10_000_000_000_i64) => Some(value),
            _ => laravel::abort!(
                422,
                "The most money for one day must be an amount in USD, zero or more."
            ),
        },
    };
    let changes_budget = payload.monthly_budget_usd.is_some();
    let budget = match payload.monthly_budget_usd.flatten().as_deref().map(str::trim) {
        None | Some("") => None,
        Some(raw) => match raw.parse::<Decimal>().map(|value| value.round(2)) {
            Ok(value) if value >= Decimal::from(0) && value < Decimal::from(10_000_000_000_i64) => Some(value),
            _ => laravel::abort!(422, "Monthly budget must be a non-negative amount in USD."),
        },
    };
    let changes_cap = payload.monthly_request_cap.is_some();
    let cap = payload.monthly_request_cap.flatten();
    if cap.is_some_and(|cap| cap < 0) {
        laravel::abort!(422, "Monthly request cap must be zero or more.");
    }
    let ws_id = admin.ws_id;

    let payload = admin
        .run(async move || {
            db::query!(
                "UPDATE workspaces
                 SET ai_daily_budget_usd = COALESCE({daily_budget}::numeric, ai_daily_budget_usd),
                     ai_monthly_budget_usd =
                         CASE WHEN {changes_budget} THEN round({budget}::numeric, 2) ELSE ai_monthly_budget_usd END,
                     ai_monthly_request_cap =
                         CASE WHEN {changes_cap} THEN {cap}::integer ELSE ai_monthly_request_cap END,
                     updated_at = now()
                 WHERE id = {ws_id}"
            )
            .update()
            .await?;
            settings_payload(ws_id).await
        })
        .await?;
    Ok(Json(payload))
}

/// Keeps only the models that exist in this workspace, are enabled, declare `capability`, and
/// belong to a provider that can do its work. The error names the first model that does not.
pub async fn declared_model_ids(
    ws_id: Uuid,
    capability: AiCapability,
    requested: &[Uuid],
) -> laravel::Result<Result<Vec<Uuid>, String>> {
    let models: Vec<AiModel> = db::query!(
        "SELECT m.* FROM ai_models m
         INNER JOIN ai_connections c ON c.id = m.connection_id AND c.revoked_at IS NULL
         WHERE m.workspace_id = {ws_id}"
    )
    .select_as()
    .await?;
    let connections: Vec<AiConnection> =
        db::query!("SELECT * FROM ai_connections WHERE workspace_id = {ws_id} AND revoked_at IS NULL")
            .select_as()
            .await?;
    let serves = |model: &AiModel| {
        connections
            .iter()
            .find(|connection| connection.id == model.connection_id)
            .and_then(AiConnection::provider_kind)
            .is_some_and(|kind| providers::serves(kind, &model.model_id, capability))
    };
    let mut ids: Vec<Uuid> = Vec::new();
    for id in requested {
        let model = models.iter().find(|m| m.id == *id);
        if !model.is_some_and(|m| m.enabled && m.declares(capability) && serves(m)) {
            let name = model.map_or("This model", |m| m.display_name.as_deref().unwrap_or(&m.model_id));
            return Ok(Err(format!(
                "{name} cannot be chosen for {capability}: the model must be enabled and declare {capability}, \
                 and Books must be able to use it for that work."
            )));
        }
        if !ids.contains(id) {
            ids.push(*id);
        }
    }
    Ok(Ok(ids))
}

pub fn capability_list(raw: &[String]) -> laravel::Result<DbJson<Vec<String>>> {
    let mut capabilities: Vec<String> = Vec::new();
    for value in raw {
        let Some(capability) = AiCapability::parse(value) else {
            laravel::abort!(422, "Unknown capability: {value}");
        };
        let name = capability.as_str().to_string();
        if !capabilities.contains(&name) {
            capabilities.push(name);
        }
    }
    Ok(DbJson(capabilities))
}
