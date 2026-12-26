use laravel::auth::Auth;
use laravel::db::{self, Json as DbJson};
use laravel::http::{Json, Request, StatusCode};
use laravel::numeric::Decimal;
use laravel::prelude::Params;
use laravel::str::{self, Uuid};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::http::handlers::ai_connections::{AiResourceParam, find_connection, with_id};
use crate::http::handlers::ai_settings::{AiAdmin, capability_list, parse_json, settings_payload};
use crate::models::{AiModel, User};

const MAX_MODELS: i64 = 100;

#[derive(Deserialize)]
struct StoreModelPayload {
    connection_id: Uuid,
    model_id: String,
    #[serde(flatten)]
    fields: ModelFields,
}

/// The editable fields of a model. An update keeps the fields that were left out; `null` clears a
/// name or a price.
#[derive(Deserialize)]
struct ModelFields {
    #[serde(default, deserialize_with = "sent")]
    display_name: Option<Option<String>>,
    #[serde(default, deserialize_with = "sent")]
    capabilities: Option<Vec<String>>,
    #[serde(default, deserialize_with = "sent")]
    enabled: Option<bool>,
    #[serde(default, deserialize_with = "sent")]
    input_price_per_mtok: Option<Option<String>>,
    #[serde(default, deserialize_with = "sent")]
    output_price_per_mtok: Option<Option<String>>,
    #[serde(default, deserialize_with = "sent")]
    image_price: Option<Option<String>>,
}

/// Keeps a field sent as `null` apart from one that was left out.
pub(crate) fn sent<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

struct CleanFields {
    display_name: Option<Option<String>>,
    capabilities: Option<DbJson<Vec<String>>>,
    enabled: Option<bool>,
    input_price: Option<Option<String>>,
    output_price: Option<Option<String>>,
    image_price: Option<Option<String>>,
}

impl ModelFields {
    fn clean(self) -> laravel::Result<CleanFields> {
        Ok(CleanFields {
            display_name: self.display_name.map(display_name).transpose()?,
            capabilities: self.capabilities.as_deref().map(capability_list).transpose()?,
            enabled: self.enabled,
            input_price: self.input_price_per_mtok.map(price).transpose()?,
            output_price: self.output_price_per_mtok.map(price).transpose()?,
            image_price: self.image_price.map(price).transpose()?,
        })
    }
}

fn display_name(raw: Option<String>) -> laravel::Result<Option<String>> {
    let name = raw.map(|name| name.trim().to_string()).filter(|name| !name.is_empty());
    if name.as_ref().is_some_and(|name| name.chars().count() > 120) {
        laravel::abort!(422, "Display name must be 120 characters or fewer.");
    }
    Ok(name)
}

/// An unknown price stays NULL so spend is reported as unknown rather than zero.
fn price(raw: Option<String>) -> laravel::Result<Option<String>> {
    match raw.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(value) => match value.parse::<f64>() {
            Ok(parsed) if parsed.is_finite() && (0.0..1_000_000.0).contains(&parsed) => Ok(Some(value.to_string())),
            _ => laravel::abort!(422, "Prices must be non-negative USD amounts."),
        },
    }
}

/// The cost of a call needs both token prices. With only one, the budget would count the other side as free.
fn check_token_prices(input_price: Option<&str>, output_price: Option<&str>) -> laravel::Result<()> {
    if input_price.is_some() != output_price.is_some() {
        laravel::abort!(
            422,
            "Enter both token prices, or leave both empty. Use 0 for a side that is free."
        );
    }
    Ok(())
}

pub async fn store(auth: Auth<User>, request: Request) -> laravel::Result<(StatusCode, Json<Value>)> {
    let admin = AiAdmin::from_request(&auth, &request).await?;
    let payload: StoreModelPayload = parse_json(&request)?;
    let model_id = payload.model_id.trim().to_string();
    if model_id.is_empty() || model_id.chars().count() > 200 {
        laravel::abort!(422, "Enter the provider's model ID.");
    }
    let fields = payload.fields.clean()?;
    let connection_id = payload.connection_id;
    let ws_id = admin.ws_id;
    let id = str::uuid();

    let payload = admin
        .run(async move || {
            find_connection(ws_id, connection_id).await?;
            let existing: Option<Uuid> = db::query!(
                "SELECT id FROM ai_models
                 WHERE workspace_id = {ws_id} AND connection_id = {connection_id} AND model_id = {model_id}"
            )
            .select_one_as()
            .await?;
            if existing.is_some() {
                laravel::abort!(422, "That model is already added to this connection.");
            }
            let models: Option<i64> = db::query!("SELECT COUNT(*) FROM ai_models WHERE workspace_id = {ws_id}")
                .scalar()
                .await?;
            if models.unwrap_or(0) >= MAX_MODELS {
                laravel::abort!(
                    422,
                    "This workspace has {MAX_MODELS} AI models, which is the most it can have. Remove one first."
                );
            }
            let CleanFields {
                display_name,
                capabilities,
                enabled,
                input_price,
                output_price,
                image_price,
            } = fields;
            let display_name = display_name.flatten();
            let capabilities = capabilities.unwrap_or(DbJson(Vec::new()));
            let enabled = enabled.unwrap_or(true);
            let input_price = input_price.flatten();
            let output_price = output_price.flatten();
            check_token_prices(input_price.as_deref(), output_price.as_deref())?;
            let image_price = image_price.flatten();
            db::query!(
                "INSERT INTO ai_models
                     (id, workspace_id, connection_id, model_id, display_name, capabilities, enabled,
                      input_price_per_mtok, output_price_per_mtok, image_price)
                 VALUES ({id}, {ws_id}, {connection_id}, {model_id}, {display_name}, {capabilities}, {enabled},
                         {input_price}::numeric, {output_price}::numeric, {image_price}::numeric)"
            )
            .insert()
            .await?;
            settings_payload(ws_id).await
        })
        .await?;
    Ok((StatusCode::CREATED, Json(with_id(payload, "model_id", id))))
}

