use laravel::auth::Auth;
use laravel::db;
use laravel::http::{Json, Request};
use laravel::prelude::Params;
use laravel::str::{self, Uuid};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::ai::{AiError, AiSwitch, AiTaskName, model_labels};
use crate::assistant::plan::planning_enabled;
use crate::http::handlers::ai_settings::{AiAdmin, parse_json, settings_payload};
use crate::models::{AiCapability, User};

#[derive(Deserialize)]
pub struct SwitchParam {
    #[allow(dead_code)]
    slug: String,
    switch: String,
}

#[derive(Deserialize)]
struct UpdateSwitchPayload {
    on: bool,
}

/// Turns one use of AI on or off for the workspace.
pub async fn update(
    auth: Auth<User>,
    Params(SwitchParam { switch, .. }): Params<SwitchParam>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let admin = AiAdmin::from_request(&auth, &request).await?;
    let Some(switch) = AiSwitch::parse(&switch) else {
        laravel::abort!(404, "Unknown AI switch.");
    };
    let UpdateSwitchPayload { on } = parse_json(&request)?;
    let AiAdmin { ws_id, user_id, .. } = admin;
    let name = switch.as_str();

    let payload = admin
        .run(async move || {
            let id = str::uuid();
            let changed: Option<Uuid> = if on {
                db::query!(
                    "DELETE FROM ai_off_switches WHERE workspace_id = {ws_id} AND switch = {name} RETURNING id"
                )
            } else {
                db::query!(
                    "INSERT INTO ai_off_switches (id, workspace_id, switch, turned_off_by)
                     VALUES ({id}, {ws_id}, {name}, {user_id})
                     ON CONFLICT (workspace_id, switch) DO NOTHING
                     RETURNING id"
                )
            }
            .scalar()
            .await?;
            if let Some(changed) = changed {
                let log_id = str::uuid();
                let action = if on { "ai_switch.turned_on" } else { "ai_switch.turned_off" };
                let details = json!({ "switch": name });
                db::query!(
                    "INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type, entity_id, metadata)
                     VALUES ({log_id}, {ws_id}, {user_id}, {action}, 'ai_switch', {changed}, {details})"
                )
                .insert()
                .await?;
            }
            settings_payload(ws_id).await
        })
        .await?;
    Ok(Json(payload))
}

/// Every switch, with the models that its data goes to now. Pictures in chat can go to another model
/// than questions, so they are listed apart.
pub async fn switches_payload(ws_id: Uuid) -> laravel::Result<Vec<Value>> {
    let mut switches = Vec::new();
    for switch in AiSwitch::ALL {
        let mut chains = Vec::new();
        let mut no_price = false;
        for task in switch.tasks() {
            let plans = matches!(task.name, AiTaskName::AssistantPlan | AiTaskName::AssistantQueryPlan);
            if !plans || planning_enabled() {
                let labels = model_labels(ws_id, task.name, task.capability).await?;
                no_price |= labels == Err(AiError::NoPrice);
                chains.push(labels.unwrap_or_default());
            }
        }
        // A bank line that the decision models cannot place goes to the text models.
        if switch == AiSwitch::BankCategories {
            chains = vec![chains.concat()];
        }
        let mut item = json!({
            "name": switch.as_str(),
            "on": switch.is_on(ws_id).await?,
            "models": models(&chains, no_price),
        });
        if switch == AiSwitch::Chat {
            let pictures = model_labels(ws_id, AiTaskName::WorkspaceAssistant, AiCapability::Vision).await?;
            let no_price = pictures == Err(AiError::NoPrice);
            item["picture_models"] = models(&[pictures.unwrap_or_default()], no_price);
        }
        switches.push(item);
    }
    Ok(switches)
}

/// The models that are asked first, and the ones that are asked only when those fail. Without any, it says whether
/// that is because a chosen model has no price.
fn models(chains: &[Vec<String>], no_price: bool) -> Value {
    let mut first: Vec<&String> = Vec::new();
    let mut fallbacks: Vec<&String> = Vec::new();
    for label in chains.iter().filter_map(|chain| chain.first()) {
        if !first.contains(&label) {
            first.push(label);
        }
    }
    for label in chains.iter().flatten() {
        if !first.contains(&label) && !fallbacks.contains(&label) {
            fallbacks.push(label);
        }
    }
    json!({ "first": first, "fallbacks": fallbacks, "no_price": no_price && first.is_empty() })
}
