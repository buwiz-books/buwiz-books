use std::time::Instant;

use laravel::auth::Auth;
use laravel::db;
use laravel::http::{Json, Request};
use laravel::prelude::Params;
use laravel::str;
use serde::Deserialize;
use serde_json::{Value, json};

use typesafe_sdk::Question;

use crate::ai::providers::{self, HttpAttempts, ProviderTarget, REASONING_MIN_MAX_TOKENS};
use crate::ai::{AiError, AiRequest, DecisionRequest, parse_json as parse_reply, request, usage};
use crate::http::handlers::ai_connections::{AiResourceParam, find_connection};
use crate::http::handlers::ai_models::find_model;
use crate::http::handlers::ai_settings::{AiAdmin, parse_json, settings_payload, wait_for_provider};
use crate::models::{AiCapability, User};

const VISION_IMAGE: &[u8] = include_bytes!("../../../resources/ai/vision-check.png");
const VISION_CODE: &str = "K7P3Q";
const VISION_AMOUNTS: [&str; 3] = ["18500.00", "2199.00", "45000.00"];
const DECISION_QUESTION: &str = "Classify this business transaction";
const DECISION_EXAMPLES: [(&str, &str); 3] = [
    ("Meralco electricity bill for November", "utilities"),
    ("Grab ride to client meeting in Makati", "transport"),
    ("November staff salaries", "payroll"),
];

#[derive(Deserialize)]
struct VerifyPayload {
    capability: String,
}

/// A small fixed check that shows a model can really do what the user declared for it. Decisions have
/// a check of their own, because only a decision request shows that a model can decide.
struct Check {
    request: AiRequest,
    passes: Box<dyn Fn(&str) -> bool + Send + Sync>,
}

/// What the reply to a check shows about the model.
enum Answer {
    Right,
    Wrong,
}

fn check_for(capability: AiCapability) -> Option<Check> {
    let system = "You are a capability check for an accounting app. Reply only with JSON matching the schema.";
    let request = AiRequest::new(system).max_tokens(REASONING_MIN_MAX_TOKENS);
    match capability {
        AiCapability::Text => {
            let code = str::uuid().to_string()[..8].to_uppercase();
            let request = request
                .text(format!("Return this exact code in the `code` field: {code}"))
                .schema(
                    "text_check",
                    json!({
                        "type": "object",
                        "properties": { "code": { "type": "string" } },
                        "required": ["code"],
                        "additionalProperties": false
                    }),
                );
            Some(Check {
                request,
                passes: Box::new(move |reply| {
                    parse_reply::<Value>(reply)
                        .and_then(|value| value["code"].as_str().map(|got| got.trim().eq_ignore_ascii_case(&code)))
                        .unwrap_or(false)
                }),
            })
        }
        AiCapability::Vision => {
            let request = request
                .text("Read the image. Return the check code and every table row's description and amount.")
                .image("image/png", VISION_IMAGE.to_vec())
                .schema(
                    "vision_check",
                    json!({
                        "type": "object",
                        "properties": {
                            "code": { "type": "string" },
                            "rows": {
                                "type": "array",
                                "items": {
                                    "type": "object",
                                    "properties": {
                                        "description": { "type": "string" },
                                        "amount": { "type": "string" }
                                    },
                                    "required": ["description", "amount"],
                                    "additionalProperties": false
                                }
                            }
                        },
                        "required": ["code", "rows"],
                        "additionalProperties": false
                    }),
                );
            Some(Check {
                request,
                passes: Box::new(|reply| {
                    let Some(value) = parse_reply::<Value>(reply) else {
                        return false;
                    };
                    let code_ok = value["code"]
                        .as_str()
                        .is_some_and(|got| got.trim().eq_ignore_ascii_case(VISION_CODE));
                    let amounts: Vec<String> = value["rows"]
                        .as_array()
                        .map(|rows| {
                            rows.iter()
                                .filter_map(|row| row["amount"].as_str())
                                .map(normalize_amount)
                                .collect()
                        })
                        .unwrap_or_default();
                    code_ok && amounts == VISION_AMOUNTS
                }),
            })
        }
        AiCapability::Decision | AiCapability::ImageGeneration | AiCapability::Embeddings => None,
    }
}

