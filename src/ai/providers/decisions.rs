//! The Decisions APIs of Google and OpenAI. Each has its own request and reply, and the reply becomes the
//! typed System One response that the rest of Books reads.

use serde_json::{Map, Value, json};
use typesafe_sdk::JsonContent;
use typesafe_sdk::wire::{Question, SystemOneResponse};

use super::systemone::{ImageTransport, validate};
use super::{MAX_REPLY_BYTES, ProviderDecisionReply, ProviderTarget, endpoint, json_body, send, token_count};
use crate::ai::decision::DecisionRequest;
use crate::ai::errors::AiError;
use crate::ai::request::Part;
use laravel::http::client;

/// How many options one choice may have, at Google and at OpenAI.
const MOST_OPTIONS: usize = 255;

/// Refuses what the provider would answer with a 400, so it does not count as a request.
fn check(target: &ProviderTarget<'_>, request: &DecisionRequest, most_levels: usize) -> Result<(), AiError> {
    validate(target, request, ImageTransport::InlineJson)?;
    let fits = request.questions.iter().all(|(_, question)| match question {
        Question::Choice { criteria, .. } => (2..=MOST_OPTIONS).contains(&criteria.len()),
        Question::Score { criteria, .. } => (2..=most_levels).contains(&criteria.len()),
        _ => true,
    });
    if fits { Ok(()) } else { Err(AiError::Unsupported) }
}

pub async fn gemini(target: &ProviderTarget<'_>, request: &DecisionRequest) -> Result<ProviderDecisionReply, AiError> {
    check(target, request, 255)?;
    let mut input = vec![json!({ "type": "text", "text": text(&request.state) })];
    for image in &request.images {
        if !image.reference.is_empty() {
            input.push(json!({ "type": "text", "text": format!("\n{}:\n", image.reference) }));
        }
        input.push(json!({ "type": "image", "mime_type": image.mime, "data": Part::base64(&image.data) }));
    }
    let questions = request
        .questions
        .iter()
        .map(|(name, question)| Ok((name.clone(), gemini_question(question)?)))
        .collect::<Result<Map<_, _>, AiError>>()?;
    let model = target.model_id.trim_start_matches("models/");
    let response = send(
        target,
        client::post(endpoint(target, "decisions"))
            .header("x-goog-api-key", target.api_key)
            .accept_json()
            .json(json!({ "model": model, "input": input, "questions": questions })),
        request.timeout,
        MAX_REPLY_BYTES,
    )
    .await?;
    let payload = json_body(&response)?;
    let usage = &payload["usage"];
    reply(
        model,
        token_count(&usage["total_input_tokens"])?,
        token_count(&usage["total_output_tokens"])?,
        payload["answers"].clone(),
    )
}

fn gemini_question(question: &Question) -> Result<Value, AiError> {
    Ok(match question {
        Question::Noul { instructions, criteria } => {
            let mut body = json!({ "type": "noul", "instructions": required(instructions)? });
            if let Some(criteria) = criteria {
                let meanings = [
                    ("true_description", &criteria.true_meaning),
                    ("false_description", &criteria.false_meaning),
                ];
                for (key, meaning) in meanings {
                    if let Some(meaning) = meaning {
                        body["criteria"][key] = json!(text(meaning));
                    }
                }
            }
            body
        }
        Question::Choice { instructions, criteria } => {
            let criteria: Map<String, Value> = criteria
                .iter()
                .map(|(option, meaning)| (option.clone(), json!(meaning.as_ref().map(text).unwrap_or_default())))
                .collect();
            json!({ "type": "choice", "instructions": required(instructions)?, "criteria": criteria })
        }
        Question::Score { instructions, criteria } => json!({
            "type": "score",
            "instructions": required(instructions)?,
            "criteria": criteria.iter().map(text).collect::<Vec<_>>(),
        }),
        _ => return Err(AiError::Unsupported),
    })
}

