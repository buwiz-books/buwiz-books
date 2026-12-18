use laravel::auth::Auth;
use laravel::db::{self, Json as DbJson};
use laravel::http::{Json, Request};
use laravel::prelude::Params;
use laravel::str::{self, Uuid};
use serde::Deserialize;
use serde_json::Value;

use crate::ai::find_routable_task;
use crate::http::handlers::ai_settings::{AiAdmin, declared_model_ids, parse_json, settings_payload};
use crate::models::User;

#[derive(Deserialize)]
pub struct TaskParam {
    #[allow(dead_code)]
    slug: String,
    task: String,
}

#[derive(Deserialize)]
struct UpdateTaskOverridePayload {
    model_ids: Vec<Uuid>,
}

/// Sets the ordered model override chain for a named AI task. Only enabled models that declare the
/// task's required capability may be chosen; an empty list removes the override so the task falls
/// back to its capability default.
pub async fn update(
    auth: Auth<User>,
    Params(TaskParam { task, .. }): Params<TaskParam>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let admin = AiAdmin::from_request(&auth, &request).await?;
    let Some(spec) = find_routable_task(&task) else {
        laravel::abort!(404, "Unknown AI task.");
    };
    let payload: UpdateTaskOverridePayload = parse_json(&request)?;
    if payload.model_ids.len() > 10 {
        laravel::abort!(422, "Choose at most 10 models for a task override.");
    }
    let ws_id = admin.ws_id;
    let task_name = spec.name;
    let capability = spec.capability;

    let payload = admin
        .run(async move || {
            let model_ids = match declared_model_ids(ws_id, capability, &payload.model_ids).await? {
                Ok(ids) => ids,
                Err(_) => laravel::abort!(422, "Only enabled models that declare {capability} can be chosen."),
            };
            if model_ids.is_empty() {
                db::query!("DELETE FROM ai_task_overrides WHERE workspace_id = {ws_id} AND task = {task_name}")
                    .delete()
                    .await?;
            } else {
                let id = str::uuid();
                let model_ids = DbJson(model_ids);
                db::query!(
                    "INSERT INTO ai_task_overrides (id, workspace_id, task, model_ids)
                     VALUES ({id}, {ws_id}, {task_name}, {model_ids})
                     ON CONFLICT (workspace_id, task)
                     DO UPDATE SET model_ids = EXCLUDED.model_ids, updated_at = now()"
                )
                .insert()
                .await?;
            }
            settings_payload(ws_id).await
        })
        .await?;
    Ok(Json(payload))
}
