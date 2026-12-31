use serde_json::{Value, json};

use super::{
    MAX_MODEL_LIST_BYTES, MAX_REPLY_BYTES, ProviderModel, ProviderReply, ProviderTarget, endpoint, json_body,
    model_names, refuses_for_free, send, status_error, token_count,
};
use crate::ai::errors::AiError;
use crate::ai::request::{AiMessage, AiRequest, AiToolCall, Part};
use crate::models::{AiCapability, AiProviderKind};
use laravel::http::client;

pub async fn complete(target: &ProviderTarget<'_>, request: &AiRequest) -> Result<ProviderReply, AiError> {
    validate(target.kind, request)?;
    let native_schema = target.supports_json_schema && request.schema.is_some();
    match call(target, request, native_schema).await {
        // The bounded gateway reserves its own slot before switching to prompt schema.
        Err(AiError::Unsupported) if native_schema && target.budget.is_none() => call(target, request, false).await,
        result => result,
    }
}

fn validate(kind: AiProviderKind, request: &AiRequest) -> Result<(), AiError> {
    if request.schema.is_some() && !request.tools.is_empty() {
        return Err(AiError::Unsupported);
    }
    if kind != AiProviderKind::OpenAi {
        return Ok(());
    }
    let unsupported_file = request.messages.iter().any(|message| match message {
        AiMessage::User(parts) => parts.iter().any(|part| match part {
            Part::File { filename, mime, .. } => {
                !filename.to_ascii_lowercase().ends_with(".pdf")
                    || mime.as_deref().is_some_and(|mime| mime != "application/pdf")
            }
            _ => false,
        }),
        _ => false,
    });
    if unsupported_file {
        Err(AiError::Unsupported)
    } else {
        Ok(())
    }
}

async fn call(target: &ProviderTarget<'_>, request: &AiRequest, native_schema: bool) -> Result<ProviderReply, AiError> {
    let body = chat_body(target.kind, target.model_id, request, native_schema);
    let response = send(
        target,
        client::post(endpoint(target, "chat/completions"))
            .token(target.api_key)
            .accept_json()
            .json(body),
        request.timeout,
        MAX_REPLY_BYTES,
    )
    .await?;
    let payload = json_body(&response)?;
    if payload["choices"][0].is_null() && !payload["error"].is_null() {
        return Err(reported_error(target, &payload["error"]));
    }
    let message = &payload["choices"][0]["message"];
    let finish_reason = payload["choices"][0]["finish_reason"].as_str();
    let text = match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join(""),
        // A refusal, tool call, or reply cut off by the token limit is still billed.
        _ => String::new(),
    };
    let tool_calls = message["tool_calls"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|call| {
            Some(AiToolCall {
                id: call["id"].as_str()?.to_string(),
                name: call["function"]["name"].as_str()?.to_string(),
                arguments: call["function"]["arguments"].as_str()?.to_string(),
            })
        })
        .collect();
    Ok(ProviderReply {
        text,
        tokens_in: token_count(&payload["usage"]["prompt_tokens"])?,
        tokens_out: token_count(&payload["usage"]["completion_tokens"])?,
        tool_calls,
        truncated: finish_reason == Some("length"),
        refused: finish_reason == Some("content_filter") || message["refusal"].as_str().is_some_and(|r| !r.is_empty()),
    })
}

/// Some compatible gateways answer 200 with an error object in place of the choices. Its code counts
/// like the same HTTP status, also for the money.
fn reported_error(target: &ProviderTarget<'_>, error: &Value) -> AiError {
    error["code"]
        .as_u64()
        .and_then(|code| u16::try_from(code).ok())
        .filter(|status| (400..600).contains(status))
        .map_or(AiError::Provider(200), |status| {
            if refuses_for_free(status) {
                target.attempts.record_free();
            }
            status_error(target, status)
        })
}

pub(crate) fn chat_body(kind: AiProviderKind, model_id: &str, request: &AiRequest, native_schema: bool) -> Value {
    let system = if native_schema {
        request.system.clone()
    } else {
        request.system_with_schema_instructions()
    };
    let mut messages = vec![json!({ "role": "system", "content": system })];
    messages.extend(request.messages.iter().map(|message| message_body(message, kind)));

    let mut body = json!({
        "model": model_id,
        "messages": messages,
    });
    // OpenAI's reasoning models reject `max_tokens` and any non-default temperature; SubQ Savant
    // uses `max_tokens` and fixes temperature at 1, so the exact value is omitted there.
    match kind {
        AiProviderKind::OpenAi => {
            body["max_completion_tokens"] = json!(request.max_tokens);
            if !is_openai_reasoning_model(model_id) {
                body["temperature"] = json!(request.temperature);
            }
        }
        AiProviderKind::SubQ => {
            body["max_tokens"] = json!(request.max_tokens);
        }
        _ => {
            body["max_tokens"] = json!(request.max_tokens);
            body["temperature"] = json!(request.temperature);
        }
    }
    if let Some(effort) = &request.reasoning_effort {
        body["reasoning_effort"] = json!(effort);
    }
    if let Some(schema) = &request.schema {
        body["response_format"] = if native_schema {
            json!({
                "type": "json_schema",
                "json_schema": { "name": schema.name, "schema": schema.schema, "strict": true },
            })
        } else {
            json!({ "type": "json_object" })
        };
    }
    if !request.tools.is_empty() {
        body["tools"] = request
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "function": {
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": tool.parameters,
                        "strict": tool.strict,
                    },
                })
            })
            .collect();
    }
    body
}