pub async fn openai(target: &ProviderTarget<'_>, request: &DecisionRequest) -> Result<ProviderDecisionReply, AiError> {
    check(target, request, 10)?;
    let mut content = vec![match &request.state {
        JsonContent::String(text) => json!({ "type": "input_text", "text": text }),
        data => json!({ "type": "input_json", "data": data }),
    }];
    for image in &request.images {
        if !image.reference.is_empty() {
            content.push(json!({ "type": "input_text", "text": format!("{}:", image.reference) }));
        }
        content.push(json!({
            "type": "input_image",
            "image_url": format!("data:{};base64,{}", image.mime, Part::base64(&image.data)),
        }));
    }
    let questions = request
        .questions
        .iter()
        .map(|(name, question)| openai_question(name, question))
        .collect::<Result<Vec<_>, _>>()?;
    let response = send(
        target,
        client::post(endpoint(target, "decisions"))
            .token(target.api_key)
            .accept_json()
            .json(json!({
                "model": target.model_id,
                "input": [{ "role": "user", "content": content }],
                "questions": questions,
            })),
        request.timeout,
        MAX_REPLY_BYTES,
    )
    .await?;
    let payload = json_body(&response)?;
    let answers = payload["answers"]
        .as_array()
        .ok_or(AiError::SchemaInvalid)?
        .iter()
        .zip(&request.questions)
        .map(|(answer, (asked, _))| {
            // A refusal may come without the name of its question.
            let name = answer["name"].as_str().unwrap_or(asked);
            let question = request.questions.iter().find(|(asked, _)| asked == name);
            (
                name.to_string(),
                openai_answer(answer, question.map(|(_, question)| question)),
            )
        })
        .collect::<Map<_, _>>();
    let usage = &payload["usage"];
    reply(
        target.model_id,
        token_count(&usage["input_tokens"])?,
        token_count(&usage["output_tokens"])?,
        Value::Object(answers),
    )
}

fn openai_question(name: &str, question: &Question) -> Result<Value, AiError> {
    Ok(match question {
        Question::Noul { instructions, criteria } => {
            // OpenAI has no field for what yes and no mean, so the instructions say it.
            let mut lines: Vec<String> = instructions.iter().map(text).collect();
            if let Some(criteria) = criteria {
                lines.extend(
                    criteria
                        .true_meaning
                        .iter()
                        .map(|yes| format!("True means: {}", text(yes))),
                );
                lines.extend(
                    criteria
                        .false_meaning
                        .iter()
                        .map(|no| format!("False means: {}", text(no))),
                );
            }
            json!({ "type": "predicate", "name": name, "instructions": lines.join("\n") })
        }
        Question::Choice { instructions, criteria } => {
            let choices: Vec<Value> = criteria
                .iter()
                .map(|(option, meaning)| match meaning {
                    Some(meaning) => json!({ "value": option, "description": text(meaning) }),
                    None => json!({ "value": option }),
                })
                .collect();
            json!({ "type": "choice", "name": name, "instructions": required(instructions)?, "choices": choices })
        }
        Question::Score { instructions, criteria } => {
            let levels: Vec<Value> = criteria
                .iter()
                .enumerate()
                .map(|(index, level)| json!({ "label": index.to_string(), "description": text(level) }))
                .collect();
            json!({ "type": "score", "name": name, "instructions": required(instructions)?, "levels": levels })
        }
        _ => return Err(AiError::Unsupported),
    })
}

/// One OpenAI answer in the System One shape.
fn openai_answer(answer: &Value, question: Option<&Question>) -> Value {
    let probabilities = || -> Map<String, Value> {
        answer["probabilities"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| {
                let value = item["value"]
                    .as_str()
                    .map_or_else(|| item["value"].to_string(), str::to_string);
                (value, item["probability"].clone())
            })
            .collect()
    };
    match answer["type"].as_str() {
        Some("predicate") => json!({ "type": "noul", "noul": answer["probability"] }),
        Some("choice") => json!({
            "type": "choice",
            "choice": answer["choice"],
            "confidence": answer["confidence"],
            "probabilities": probabilities(),
        }),
        Some("score") => {
            let legend: Map<String, Value> = match question {
                Some(Question::Score { criteria, .. }) => criteria
                    .iter()
                    .enumerate()
                    .map(|(index, level)| (index.to_string(), json!(level)))
                    .collect(),
                _ => Map::new(),
            };
            json!({
                "type": "score",
                "score": answer["score"],
                "confidence": answer["confidence"],
                "legend": legend,
                "probabilities": probabilities(),
            })
        }
        _ => answer.clone(),
    }
}

fn reply(
    model: &str,
    tokens_in: Option<i32>,
    tokens_out: Option<i32>,
    answers: Value,
) -> Result<ProviderDecisionReply, AiError> {
    let response = json!({
        "model": model,
        "usage": { "input_tokens": tokens_in, "output_tokens": tokens_out },
        "answers": answers,
    });
    Ok(ProviderDecisionReply {
        response: serde_json::from_value::<SystemOneResponse>(response).map_err(|_| AiError::SchemaInvalid)?,
        tokens_in,
        tokens_out,
    })
}

fn required(instructions: &Option<JsonContent>) -> Result<String, AiError> {
    instructions.as_ref().map(text).ok_or(AiError::Unsupported)
}

/// Both APIs take plain text here, so anything structured goes as JSON text.
fn text(content: &JsonContent) -> String {
    match content {
        JsonContent::String(text) => text.clone(),
        other => json!(other).to_string(),
    }
}