fn normalize_amount(raw: &str) -> String {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
    match digits.parse::<f64>() {
        Ok(value) => format!("{value:.2}"),
        Err(_) => digits,
    }
}

fn native_decision_check() -> DecisionRequest {
    let criteria = [
        ("utilities", None),
        ("transport", None),
        ("payroll", None),
        ("rent", None),
    ];
    let state = DECISION_EXAMPLES
        .iter()
        .map(|(description, _)| json!({ "description": description }))
        .collect::<Vec<Value>>();
    let mut request = DecisionRequest::new(state)
        .prompt(DECISION_QUESTION)
        .timeout(std::time::Duration::from_secs(30));
    for (index, (description, _)) in DECISION_EXAMPLES.iter().enumerate() {
        request = request.question(
            format!("transaction_{}", index + 1),
            Question::choice(format!("{DECISION_QUESTION}: {description}"), criteria.clone()),
        );
    }
    request
}

fn native_decision_passes(response: &typesafe_sdk::SystemOneResponse) -> bool {
    DECISION_EXAMPLES.iter().enumerate().all(|(index, (_, expected))| {
        response
            .choice(&format!("transaction_{}", index + 1))
            .is_ok_and(|answer| answer.choice == *expected)
    })
}

pub async fn store(
    auth: Auth<User>,
    Params(AiResourceParam { id, .. }): Params<AiResourceParam>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let admin = AiAdmin::from_request(&auth, &request).await?;
    admin.throttle_provider_calls().await?;
    let payload: VerifyPayload = parse_json(&request)?;
    let Some(capability) = AiCapability::parse(&payload.capability) else {
        laravel::abort!(422, "Unknown capability.");
    };
    let ws_id = admin.ws_id;
    let (model, connection) = admin
        .read(async move || {
            let model = find_model(ws_id, id).await?;
            let connection = find_connection(ws_id, model.connection_id).await?;
            Ok((model, connection))
        })
        .await?;
    if !model.declares(capability) {
        laravel::abort!(422, "Declare {capability} on this model before verifying it.");
    }
    let check = check_for(capability);
    if check.is_none() && capability != AiCapability::Decision {
        laravel::abort!(422, "{capability} can't be verified yet.");
    }
    let Some(kind) = connection.provider_kind() else {
        laravel::abort!(422, "Unknown provider kind.");
    };
    if !providers::serves(kind, &model.model_id, capability) {
        let name = model.display_name.as_deref().unwrap_or(&model.model_id);
        laravel::abort!(
            422,
            "{name} cannot be checked for {capability}: Books cannot use it for that work."
        );
    }

    let verification = |passed: bool, error: Option<&str>| {
        json!({
            "model_id": id,
            "capability": capability.as_str(),
            "passed": passed,
            "error": error,
        })
    };
    let Ok(api_key) = connection.api_key() else {
        tracing::warn!(connection_id = %connection.id, "the stored AI provider key cannot be decrypted, check APP_KEY");
        let mut payload = admin.read(async move || settings_payload(ws_id).await).await?;
        payload["verification"] = verification(false, Some(AiError::KeyUnreadable.class()));
        return Ok(Json(payload));
    };
    if model.input_price_per_mtok.is_none() || model.output_price_per_mtok.is_none() {
        let mut payload = admin.read(async move || settings_payload(ws_id).await).await?;
        payload["verification"] = verification(false, Some(AiError::NoPrice.class()));
        return Ok(Json(payload));
    }
    let base_url = connection
        .base_url
        .clone()
        .or_else(|| kind.default_base_url().map(str::to_string))
        .unwrap_or_default();

    let task = format!("verify_{capability}");
    let decision = native_decision_check();
    let fingerprint = check.as_ref().map_or_else(
        || request::fingerprint(DECISION_QUESTION),
        |check| check.request.fingerprint(),
    );
    let estimate = check.as_ref().map_or_else(
        || decision.estimate(),
        |check| {
            let longest_answer = providers::output_limit(kind, &model.model_id, check.request.max_tokens);
            check.request.estimate(longest_answer)
        },
    );
    let outcome: Result<Answer, AiError> = match usage::reserve(usage::Reservation {
        workspace_id: ws_id,
        user_id: Some(admin.user_id),
        task: &task,
        capability: capability.as_str(),
        connection_id: connection.id,
        model_id: model.id,
        prompt_fingerprint: Some(&fingerprint),
        estimate,
    })
    .await?
    {
        usage::ReservationOutcome::Rejected(error) => Err(error),
        usage::ReservationOutcome::Unpriced => Err(AiError::NoPrice),
        usage::ReservationOutcome::ModelGone => laravel::abort!(404, "AI model not found."),
        usage::ReservationOutcome::Busy => Err(AiError::Timeout),
        usage::ReservationOutcome::Reserved {
            invocation_id,
            requests_left,
        } => {
            let target = ProviderTarget {
                kind,
                base_url: &base_url,
                api_key: &api_key,
                model_id: &model.model_id,
                supports_json_schema: connection.supports_json_schema,
                max_http_attempts: 3,
                budget: None,
                attempts: HttpAttempts::for_call(ws_id, invocation_id, requests_left),
            };
            let started = Instant::now();
            let (answer, tokens_in, tokens_out) = if let Some(check) = &check {
                let reply = wait_for_provider(providers::complete(&target, &check.request)).await;
                let tokens = reply
                    .as_ref()
                    .map_or((None, None), |reply| (reply.tokens_in, reply.tokens_out));
                let answer = reply.and_then(|reply| {
                    if reply.refused {
                        Err(AiError::Refused)
                    } else if (check.passes)(&reply.text) {
                        Ok(Answer::Right)
                    } else if reply.truncated {
                        Err(AiError::Truncated)
                    } else {
                        Ok(Answer::Wrong)
                    }
                });
                (answer, tokens.0, tokens.1)
            } else {
                let reply = wait_for_provider(providers::decide(&target, &decision)).await;
                let tokens = reply
                    .as_ref()
                    .map_or((None, None), |reply| (reply.tokens_in, reply.tokens_out));
                let answer = reply.and_then(|reply| {
                    if !providers::decision_answers_match(&decision, &reply.response) {
                        return Err(AiError::SchemaInvalid);
                    }
                    Ok(if native_decision_passes(&reply.response) {
                        Answer::Right
                    } else {
                        Answer::Wrong
                    })
                });
                (answer, tokens.0, tokens.1)
            };
            usage::finalize(usage::Finalization {
                invocation_id,
                workspace_id: ws_id,
                error: answer.as_ref().err(),
                http_attempts: target.attempts.sent(),
                billable_attempts: target.attempts.billable(),
                tokens_in,
                tokens_out,
                latency_ms: i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX),
            })
            .await?;
            answer
        }
    };

    let passed = matches!(outcome, Ok(Answer::Right));
    // Only a check the model answered, or plainly could not handle, changes its badge; budget
    // refusals, declined or cut-off replies and transient provider failures leave the earlier
    // result standing.
    let settled = matches!(
        outcome,
        Ok(Answer::Right | Answer::Wrong) | Err(AiError::SchemaInvalid | AiError::Unsupported)
    );
    let error = match &outcome {
        Ok(Answer::Right) => None,
        Ok(Answer::Wrong) => Some("wrong_answer"),
        Err(error) => Some(error.class()),
    };
    let checked_base_url = connection.base_url.clone();
    let checked_key = connection.api_key_encrypted.clone();
    let name = capability.as_str().to_string();
    let mut payload = admin
        .run(async move || {
            if settled {
                db::query!(
                    "UPDATE ai_models
                     SET verified_capabilities = CASE WHEN {passed}
                             THEN (verified_capabilities - {name}::text) || jsonb_build_array({name}::text)
                             ELSE verified_capabilities - {name}::text END,
                         updated_at = now()
                     WHERE workspace_id = {ws_id} AND id = {id}
                       AND capabilities @> jsonb_build_array({name}::text)
                       AND EXISTS (
                           SELECT 1 FROM ai_connections c
                           WHERE c.id = ai_models.connection_id
                             AND c.base_url IS NOT DISTINCT FROM {checked_base_url}::text
                             AND c.api_key_encrypted = {checked_key}
                       )"
                )
                .update()
                .await?;
            }
            settings_payload(ws_id).await
        })
        .await?;
    payload["verification"] = verification(passed, error);
    Ok(Json(payload))
}
