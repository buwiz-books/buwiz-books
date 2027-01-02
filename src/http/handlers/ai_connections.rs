use laravel::auth::Auth;
use laravel::db;
use laravel::http::{Json, Request, StatusCode};
use laravel::prelude::Params;
use laravel::str::{self, Uuid};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::ai::providers::validate_systemone_base_url;
use crate::http::handlers::ai_models::{Prune, prune_from_chains};
use crate::http::handlers::ai_settings::{AiAdmin, parse_json, settings_payload};
use crate::http::outbound::validate_outbound_url;
use crate::models::{AiConnection, AiProviderKind, GoesOut, User, Workspace, encrypt_api_key, mask_api_key};

const MAX_CONNECTIONS: i64 = 20;

#[derive(Deserialize)]
pub struct AiResourceParam {
    #[allow(dead_code)]
    slug: String,
    pub id: Uuid,
}

#[derive(Deserialize)]
struct StoreConnectionPayload {
    kind: String,
    label: String,
    #[serde(default)]
    base_url: Option<String>,
    api_key: String,
    #[serde(default = "default_true")]
    supports_json_schema: bool,
}

#[derive(Deserialize)]
struct UpdateConnectionPayload {
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    supports_json_schema: Option<bool>,
}

fn default_true() -> bool {
    true
}

fn clean_label(raw: &str) -> laravel::Result<String> {
    let label = raw.trim();
    if label.is_empty() || label.chars().count() > 80 {
        laravel::abort!(422, "Name must be between 1 and 80 characters.");
    }
    Ok(label.to_string())
}

fn clean_api_key(raw: &str) -> laravel::Result<String> {
    let key = raw.trim();
    if key.is_empty() || key.len() > 1000 || key.chars().any(char::is_whitespace) {
        laravel::abort!(422, "Enter the provider's API key.");
    }
    Ok(key.to_string())
}

/// Compatible servers need their own base URL; first-party providers always use their official one.
fn clean_base_url(kind: AiProviderKind, raw: Option<&str>) -> laravel::Result<Option<String>> {
    if !kind.requires_base_url() {
        return Ok(None);
    }
    let url = raw.map(str::trim).unwrap_or_default().trim_end_matches('/');
    if url.is_empty() {
        laravel::abort!(422, "Base URL is required for a compatible provider.");
    }
    if url.chars().any(char::is_whitespace) || url.contains('?') || url.contains('#') {
        laravel::abort!(
            422,
            "Base URL must not contain whitespace, a query string, or a fragment."
        );
    }
    if kind == AiProviderKind::SystemOneCompatible {
        return match validate_systemone_base_url(url, laravel::config().app.env.is_local()) {
            Ok(canonical) => Ok(Some(canonical)),
            Err(message) => laravel::abort!(422, "{message}"),
        };
    }
    if let Err(err) = validate_outbound_url(url, laravel::config().app.env.is_local()) {
        laravel::abort!(422, "Base URL is not allowed: {err}");
    }
    Ok(Some(url.to_string()))
}

/// The scheme, host and port of a base URL: a saved key goes only where it was entered for.
fn origin(base_url: Option<&str>) -> Option<(String, String, u16)> {
    let url = validate_outbound_url(base_url?, laravel::config().app.env.is_local()).ok()?;
    let (scheme, _) = url.normalized.split_once("://")?;
    Some((scheme.to_ascii_lowercase(), url.host, url.port))
}

/// Adds one entry to the activity log. Call it in the transaction of the change that it records. `details` never holds
/// the key.
async fn log_connection(admin: AiAdmin, action: &str, id: Uuid, details: Value) -> laravel::Result<()> {
    let log_id = str::uuid();
    let AiAdmin { ws_id, user_id, .. } = admin;
    db::query!(
        "INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type, entity_id, metadata)
         VALUES ({log_id}, {ws_id}, {user_id}, {action}, 'ai_connection', {id}, {details})"
    )
    .insert()
    .await?;
    Ok(())
}

pub async fn store(auth: Auth<User>, request: Request) -> laravel::Result<(StatusCode, Json<Value>)> {
    let admin = AiAdmin::from_request(&auth, &request).await?;
    let payload: StoreConnectionPayload = parse_json(&request)?;

    let Some(kind) = AiProviderKind::parse(&payload.kind).filter(|k| *k != AiProviderKind::Classifier) else {
        laravel::abort!(
            422,
            "Choose OpenAI, OpenAI-compatible, Anthropic, Gemini, SubQ or System One-compatible."
        );
    };
    let label = clean_label(&payload.label)?;
    let base_url = clean_base_url(kind, payload.base_url.as_deref())?;
    let api_key = clean_api_key(&payload.api_key)?;
    let encrypted = encrypt_api_key(&api_key)?;
    let mask = mask_api_key(&api_key);
    let kind = kind.as_str();
    let supports_json_schema = payload.supports_json_schema;
    let id = str::uuid();
    let AiAdmin { ws_id, user_id, .. } = admin;

    let payload = admin
        .run(async move || {
            Workspace::assert_may_send(ws_id, GoesOut::AiConnection).await?;
            let connections: Option<i64> =
                db::query!("SELECT COUNT(*) FROM ai_connections WHERE workspace_id = {ws_id}")
                    .scalar()
                    .await?;
            if connections.unwrap_or(0) >= MAX_CONNECTIONS {
                laravel::abort!(
                    422,
                    "This workspace has {MAX_CONNECTIONS} AI connections, which is the most it can have. Remove one first."
                );
            }
            db::query!(
                "INSERT INTO ai_connections
                     (id, workspace_id, kind, label, base_url, api_key_encrypted, key_mask, supports_json_schema, created_by)
                 VALUES ({id}, {ws_id}, {kind}, {label}, {base_url}, {encrypted}, {mask}, {supports_json_schema}, {user_id})"
            )
            .insert()
            .await?;
            let details = json!({ "kind": kind, "label": label, "base_url": base_url });
            log_connection(admin, "ai_connection.created", id, details).await?;
            settings_payload(ws_id).await
        })
        .await?;
    Ok((StatusCode::CREATED, Json(with_id(payload, "connection_id", id))))
}

