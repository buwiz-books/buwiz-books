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

    /// What the request may use.
    pub(crate) fn estimate(&self) -> TokenEstimate {
        // A question that can't be written down is refused before anything is sent.
        let letters = |json: serde_json::Result<String>| json.map_or(0, |json| json.len());
        let questions = letters(serde_json::to_string(&self.questions));
        let state = letters(serde_json::to_string(&self.state));
        let pictures = self.images.len() * TokenEstimate::TOKENS_PER_PICTURE;
        let answers = self
            .questions
            .iter()
            .map(|(name, question)| answer_tokens(name, question));
        TokenEstimate::new(state + questions, pictures, answers.sum())
    }
}

/// The type, the confidence and the punctuation of one answer.
const TOKENS_PER_ANSWER: usize = 40;
/// The probability of one option and its punctuation.
const TOKENS_PER_OPTION: usize = 8;

/// An answer repeats the names of the options, each with a probability, and never their descriptions. The steps of a
/// score are their own names.
fn answer_tokens(name: &str, question: &Question) -> usize {
    let (options, letters) = match question {
        Question::Choice { criteria, .. } => {
            let chosen = criteria.keys().map(String::len).max().unwrap_or(0);
            (criteria.len(), chosen + criteria.keys().map(String::len).sum::<usize>())
        }
        Question::Score { criteria, .. } => (
            criteria.len(),
            serde_json::to_string(criteria).map_or(0, |json| json.len()),
        ),
        // Nothing is known about its answer, so all of its text counts.
        Question::Raw(question) => (0, serde_json::to_string(question).map_or(0, |json| json.len())),
        _ => (0, 0),
    };
    (name.len() + letters).div_ceil(3) + options * TOKENS_PER_OPTION + TOKENS_PER_ANSWER
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_of_a_decision_is_counted_from_its_options_and_not_from_their_descriptions() {
        let estimate = |options: usize, description: &str| {
            let options = (0..options).map(|option| (format!("acct_{option:04}"), Some(description.into())));
            DecisionRequest::new("a payment")
                .question("row_1", Question::choice("Which account?", options))
                .estimate()
        };
        let short = estimate(200, "Rent");
        let long = estimate(200, &"Rent of the office ".repeat(50));
        // 5 letters of the name, 201 option names of 9 letters, 200 probabilities and the answer itself.
        assert_eq!(short.tokens_out, 605 + 1_600 + 40);
        assert_eq!(long.tokens_out, short.tokens_out);
        assert!(long.tokens_in > short.tokens_in);
        assert!(estimate(400, "Rent").tokens_out > short.tokens_out);
    }
}
