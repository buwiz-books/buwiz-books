use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::ai::usage::TokenEstimate;

/// A short name for one version of a prompt.
pub(crate) fn fingerprint(prompt: &str) -> String {
    hex::encode(&Sha256::digest(prompt)[..8])
}

#[derive(Clone, Debug)]
pub enum Part {
    Text(String),
    Image {
        mime: String,
        data: Vec<u8>,
    },
    File {
        filename: String,
        mime: Option<String>,
        data: Vec<u8>,
    },
}

impl Part {
    pub(crate) fn base64(data: &[u8]) -> String {
        STANDARD.encode(data)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Clone, Debug)]
pub struct AiTool {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    pub strict: bool,
}

impl AiTool {
    pub fn new(name: impl Into<String>, description: impl Into<String>, parameters: Value) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            parameters,
            strict: true,
        }
    }
}

#[derive(Clone, Debug)]
pub enum AiMessage {
    User(Vec<Part>),
    Assistant {
        content: Option<String>,
        tool_calls: Vec<AiToolCall>,
    },
    ToolResult {
        tool_call_id: String,
        content: String,
    },
}

/// A JSON Schema the reply must satisfy. Use `additionalProperties: false` and list every property
/// in `required` so strict provider modes accept it.
#[derive(Clone, Debug)]
pub struct OutputSchema {
    pub name: String,
    pub schema: Value,
}

#[derive(Clone, Debug)]
pub struct AiRequest {
    pub system: String,
    pub messages: Vec<AiMessage>,
    pub schema: Option<OutputSchema>,
    pub tools: Vec<AiTool>,
    pub max_tokens: u32,
    pub temperature: f32,
    pub reasoning_effort: Option<String>,
    pub timeout: Duration,
}

/// What one request of many is expected to use, for a check of all of them together (`Ai::for_all`).
#[derive(Clone, Copy, Debug)]
pub struct TypicalUse {
    /// The tokens of a usual answer.
    pub answer: u32,
    /// The tokens that a model which thinks before it answers uses for that.
    pub thinking: u32,
    /// The width and height of its picture in pixels.
    pub picture: (u32, u32),
}