pub async fn update(
    auth: Auth<User>,
    Params(AiResourceParam { id, .. }): Params<AiResourceParam>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let admin = AiAdmin::from_request(&auth, &request).await?;
    let fields: ModelFields = parse_json(&request)?;
    let CleanFields {
        display_name,
        capabilities,
        enabled,
        input_price,
        output_price,
        image_price,
    } = fields.clean()?;
    let ws_id = admin.ws_id;

    let payload = admin
        .run(async move || {
            let model = find_model(ws_id, id).await?;
            let display_name = display_name.unwrap_or(model.display_name);
            let capabilities = capabilities.unwrap_or(model.capabilities);
            let enabled = enabled.unwrap_or(model.enabled);
            let changes_token_price = input_price.is_some() || output_price.is_some();
            let saved = |price: Option<Decimal>| price.map(|price| price.to_string());
            let input_price = input_price.unwrap_or_else(|| saved(model.input_price_per_mtok));
            let output_price = output_price.unwrap_or_else(|| saved(model.output_price_per_mtok));
            if changes_token_price {
                check_token_prices(input_price.as_deref(), output_price.as_deref())?;
            }
            let image_price = image_price.unwrap_or_else(|| saved(model.image_price));
            let verified = DbJson(
                model
                    .verified_capabilities
                    .0
                    .into_iter()
                    .filter(|capability| capabilities.0.contains(capability))
                    .collect::<Vec<_>>(),
            );
            db::query!(
                "UPDATE ai_models
                 SET display_name = {display_name},
                     capabilities = {capabilities},
                     verified_capabilities = {verified},
                     enabled = {enabled},
                     input_price_per_mtok = {input_price}::numeric,
                     output_price_per_mtok = {output_price}::numeric,
                     image_price = {image_price}::numeric,
                     updated_at = now()
                 WHERE workspace_id = {ws_id} AND id = {id}"
            )
            .update()
            .await?;
            if enabled {
                prune_from_chains(ws_id, Prune::Undeclared(id, &capabilities)).await?;
            } else {
                prune_from_chains(ws_id, Prune::Gone(&[id])).await?;
            }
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
            find_model(ws_id, id).await?;
            db::query!("DELETE FROM ai_models WHERE workspace_id = {ws_id} AND id = {id}")
                .delete()
                .await?;
            prune_from_chains(ws_id, Prune::Gone(&[id])).await?;
            settings_payload(ws_id).await
        })
        .await?;
    Ok(Json(payload))
}

/// Which chains models leave.
pub(crate) enum Prune<'a> {
    /// One enabled model, with what it still declares: it leaves the defaults of the other capabilities.
    /// Task overrides keep it, since chain readers skip a model that lacks the task's capability.
    Undeclared(Uuid, &'a DbJson<Vec<String>>),
    /// Disabled or deleted models: they leave every chain.
    Gone(&'a [Uuid]),
}

/// Drops models from the chains they can no longer serve, so saved chains only hold eligible models.
pub(crate) async fn prune_from_chains(ws_id: Uuid, prune: Prune<'_>) -> laravel::Result<()> {
    let (ids, declared) = match prune {
        Prune::Undeclared(id, declared) => (vec![id], Some(declared)),
        Prune::Gone(ids) => (ids.to_vec(), None),
    };
    if ids.is_empty() {
        return Ok(());
    }
    let ids: Vec<String> = ids.iter().map(Uuid::to_string).collect();
    let keep_all = declared.is_none();
    let declared = declared.cloned().unwrap_or(DbJson(Vec::new()));
    db::query!(
        "UPDATE ai_capability_defaults
         SET model_ids = model_ids - ARRAY[{...ids}]::text[], updated_at = now()
         WHERE workspace_id = {ws_id}
           AND model_ids <> model_ids - ARRAY[{...ids}]::text[]
           AND ({keep_all} OR NOT ({declared}::jsonb @> jsonb_build_array(capability)))"
    )
    .update()
    .await?;
    db::query!("DELETE FROM ai_capability_defaults WHERE workspace_id = {ws_id} AND model_ids = '[]'::jsonb")
        .delete()
        .await?;
    if keep_all {
        db::query!(
            "UPDATE ai_task_overrides
             SET model_ids = model_ids - ARRAY[{...ids}]::text[], updated_at = now()
             WHERE workspace_id = {ws_id} AND model_ids <> model_ids - ARRAY[{...ids}]::text[]"
        )
        .update()
        .await?;
        db::query!("DELETE FROM ai_task_overrides WHERE workspace_id = {ws_id} AND model_ids = '[]'::jsonb")
            .delete()
            .await?;
    }
    Ok(())
}

pub async fn find_model(ws_id: Uuid, id: Uuid) -> laravel::Result<AiModel> {
    let model: Option<AiModel> = db::query!(
        "SELECT m.* FROM ai_models m
         INNER JOIN ai_connections c ON c.id = m.connection_id AND c.revoked_at IS NULL
         WHERE m.workspace_id = {ws_id} AND m.id = {id}"
    )
    .select_one_as()
    .await?;
    match model {
        Some(model) => Ok(model),
        None => laravel::abort!(404, "AI model not found."),
    }
}