fn message_body(message: &AiMessage, kind: AiProviderKind) -> Value {
    match message {
        AiMessage::User(parts) => json!({
            "role": "user",
            "content": parts.iter().map(|part| part_body(part, kind)).collect::<Vec<_>>(),
        }),
        AiMessage::Assistant { content, tool_calls } => {
            let mut message = json!({
                "role": "assistant",
                "content": content.as_deref().map(Value::from).unwrap_or(Value::Null),
            });
            if !tool_calls.is_empty() {
                message["tool_calls"] = tool_calls
                    .iter()
                    .map(|call| {
                        json!({
                            "id": call.id,
                            "type": "function",
                            "function": { "name": call.name, "arguments": call.arguments },
                        })
                    })
                    .collect();
            }
            message
        }
        AiMessage::ToolResult { tool_call_id, content } => json!({
            "role": "tool",
            "tool_call_id": tool_call_id,
            "content": content,
        }),
    }
}

fn part_body(part: &Part, kind: AiProviderKind) -> Value {
    match part {
        Part::Text(text) => json!({ "type": "text", "text": text }),
        Part::Image { mime, data } => json!({
            "type": "image_url",
            "image_url": { "url": format!("data:{mime};base64,{}", Part::base64(data)) },
        }),
        Part::File { filename, mime, data } if kind == AiProviderKind::SubQ => {
            let mut part = json!({
                "type": "file",
                "filename": filename,
                "file_data": Part::base64(data),
            });
            if let Some(mime) = mime {
                part["mime_type"] = json!(mime);
            }
            part
        }
        Part::File { filename, mime, data } => json!({
            "type": "file",
            "file": {
                "filename": filename,
                "file_data": format!("data:{};base64,{}", mime.as_deref().unwrap_or("application/pdf"), Part::base64(data)),
            },
        }),
    }
}

fn is_openai_reasoning_model(model_id: &str) -> bool {
    super::is_reasoning_model(AiProviderKind::OpenAi, model_id)
}

/// OpenRouter says what goes into and comes out of each model. Other servers only give a name.
fn capability_hints(kind: AiProviderKind, model_id: &str, architecture: &Value) -> Vec<AiCapability> {
    if kind == AiProviderKind::OpenAi {
        return model_names::openai(model_id);
    }
    let Some(outputs) = architecture["output_modalities"].as_array() else {
        return match kind {
            AiProviderKind::OpenAiCompatible => model_names::compatible(model_id),
            _ => Vec::new(),
        };
    };
    // OpenRouter's own routers pick a model for each request, and text is most of their work.
    let routes = architecture["tokenizer"] == "Router";
    if routes && outputs.iter().any(|output| output == "text") {
        return text_and_vision(architecture);
    }
    if outputs.iter().any(|output| output == "image") {
        return vec![AiCapability::ImageGeneration];
    }
    if outputs.iter().any(|output| output == "embeddings") {
        return vec![AiCapability::Embeddings];
    }
    if outputs.is_empty() || outputs.iter().any(|output| output != "text") {
        return Vec::new();
    }
    text_and_vision(architecture)
}

fn text_and_vision(architecture: &Value) -> Vec<AiCapability> {
    let sees = architecture["input_modalities"]
        .as_array()
        .is_some_and(|inputs| inputs.iter().any(|input| input == "image"));
    if sees {
        vec![AiCapability::Text, AiCapability::Vision]
    } else {
        vec![AiCapability::Text]
    }
}

pub async fn list_models(target: &ProviderTarget<'_>) -> Result<Vec<ProviderModel>, AiError> {
    let response = send(
        target,
        client::get(endpoint(target, "models"))
            .token(target.api_key)
            .accept_json(),
        std::time::Duration::from_secs(20),
        MAX_MODEL_LIST_BYTES,
    )
    .await?;
    let payload = json_body(&response)?;
    let models = payload["data"].as_array().ok_or(AiError::SchemaInvalid)?;
    Ok(models
        .iter()
        .filter_map(|model| {
            let id = model["id"].as_str()?.to_string();
            Some(ProviderModel {
                capability_hints: capability_hints(target.kind, &id, &model["architecture"]),
                id,
                display_name: model["name"].as_str().map(str::to_string),
            })
        })
        .collect())
}
