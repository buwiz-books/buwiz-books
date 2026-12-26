use super::{ProviderDecisionReply, ProviderModel, ProviderReply, ProviderTarget, openai, systemone};
use crate::ai::decision::DecisionRequest;
use crate::ai::errors::AiError;
use crate::ai::request::AiRequest;
use crate::models::AiCapability;

/// Snap models only answer typed decisions; every other SubQ model only answers chat requests.
pub(super) fn is_snap(model_id: &str) -> bool {
    model_id.starts_with("subq-snap")
}

pub async fn complete(target: &ProviderTarget<'_>, request: &AiRequest) -> Result<ProviderReply, AiError> {
    if is_snap(target.model_id) {
        return Err(AiError::Unsupported);
    }
    openai::complete(target, request).await
}

pub async fn decide(target: &ProviderTarget<'_>, request: &DecisionRequest) -> Result<ProviderDecisionReply, AiError> {
    if !is_snap(target.model_id) {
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
                vec![AiCapability::Decision]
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

    use super::super::{REASONING_MIN_MAX_TOKENS, is_reasoning_model, prepare_reasoning_request};
    use super::*;
    use crate::ai::RequestBudget;
    use crate::models::AiProviderKind;

    #[test]
    fn reasoning_models_raise_small_max_tokens_and_set_low_effort_when_bounded() {
        let budget = RequestBudget::new(2, Duration::from_secs(10));
        for (kind, model_id) in [
            (AiProviderKind::SubQ, "subq-savant-1.4"),
            (AiProviderKind::OpenAi, "o3-mini"),
            (AiProviderKind::OpenAi, "gpt-5-mini"),
        ] {
            assert!(is_reasoning_model(kind, model_id));
            let target = ProviderTarget {
                kind,
                base_url: "https://api.subq.ai/v1",
                api_key: "test",
                model_id,
                supports_json_schema: true,
                max_http_attempts: 2,
                budget: Some(&budget),
                attempts: Default::default(),
            };
            let req = AiRequest::new("sys").text("hi").max_tokens(256);
            let adjusted = prepare_reasoning_request(&target, &req).expect("reasoning request adjusted");
            assert_eq!(adjusted.max_tokens, REASONING_MIN_MAX_TOKENS);
            assert_eq!(adjusted.reasoning_effort.as_deref(), Some("low"));

            let large = AiRequest::new("sys")
                .text("hi")
                .max_tokens(4096)
                .reasoning_effort("medium");
            assert!(prepare_reasoning_request(&target, &large).is_none());
        }

        assert!(!is_reasoning_model(
            AiProviderKind::Anthropic,
            "claude-haiku-4-5-20251001"
        ));
        assert!(!is_reasoning_model(AiProviderKind::OpenAi, "gpt-5-chat-latest"));
        assert!(!is_reasoning_model(AiProviderKind::SubQ, "subq-snap-1.3"));
    }
}
