use std::time::Duration;

use typesafe_sdk::{JsonContent, Question};

use crate::ai::usage::TokenEstimate;

#[derive(Clone, Debug)]
pub struct DecisionImage {
    /// The placeholder that appears in `state`, question instructions, or criteria, such as `<photo>`.
    pub reference: String,
    pub mime: String,
    pub data: Vec<u8>,
}

/// A typed System One decision request. Question types and answers use the type-safe wire
/// contract, while transport stays on Books' guarded HTTP client.
#[derive(Clone, Debug)]
pub struct DecisionRequest {
    /// Our own wording of the questions, without the data in them. Its fingerprint is saved with the call.
    pub prompt: Option<&'static str>,
    pub state: JsonContent,
    pub questions: Vec<(String, Question)>,
    pub images: Vec<DecisionImage>,
    pub timeout: Duration,
}

impl DecisionRequest {
    pub fn new(state: impl Into<JsonContent>) -> Self {
        Self {
            prompt: None,
            state: state.into(),
            questions: Vec::new(),
            images: Vec::new(),
            timeout: Duration::from_secs(60),
        }
    }

    pub fn prompt(mut self, prompt: &'static str) -> Self {
        self.prompt = Some(prompt);
        self
    }

    pub fn question(mut self, name: impl Into<String>, question: Question) -> Self {
        self.questions.push((name.into(), question));
        self
    }

    /// Attaches an image. SubQ sends every image with the decision request; use
    /// `referenced_image` when a generic System One provider may need a text placeholder.
    pub fn image(mut self, mime: impl Into<String>, data: Vec<u8>) -> Self {
        self.images.push(DecisionImage {
            reference: String::new(),
            mime: mime.into(),
            data,
        });
        self
    }

    /// Attaches an image under the exact placeholder used in the request text, such as `<photo>`.
    pub fn referenced_image(mut self, reference: impl Into<String>, mime: impl Into<String>, data: Vec<u8>) -> Self {
        self.images.push(DecisionImage {
            reference: reference.into(),
            mime: mime.into(),
            data,
        });
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn has_images(&self) -> bool {
        !self.images.is_empty()
    }

    /// What the request may use. The answers only repeat names and options of the questions, so they are
    /// not longer than the questions.
    pub(crate) fn estimate(&self) -> TokenEstimate {
        // A question that can't be written down is refused before anything is sent.
        let letters = |json: serde_json::Result<String>| json.map_or(0, |json| json.len());
        let questions = letters(serde_json::to_string(&self.questions));
        let state = letters(serde_json::to_string(&self.state));
        TokenEstimate::new(state + questions, self.images.len(), questions.div_ceil(3))
    }
}