pub async fn update(
    auth: Auth<User>,
    Params(AiResourceParam { id, .. }): Params<AiResourceParam>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let admin = AiAdmin::from_request(&auth, &request).await?;
    let payload: UpdateConnectionPayload = parse_json(&request)?;
    let ws_id = admin.ws_id;

    let payload = admin
        .run(async move || {
            Workspace::assert_may_send(ws_id, GoesOut::AiConnection).await?;
            let connection = find_connection(ws_id, id).await?;
            let Some(kind) = connection.provider_kind() else {
                laravel::abort!(422, "Unknown provider kind.");
            };
            let label = match payload.label.as_deref() {
                Some(raw) => clean_label(raw)?,
                None => connection.label.clone(),
            };
            let base_url = match payload.base_url.as_deref() {
                Some(raw) => clean_base_url(kind, Some(raw))?,
                None => connection.base_url.clone(),
            };
            let endpoint_changed = base_url != connection.base_url;
            let (encrypted, mask, key_replaced) = match payload.api_key.as_deref() {
                Some(raw) if !raw.trim().is_empty() => {
                    let key = clean_api_key(raw)?;
                    (encrypt_api_key(&key)?, mask_api_key(&key), true)
                }
                _ if endpoint_changed && origin(base_url.as_deref()) != origin(connection.base_url.as_deref()) => {
                    laravel::abort!(422, "Enter the API key again for the new address.");
                }
                _ => (connection.api_key_encrypted.clone(), connection.key_mask.clone(), false),
            };
            let needs_new_checks = key_replaced || endpoint_changed;
            let supports_json_schema = payload.supports_json_schema.unwrap_or(connection.supports_json_schema);

            db::query!(
                "UPDATE ai_connections
                 SET label = {label},
                     base_url = {base_url},
                     api_key_encrypted = {encrypted},
                     key_mask = {mask},
                     supports_json_schema = {supports_json_schema},
                     status = CASE WHEN {needs_new_checks} THEN 'untested' ELSE status END,
                     updated_at = now()
                 WHERE workspace_id = {ws_id} AND id = {id}"
            )
            .update()
            .await?;
            if needs_new_checks {
                db::query!(
                    "UPDATE ai_models SET verified_capabilities = '[]'::jsonb, updated_at = now()
                     WHERE workspace_id = {ws_id} AND connection_id = {id}"
                )
                .update()
                .await?;
            }
            let details = json!({
                "kind": connection.kind,
                "label": label,
                "base_url": base_url,
                "key_replaced": key_replaced,
            });
            log_connection(admin, "ai_connection.updated", id, details).await?;
            settings_payload(ws_id).await
        })
        .await?;
    Ok(Json(payload))
}

pub async fn destroy(
    auth: Auth<User>,
    Params(AiResourceParam { id, .. }): Params<AiResourceParam>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let admin = AiAdmin::from_request(&auth, &request).await?;
    let ws_id = admin.ws_id;

    let payload = admin
        .run(async move || {
            let connection = find_connection(ws_id, id).await?;
            let cascaded_models: Vec<Uuid> =
                db::query!("SELECT id FROM ai_models WHERE workspace_id = {ws_id} AND connection_id = {id}")
                    .select_as()
                    .await?;
            db::query!("DELETE FROM ai_connections WHERE workspace_id = {ws_id} AND id = {id}")
                .delete()
                .await?;
            prune_from_chains(ws_id, Prune::Gone(&cascaded_models)).await?;
            let details = json!({
                "kind": connection.kind,
                "label": connection.label,
                "base_url": connection.base_url,
            });
            log_connection(admin, "ai_connection.deleted", id, details).await?;
            settings_payload(ws_id).await
        })
        .await?;
    Ok(Json(payload))
}

pub async fn find_connection(ws_id: Uuid, id: Uuid) -> laravel::Result<AiConnection> {
    let connection: Option<AiConnection> = db::query!(
        "SELECT * FROM ai_connections
         WHERE workspace_id = {ws_id} AND id = {id} AND revoked_at IS NULL"
    )
    .select_one_as()
    .await?;
    match connection {
        Some(connection) => Ok(connection),
        None => laravel::abort!(404, "AI connection not found."),
    }
}

pub fn with_id(mut payload: Value, key: &str, id: Uuid) -> Value {
    payload[key] = Value::String(id.to_string());
    payload
}
