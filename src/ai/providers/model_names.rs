//! What a model can do, told from its name. The providers' model lists leave this out or get it wrong, so
//! these rules follow their published model pages. A name nobody knows gets no capabilities.

use super::anthropic;
use crate::models::AiCapability::{self, Decision, Embeddings, ImageGeneration, Text, Vision};

/// Sound, video, live and agent models, and models that only sort text. Books has no use for them.
const NO_USE: [&str; 20] = [
    "audio",
    "tts",
    "whisper",
    "transcribe",
    "speech",
    "realtime",
    "live",
    "omni",
    "sora",
    "veo",
    "lyria",
    "genie",
    "moderation",
    "guard",
    "rerank",
    "reranker",
    "research",
    "computer",
    "robotics",
    "antigravity",
];
const DRAWS: [&str; 7] = ["image", "imagen", "banana", "dall", "flux", "sdxl", "diffusion"];
const EMBEDS: [&str; 4] = ["embed", "embedding", "embeddings", "bge"];
/// OpenAI models that Chat Completions, the only OpenAI text endpoint Books calls, does not take.
const NOT_ON_OPENAI_CHAT: [&str; 5] = ["pro", "codex", "cyber", "oss", "instruct"];

fn clean(model_id: &str) -> String {
    model_id.trim_start_matches("models/").to_ascii_lowercase()
}

fn has_word(id: &str, words: &[&str]) -> bool {
    id.split(['-', '_', ':', '/']).any(|word| words.contains(&word))
}

/// Whether `id` is `family` or one of its versions: `o1` covers `o1-mini` but not `o1x`.
pub(super) fn in_family(id: &str, family: &str) -> bool {
    id.strip_prefix(family)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['-', '.']))
}

fn by_kind_of_work(id: &str) -> Option<Vec<AiCapability>> {
    if has_word(id, &EMBEDS) {
        Some(vec![Embeddings])
    } else if has_word(id, &DRAWS) {
        Some(vec![ImageGeneration])
    } else if has_word(id, &NO_USE) {
        Some(Vec::new())
    } else {
        None
    }
}

fn text_and(vision: bool) -> Vec<AiCapability> {
    if vision { vec![Text, Vision] } else { vec![Text] }
}

pub(super) fn gemini_decides(model_id: &str) -> bool {
    clean(model_id).starts_with("gemini-decision")
}

pub(super) fn openai_decides(model_id: &str) -> bool {
    clean(model_id).strip_prefix("gpt-6-luna").is_some_and(|rest| {
        rest.is_empty()
            || rest
                .strip_prefix('-')
                .is_some_and(|date| date.starts_with(|c: char| c.is_ascii_digit()))
    })
}

pub(super) fn gemini(model_id: &str) -> Vec<AiCapability> {
    let id = clean(model_id);
    if gemini_decides(&id) {
        return vec![Decision];
    }
    if let Some(capabilities) = by_kind_of_work(&id) {
        return capabilities;
    }
    if id.starts_with("gemini-") {
        return vec![Text, Vision];
    }
    if id.starts_with("gemma-") {
        return text_and(gemma_sees(&id));
    }
    Vec::new()
}

/// Gemma reads images since version 3, except in its smallest size.
fn gemma_sees(id: &str) -> bool {
    !["gemma-1", "gemma-2", "gemma-3-1b", "gemma-3n"]
        .iter()
        .any(|family| in_family(id, family))
}

pub(super) fn openai(model_id: &str) -> Vec<AiCapability> {
    let id = clean(model_id);
    // A fine-tuned model is named `ft:gpt-4.1-mini-2025-04-14:company::id`.
    let id = id
        .strip_prefix("ft:")
        .map_or(id.as_str(), |rest| rest.split(':').next().unwrap_or(rest));
    if let Some(capabilities) = by_kind_of_work(id) {
        return capabilities;
    }
    if !is_openai_chat(id) || has_word(id, &NOT_ON_OPENAI_CHAT) {
        return Vec::new();
    }
    let mut capabilities = text_and(openai_sees(id));
    if openai_decides(id) {
        capabilities.push(Decision);
    }
    capabilities
}

fn is_openai_chat(id: &str) -> bool {
    id == "chat-latest"
        || id.starts_with("chatgpt-")
        || ["o1", "o3", "o4"].iter().any(|family| in_family(id, family))
        || id
            .strip_prefix("gpt-")
            .is_some_and(|rest| rest.starts_with(|c: char| ('3'..='9').contains(&c)))
}

fn openai_sees(id: &str) -> bool {
    let text_only = ["gpt-3.5", "o1-mini", "o1-preview", "o3-mini", "gpt-4-turbo-preview"]
        .iter()
        .any(|family| in_family(id, family))
        || (in_family(id, "gpt-4")
            && !["gpt-4-turbo", "gpt-4-vision", "gpt-4.1", "gpt-4.5"]
                .iter()
                .any(|family| in_family(id, family)))
        || has_word(id, &["search", "oss"]);
    is_openai_chat(id) && !text_only
}

