use super::{ProviderDecisionReply, ProviderModel, ProviderReply, ProviderTarget, openai, systemone};
use crate::ai::decision::DecisionRequest;
use crate::ai::errors::AiError;
use crate::ai::request::AiRequest;
use crate::models::AiCapability;

const SAVANT_MIN_REASONING_MAX_TOKENS: u32 = 1024;

fn prepare_savant_request(target: &ProviderTarget<'_>, request: &AiRequest) -> Option<AiRequest> {
    if !target.model_id.starts_with("subq-savant") {
        return None;
    }
    let mut adjusted = request.clone();
    let mut changed = false;
    // Savant defaults to high reasoning, which can consume the bounded planner's deadline.
    if target.budget.is_some() && adjusted.reasoning_effort.is_none() {
        adjusted = adjusted.reasoning_effort("low");
        changed = true;
    }
    // Savant cannot disable thinking and counts reasoning tokens against max_tokens;
    // small caps like 256 truncate structured JSON before completion.
    if adjusted.max_tokens < SAVANT_MIN_REASONING_MAX_TOKENS {
        adjusted = adjusted.max_tokens(SAVANT_MIN_REASONING_MAX_TOKENS);
        changed = true;
    }
    changed.then_some(adjusted)
}

pub async fn complete(target: &ProviderTarget<'_>, request: &AiRequest) -> Result<ProviderReply, AiError> {
    if target.model_id.starts_with("subq-snap") {
        return Err(AiError::Unsupported);
    }
    if let Some(adjusted) = prepare_savant_request(target, request) {
        return openai::complete(target, &adjusted).await;
    }
    openai::complete(target, request).await
}

pub async fn decide(target: &ProviderTarget<'_>, request: &DecisionRequest) -> Result<ProviderDecisionReply, AiError> {
    if !target.model_id.starts_with("subq-snap") {
        return Err(AiError::Unsupported);
    }
    systemone::decide_inline_images(target, request).await
}

pub async fn list_models(target: &ProviderTarget<'_>) -> Result<Vec<ProviderModel>, AiError> {
    let models = openai::list_models(target).await?;
    Ok(models
        .into_iter()
        .map(|mut model| {
            let id = model.id.to_ascii_lowercase();
            model.capability_hints = if id.starts_with("subq-snap") {
                vec![AiCapability::Decision, AiCapability::Vision]
            } else if id.starts_with("subq-savant") {
                vec![AiCapability::Text, AiCapability::Vision]
            } else {
                model.capability_hints
            };
            model
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::ai::RequestBudget;
    use crate::models::AiProviderKind;

    #[test]
    fn savant_raises_small_max_tokens_for_mandatory_reasoning_headroom() {
        let budget = RequestBudget::new(2, Duration::from_secs(10));
        let target = ProviderTarget {
            kind: AiProviderKind::SubQ,
            base_url: "https://api.subq.ai/v1",
            api_key: "test",
            model_id: "subq-savant-1.4",
            supports_json_schema: true,
            max_http_attempts: 2,
            budget: Some(&budget),
        };
        let req = AiRequest::new("sys").text("hi").max_tokens(256);
        let adjusted = prepare_savant_request(&target, &req).expect("savant request adjusted");
        assert_eq!(adjusted.max_tokens, SAVANT_MIN_REASONING_MAX_TOKENS);
        assert_eq!(adjusted.reasoning_effort.as_deref(), Some("low"));

        let large = AiRequest::new("sys")
            .text("hi")
            .max_tokens(2048)
            .reasoning_effort("medium");
        assert!(prepare_savant_request(&target, &large).is_none());
    }
}