impl AiRequest {
    pub fn new(system: impl Into<String>) -> Self {
        Self {
            system: system.into(),
            messages: Vec::new(),
            schema: None,
            tools: Vec::new(),
            max_tokens: 1024,
            temperature: 0.0,
            reasoning_effort: None,
            timeout: Duration::from_secs(60),
        }
    }

    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.push_part(Part::Text(text.into()));
        self
    }

    pub fn image(mut self, mime: impl Into<String>, data: Vec<u8>) -> Self {
        self.push_part(Part::Image {
            mime: mime.into(),
            data,
        });
        self
    }

    pub fn file(mut self, filename: impl Into<String>, mime: Option<String>, data: Vec<u8>) -> Self {
        self.push_part(Part::File {
            filename: filename.into(),
            mime,
            data,
        });
        self
    }

    pub fn message(mut self, message: AiMessage) -> Self {
        self.messages.push(message);
        self
    }

    pub fn assistant(mut self, content: Option<String>, tool_calls: Vec<AiToolCall>) -> Self {
        self.messages.push(AiMessage::Assistant { content, tool_calls });
        self
    }

    pub fn tool_result(mut self, tool_call_id: impl Into<String>, content: impl Into<String>) -> Self {
        self.messages.push(AiMessage::ToolResult {
            tool_call_id: tool_call_id.into(),
            content: content.into(),
        });
        self
    }

    pub fn tool(mut self, tool: AiTool) -> Self {
        self.tools.push(tool);
        self
    }

    pub fn schema(mut self, name: impl Into<String>, schema: Value) -> Self {
        self.schema = Some(OutputSchema {
            name: name.into(),
            schema,
        });
        self
    }

    pub fn max_tokens(mut self, max_tokens: u32) -> Self {
        self.max_tokens = max_tokens;
        self
    }

    pub fn reasoning_effort(mut self, effort: impl Into<String>) -> Self {
        self.reasoning_effort = Some(effort.into());
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn has_images(&self) -> bool {
        self.messages.iter().any(|message| match message {
            AiMessage::User(parts) => parts.iter().any(|part| matches!(part, Part::Image { .. })),
            _ => false,
        })
    }

    /// Whether the request carries visual/document input. Books groups OCR-like PDF and image
    /// understanding under the vision capability even when a provider accepts it as a file part.
    pub fn requires_vision(&self) -> bool {
        self.messages.iter().any(|message| match message {
            AiMessage::User(parts) => parts.iter().any(|part| match part {
                Part::Image { .. } => true,
                Part::File { filename, mime, .. } => {
                    mime.as_deref()
                        .is_some_and(|mime| mime.starts_with("image/") || mime == "application/pdf")
                        || mime.is_none() && filename.to_ascii_lowercase().ends_with(".pdf")
                }
                Part::Text(_) => false,
            }),
            _ => false,
        })
    }

    /// Changes with our own prompt, output schema and tools, and with nothing that a user wrote.
    pub(crate) fn fingerprint(&self) -> String {
        let schema = self.schema.as_ref().map(|schema| (&schema.name, &schema.schema));
        let tools: Vec<_> = self
            .tools
            .iter()
            .map(|tool| (&tool.name, &tool.description, &tool.parameters))
            .collect();
        fingerprint(&json!([self.system, schema, tools]).to_string())
    }

    /// What the request may use when its answer has `longest_answer` tokens. A file counts as a picture.
    pub(crate) fn estimate(&self, longest_answer: u32) -> TokenEstimate {
        self.estimate_with(longest_answer, TokenEstimate::TOKENS_PER_PICTURE)
    }

    pub(crate) fn estimate_with(&self, answer: u32, tokens_per_picture: usize) -> TokenEstimate {
        let mut letters = self.system.len();
        let mut pictures = 0;
        if let Some(schema) = &self.schema {
            letters += schema.name.len() + schema.schema.to_string().len();
        }
        for tool in &self.tools {
            letters += tool.name.len() + tool.description.len() + tool.parameters.to_string().len();
        }
        for message in &self.messages {
            match message {
                AiMessage::User(parts) => {
                    for part in parts {
                        match part {
                            Part::Text(text) => letters += text.len(),
                            Part::Image { .. } | Part::File { .. } => pictures += 1,
                        }
                    }
                }
                AiMessage::Assistant { content, tool_calls } => {
                    letters += content.as_ref().map_or(0, String::len);
                    letters += tool_calls
                        .iter()
                        .map(|call| call.name.len() + call.arguments.len())
                        .sum::<usize>();
                }
                AiMessage::ToolResult { content, .. } => letters += content.len(),
            }
        }
        TokenEstimate::new(letters, pictures * tokens_per_picture, answer as usize)
    }

    /// The system prompt with the schema spelled out, for providers or servers without native
    /// structured output.
    pub(crate) fn system_with_schema_instructions(&self) -> String {
        match &self.schema {
            Some(schema) => format!(
                "{}\n\nReply with a single JSON object and nothing else. It must match this JSON Schema:\n{}",
                self.system, schema.schema
            ),
            None => self.system.clone(),
        }
    }

    fn push_part(&mut self, part: Part) {
        match self.messages.last_mut() {
            Some(AiMessage::User(parts)) => parts.push(part),
            _ => self.messages.push(AiMessage::User(vec![part])),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_estimate_counts_letters_pictures_and_the_longest_answer() {
        let words = AiRequest::new("a".repeat(1_000)).text("b".repeat(2_000));
        assert_eq!(
            words.estimate(1_024),
            TokenEstimate {
                tokens_in: 1_000,
                tokens_out: 1_024
            }
        );
        let pictures = words.image("image/png", vec![0; 9]).image("image/png", vec![0; 9]);
        assert_eq!(pictures.estimate(1_024).tokens_in, 51_000);
    }
}