/// A model on a compatible server that says nothing about its models. Such servers mostly run chat
/// models, so a name that points to no other work counts as one.
pub(super) fn compatible(model_id: &str) -> Vec<AiCapability> {
    let id = clean(model_id);
    // Routers put the vendor in front, as in `openai/gpt-5-mini`.
    let name = id.rsplit('/').next().unwrap_or(&id);
    if let Some(capabilities) = by_kind_of_work(name) {
        return capabilities;
    }
    let sees = openai_sees(name)
        || anthropic::supports_vision(name)
        || name.starts_with("gemini-")
        || (name.starts_with("gemma-") && gemma_sees(name))
        || has_word(name, &["vl", "vision", "llava", "pixtral"]);
    text_and(sees)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAT: &[AiCapability] = &[Text, Vision];
    const TEXT: &[AiCapability] = &[Text];
    const DRAWING: &[AiCapability] = &[ImageGeneration];
    const EMBEDDING: &[AiCapability] = &[Embeddings];
    const DECIDING: &[AiCapability] = &[Decision];
    const NONE: &[AiCapability] = &[];

    fn check(capabilities: fn(&str) -> Vec<AiCapability>, cases: &[(&[AiCapability], &[&str])]) {
        for (expected, ids) in cases {
            for id in *ids {
                assert_eq!(capabilities(id), *expected, "{id}");
            }
        }
    }

    #[test]
    fn gemini_names_tell_what_the_model_is_for() {
        check(
            gemini,
            &[
                (
                    CHAT,
                    &[
                        "models/gemini-4-carbon",
                        "gemini-helium",
                        "gemini-3.1-pro-preview",
                        "gemini-2.5-flash-lite",
                        "gemini-flash-latest",
                        "gemma-4-31b-it",
                        "gemma-3-27b-it",
                    ],
                ),
                (TEXT, &["gemma-2-9b-it", "gemma-3-1b-it"]),
                (
                    DRAWING,
                    &[
                        "nano-banana-pro-preview",
                        "gemini-2.5-flash-image",
                        "imagen-4.0-generate-001",
                    ],
                ),
                (DECIDING, &["models/gemini-decision-1", "gemini-decision-2"]),
                (EMBEDDING, &["gemini-embedding-2", "text-embedding-004"]),
                (
                    NONE,
                    &[
                        "gemini-2.5-flash-preview-tts",
                        "gemini-2.5-flash-native-audio-latest",
                        "gemini-3.1-flash-live-preview",
                        "gemini-2.5-computer-use-preview-10-2025",
                        "deep-research-pro-preview-12-2025",
                        "veo-3.1-generate-preview",
                        "lyria-3-pro-preview",
                        "aqa",
                    ],
                ),
            ],
        );
    }

    #[test]
    fn openai_names_tell_what_the_model_is_for() {
        check(
            openai,
            &[
                (
                    CHAT,
                    &[
                        "gpt-6.2-astra",
                        "gpt-6.1-sol",
                        "gpt-5.6-luna",
                        "gpt-5-mini-2025-08-07",
                        "gpt-4.1-nano",
                        "gpt-4o",
                        "gpt-4-turbo",
                        "o1",
                        "o3",
                        "o4-mini",
                        "chat-latest",
                        "chatgpt-4o-latest",
                        "ft:gpt-4.1-mini-2025-04-14:company::abc",
                    ],
                ),
                (&[Text, Vision, Decision], &["gpt-6-luna", "gpt-6-luna-2026-10-01"]),
                (
                    TEXT,
                    &[
                        "gpt-4",
                        "gpt-4-0613",
                        "gpt-4-turbo-preview",
                        "gpt-3.5-turbo",
                        "o1-mini",
                        "o3-mini",
                        "gpt-4o-search-preview",
                    ],
                ),
                (DRAWING, &["gpt-image-2.6-flare", "chatgpt-image-latest", "dall-e-3"]),
                (EMBEDDING, &["text-embedding-3-small"]),
                (
                    NONE,
                    &[
                        "gpt-5.5-pro",
                        "gpt-5.3-codex",
                        "gpt-6-cyber",
                        "o3-deep-research",
                        "gpt-audio-1.5",
                        "gpt-realtime-2.1",
                        "gpt-live-1.2",
                        "gpt-4o-mini-tts",
                        "gpt-4o-transcribe",
                        "whisper-1",
                        "omni-moderation-latest",
                        "sora-2",
                        "babbage-002",
                        "gpt-3.5-turbo-instruct",
                    ],
                ),
            ],
        );
    }

    #[test]
    fn a_compatible_server_runs_chat_models_unless_the_name_says_otherwise() {
        check(
            compatible,
            &[
                (
                    CHAT,
                    &[
                        "openai/gpt-5.5-pro",
                        "anthropic/claude-opus-5-5",
                        "google/gemini-3.1-pro-preview",
                        "qwen2.5-vl-7b-instruct",
                        "llama3.2-vision:11b",
                    ],
                ),
                (
                    TEXT,
                    &["llama-3.3-70b-versatile", "deepseek-chat", "openai/gpt-oss-120b"],
                ),
                (EMBEDDING, &["nomic-embed-text", "baai/bge-m3"]),
                (DRAWING, &["black-forest-labs/flux-1-dev"]),
                (NONE, &["whisper-large-v3", "llama-guard-3-8b"]),
            ],
        );
    }
}
