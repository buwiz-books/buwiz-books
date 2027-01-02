//! The models that passed the exam with the text that we send now. Nobody else reads a sentence.

use std::sync::LazyLock;

use laravel::config::app::Environment;
use serde::{Deserialize, Serialize};

use super::ask_ai;
use crate::config::services::EveningWords;
use crate::models::AiProviderKind;

/// A line of exam/evening/passed.json. The command `exam:evening` prints it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Passed {
    pub kind: String,
    pub model_id: String,
    /// Of our text, when the model passed.
    pub fingerprint: String,
    pub runs: usize,
    pub wrong: usize,
}

/// How many runs an exam has: each of its 44 sentences five times.
pub const RUNS: usize = 220;

static PASSED: LazyLock<Vec<Passed>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../exam/evening/passed.json")).expect("passed.json has lines of the exam")
});

/// The models of these lines that may read a sentence now.
///
/// Decided: a line counts only with the fingerprint of the text of now, so a changed text turns the words off until a
/// model passes again. The price is one exam for every change of a word in it.
///
/// Decided: a provider whose address the business chooses never counts, because the same name there can be another model.
/// The price is that a model that runs at home reads no sentence.
pub fn of_now(lines: &[Passed]) -> Vec<(AiProviderKind, String)> {
    let fingerprint = ask_ai::fingerprint();
    let counts = |line: &&Passed| line.fingerprint == fingerprint && line.runs == RUNS && line.wrong == 0;
    let lines = lines.iter().filter(counts);
    lines
        .filter_map(|line| Some((AiProviderKind::parse(&line.kind)?, line.model_id.clone())))
        .filter(|(kind, _)| !kind.requires_base_url())
        .collect()
}

pub(super) fn models() -> Vec<(AiProviderKind, String)> {
    let config = laravel::config();
    let made_up = config.section::<EveningWords>().test_model.as_deref();
    let mut models = of_now(&PASSED);
    models.extend(test_model(&config.app.env, made_up));
    models
}

/// A model with made-up answers, as "openai:name", for tests and pictures. A live server does not read it.
fn test_model(environment: &Environment, setting: Option<&str>) -> Option<(AiProviderKind, String)> {
    let is_for_tests = matches!(environment, Environment::Local | Environment::Testing);
    let (kind, model_id) = setting.filter(|_| is_for_tests)?.split_once(':')?;
    Some((AiProviderKind::parse(kind)?, model_id.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_test_server_reads_the_model_for_tests() {
        let model = Some("openai:made-up");
        let found = Some((AiProviderKind::OpenAi, "made-up".to_owned()));
        assert_eq!(test_model(&Environment::Testing, model), found);
        assert_eq!(test_model(&Environment::Local, model), found);
        for live in [
            Environment::Production,
            Environment::Staging,
            Environment::Other("preview".into()),
        ] {
            assert_eq!(test_model(&live, model), None);
        }
        assert_eq!(test_model(&Environment::Testing, None), None);
    }

    #[test]
    fn every_line_of_the_file_is_read() {
        for line in PASSED.iter() {
            let kind = AiProviderKind::parse(&line.kind);
            assert!(kind.is_some_and(|kind| !kind.requires_base_url()), "{line:?}");
            assert_eq!((line.runs, line.wrong), (RUNS, 0), "{line:?}");
        }
    }
}
