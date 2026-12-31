use std::collections::{HashMap, HashSet};
use std::time::Instant;

use laravel::rate_limit::TooManyAttempts;
use laravel::str::Uuid;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use typesafe_sdk::{Answer, Question};

use crate::ai::mask::long_numbers;
use crate::ai::{Ai, AiError, AiRequest, AiTask, AiTaskName, DecisionRequest};
use crate::models::{Account, AiCapability};

pub const BANK_IMPORT_CLASSIFICATION: AiTask = AiTask {
    name: AiTaskName::BankImportClassification,
    capability: AiCapability::Decision,
};
pub const BANK_IMPORT_CLASSIFICATION_STRUCTURED: AiTask = AiTask {
    name: AiTaskName::BankImportClassificationStructured,
    capability: AiCapability::Text,
};
pub const MAX_ROWS_PER_DECISION: usize = 25;
/// How large one decision request may get. Each row repeats the whole chart of accounts: 25 rows were 73 KB with 22
/// accounts, 0.6 MB with 200 and 1.4 MB with 500. This is about 64,000 tokens at 4 bytes for a token, which leaves room
/// for the answer in a context of 128,000 tokens.
const MAX_DECISION_BYTES: usize = 256 * 1024;
pub const CONFIDENCE_THRESHOLD: f64 = 0.90;
pub const MINIMUM_TOP_TWO_MARGIN: f64 = 0.10;
pub const NO_CONFIDENT_MATCH: &str = "no_confident_match";

#[derive(Debug, Clone)]
pub struct BankImportClassificationRow {
    pub row: usize,
    pub entry_date: String,
    pub amount: String,
    pub is_inflow: bool,
    pub description: String,
    pub reference: Option<String>,
    pub party: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StructuredClassificationResponse {
    answers: Vec<StructuredRowAnswer>,
}

#[derive(Debug, Deserialize)]
struct StructuredRowAnswer {
    row: usize,
    choice: String,
    confidence: f64,
    choice_probability: f64,
    runner_up_probability: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BankImportCategorySuggestionStatus {
    Suggested,
    Abstained,
    Unavailable,
}

#[derive(Debug, Clone, Serialize)]
pub struct BankImportCategorySuggestion {
    pub status: BankImportCategorySuggestionStatus,
    /// Stable machine-readable policy/provider reason. `suggested` means the account metadata is present.
    pub reason: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invocation_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_label: Option<String>,
}

impl BankImportCategorySuggestion {
    fn suggested(account: &Account, confidence: f64, invocation_id: Uuid, model_label: String) -> Self {
        Self {
            status: BankImportCategorySuggestionStatus::Suggested,
            reason: "suggested",
            message: format!("Suggested account {} · {}", account.account_number, account.name),
            account_id: Some(account.id),
            account_number: Some(account.account_number.clone()),
            account_name: Some(account.name.clone()),
            account_type: Some(account.account_type.clone()),
            confidence: Some(confidence),
            invocation_id: Some(invocation_id),
            model_label: Some(model_label),
        }
    }

    fn abstained(
        reason: &'static str,
        message: impl Into<String>,
        invocation_id: Option<Uuid>,
        model_label: Option<String>,
    ) -> Self {
        Self {
            status: BankImportCategorySuggestionStatus::Abstained,
            reason,
            message: message.into(),
            account_id: None,
            account_number: None,
            account_name: None,
            account_type: None,
            confidence: None,
            invocation_id,
            model_label,
        }
    }

    fn unavailable(reason: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: BankImportCategorySuggestionStatus::Unavailable,
            reason,
            message: message.into(),
            account_id: None,
            account_number: None,
            account_name: None,
            account_type: None,
            confidence: None,
            invocation_id: None,
            model_label: None,
        }
    }
}

#[derive(Debug)]
struct Candidate {
    surrogate: String,
    account: Account,
}

/// Builds the deterministic candidate map. Account UUIDs never become model choices;
/// the surrogate is meaningful only inside one classification batch.
fn candidates(workspace_id: Uuid, bank_account_id: Uuid, accounts: &[Account]) -> Vec<Candidate> {
    let mut eligible: Vec<Account> = accounts
        .iter()
        .filter(|account| account.workspace_id == workspace_id && account.is_active && account.id != bank_account_id)
        .cloned()
        .collect();
    eligible.sort_by(|left, right| {
        left.account_number
            .cmp(&right.account_number)
            .then_with(|| left.id.to_string().cmp(&right.id.to_string()))
    });
    eligible
        .into_iter()
        .enumerate()
        .map(|(index, account)| Candidate {
            surrogate: format!("acct_{:03}", index + 1),
            account,
        })
        .collect()
}

fn candidate_description(account: &Account) -> String {
    long_numbers(&format!(
        "{} · {} — type {}, subtype {}, normal balance {}",
        account.account_number,
        account.name,
        account.account_type,
        account.subtype.as_deref().unwrap_or("none"),
        account.normal_balance
    ))
}

fn criteria(candidates: &[Candidate]) -> Vec<(String, Option<typesafe_sdk::JsonContent>)> {
    let mut criteria: Vec<(String, Option<typesafe_sdk::JsonContent>)> = candidates
        .iter()
        .map(|candidate| {
            (
                candidate.surrogate.clone(),
                Some(candidate_description(&candidate.account).into()),
            )
        })
        .collect();
    criteria.push((
        NO_CONFIDENT_MATCH.to_string(),
        Some("No active account is a confident match; abstain rather than guessing.".into()),
    ));
    criteria
}

fn row_state(row: &BankImportClassificationRow) -> Value {
    json!({
        "row": row.row,
        "date": row.entry_date,
        "amount": row.amount,
        "direction": if row.is_inflow { "bank_inflow" } else { "bank_outflow" },
        "offset_side": if row.is_inflow { "credit" } else { "debit" },
        "description": long_numbers(&row.description),
        "reference": row.reference.as_deref().map(long_numbers),
        "party": row.party.as_deref().map(long_numbers),
    })
}

fn question_name(row: usize) -> String {
    format!("row_{row}")
}

const DECISION_QUESTION: &str = "Choose the offset account for bank import row {row}. This is a {direction}; the chosen account is the {side} counterpart. Use no_confident_match unless the evidence is clear.";

/// How many of the next rows go into one decision request.
fn rows_in_decision(
    rows: &[BankImportClassificationRow],
    criteria: &[(String, Option<typesafe_sdk::JsonContent>)],
) -> usize {
    let most = rows.len().min(MAX_ROWS_PER_DECISION);
    let sizes = rows[..most].iter().map(|row| {
        let request = decision_request(std::slice::from_ref(row), criteria);
        json!([request.state, request.questions]).to_string().len()
    });
    let mut total = 0;
    let fitting = sizes
        .take_while(|size| {
            total += size;
            total <= MAX_DECISION_BYTES
        })
        .count();
    fitting.max(1)
}

fn decision_request(
    rows: &[BankImportClassificationRow],
    criteria: &[(String, Option<typesafe_sdk::JsonContent>)],
) -> DecisionRequest {
    let state = rows.iter().map(row_state).collect::<Vec<_>>();
    let mut request = DecisionRequest::new(state).prompt(DECISION_QUESTION);
    for row in rows {
        let (direction, side) = if row.is_inflow {
            ("bank inflow", "credit")
        } else {
            ("bank outflow", "debit")
        };
        request = request.question(
            question_name(row.row),
            Question::choice(
                DECISION_QUESTION
                    .replace("{row}", &row.row.to_string())
                    .replace("{direction}", direction)
                    .replace("{side}", side),
                criteria.iter().cloned(),
            ),
        );
    }
    request
}

fn structured_output_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["answers"],
        "properties": {
            "answers": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["row", "choice", "confidence", "choice_probability", "runner_up_probability"],
                    "properties": {
                        "row": { "type": "integer", "minimum": 1 },
                        "choice": { "type": "string" },
                        "confidence": { "type": "number", "minimum": 0, "maximum": 1 },
                        "choice_probability": { "type": "number", "minimum": 0, "maximum": 1 },
                        "runner_up_probability": { "type": "number", "minimum": 0, "maximum": 1 }
                    }
                }
            }
        }
    })
}

fn structured_request(
    rows: &[BankImportClassificationRow],
    criteria: &[(String, Option<typesafe_sdk::JsonContent>)],
) -> AiRequest {
    let candidates = criteria
        .iter()
        .map(|(surrogate, description)| {
            json!({
                "choice": surrogate,
                "account": description.as_ref().map(|content| json!(content)).unwrap_or(Value::Null),
            })
        })
        .collect::<Vec<_>>();
    let rows = rows.iter().map(row_state).collect::<Vec<_>>();
    let facts = json!({
        "rows": rows,
        "candidate_accounts": candidates,
        "required_choice": "Choose exactly one candidate choice per row. Use no_confident_match unless the evidence is clear.",
        "direction_rule": "bank_inflow means the offset account is credit; bank_outflow means the offset account is debit.",
    });
    AiRequest::new(
        "You classify bank import rows into chart-of-account offset categories. Choose only the account surrogate. Never alter amount, date, sign, direction, reference, or party. Return confidence and probability estimates as numbers from 0 to 1.",
    )
    .text(facts.to_string())
    .schema("bank_import_classification", structured_output_schema())
    .max_tokens(4096)
}

fn valid_unit_interval(value: f64) -> bool {
    value.is_finite() && (0.0..=1.0).contains(&value)
}

fn margin_meets_threshold(margin: f64) -> bool {
    // Provider probabilities are binary floats; treat representation noise around the
    // decimal policy boundary as the boundary, while genuinely smaller margins still fail closed.
    margin + 1e-12 >= MINIMUM_TOP_TWO_MARGIN
}

fn classify_choice_values(
    choice_label: &str,
    confidence: f64,
    margin: f64,
    candidates_by_surrogate: &HashMap<String, &Account>,
    invocation_id: Uuid,
    model_label: &str,
) -> BankImportCategorySuggestion {
    let invocation = Some(invocation_id);
    let model = Some(model_label.to_string());
    if choice_label == NO_CONFIDENT_MATCH {
        return BankImportCategorySuggestion::abstained(
            "no_confident_match",
            "The model found no confident account match.",
            invocation,
            model,
        );
    }
    let Some(account) = candidates_by_surrogate.get(choice_label).copied() else {
        return BankImportCategorySuggestion::abstained(
            "candidate_mismatch",
            "The provider returned a label outside the workspace candidate set; no category was suggested.",
            invocation,
            model,
        );
    };
    if confidence < CONFIDENCE_THRESHOLD {
        let mut suggestion = BankImportCategorySuggestion::abstained(
            "below_confidence_threshold",
            format!(
                "Confidence {:.3} is below the required {:.2}.",
                confidence, CONFIDENCE_THRESHOLD
            ),
            invocation,
            model,
        );
        suggestion.confidence = Some(confidence);
        return suggestion;
    }
    if !margin_meets_threshold(margin) {
        let mut suggestion = BankImportCategorySuggestion::abstained(
            "unclear_margin",
            format!(
                "Top-two probability margin {:.3} is below the required {:.2}.",
                margin, MINIMUM_TOP_TWO_MARGIN
            ),
            invocation,
            model,
        );
        suggestion.confidence = Some(confidence);
        return suggestion;
    }

    BankImportCategorySuggestion::suggested(account, confidence, invocation_id, model_label.to_string())
}

/// How far the chosen label is ahead of the best other label. It is negative when another label is more probable.
fn choice_margin(answer: &typesafe_sdk::ChoiceAnswer) -> f64 {
    let chosen = answer.probabilities.get(&answer.choice).copied().unwrap_or(0.0);
    let best_other = answer
        .probabilities
        .iter()
        .filter(|(label, _)| **label != answer.choice)
        .map(|(_, probability)| *probability)
        .fold(0.0, f64::max);
    chosen - best_other
}

fn classify_answer(
    answer: Option<&Answer>,
    candidates_by_surrogate: &HashMap<String, &Account>,
    invocation_id: Uuid,
    model_label: &str,
) -> BankImportCategorySuggestion {
    let invocation = Some(invocation_id);
    let model = Some(model_label.to_string());
    let Some(answer) = answer else {
        return BankImportCategorySuggestion::abstained(
            "missing_answer",
            "The provider did not answer this row; no category was suggested.",
            invocation,
            model,
        );
    };
    if matches!(answer, Answer::Refusal(_)) {
        return BankImportCategorySuggestion::abstained(
            "provider_refusal",
            "The provider declined to classify this row; no category was suggested.",
            invocation,
            model,
        );
    }
    let Some(choice) = answer.as_choice() else {
        return BankImportCategorySuggestion::abstained(
            "malformed_answer",
            "The provider answer did not match the required fixed-choice shape; no category was suggested.",
            invocation,
            model,
        );
    };
    classify_choice_values(
        &choice.choice,
        choice.confidence,
        choice_margin(choice),
        candidates_by_surrogate,
        invocation_id,
        model_label,
    )
}

fn classify_structured_response(
    rows: &[BankImportClassificationRow],
    response: &StructuredClassificationResponse,
    candidates_by_surrogate: &HashMap<String, &Account>,
    invocation_id: Uuid,
    model_label: &str,
) -> HashMap<usize, BankImportCategorySuggestion> {
    let mut answers_by_row = HashMap::new();
    let mut duplicate_rows = HashSet::new();
    for answer in &response.answers {
        if answers_by_row.insert(answer.row, answer).is_some() {
            duplicate_rows.insert(answer.row);
        }
    }
    rows.iter()
        .map(|row| {
            let suggestion = match answers_by_row.get(&row.row) {
                _ if duplicate_rows.contains(&row.row) => BankImportCategorySuggestion::abstained(
                    "malformed_answer",
                    "The structured provider returned duplicate answers for this row; no category was suggested.",
                    Some(invocation_id),
                    Some(model_label.to_string()),
                ),
                None => BankImportCategorySuggestion::abstained(
                    "missing_answer",
                    "The structured provider did not answer this row; no category was suggested.",
                    Some(invocation_id),
                    Some(model_label.to_string()),
                ),
                Some(answer)
                    if !valid_unit_interval(answer.confidence)
                        || !valid_unit_interval(answer.choice_probability)
                        || !valid_unit_interval(answer.runner_up_probability) =>
                {
                    BankImportCategorySuggestion::abstained(
                        "malformed_answer",
                        "The structured provider returned invalid confidence or probability values; no category was suggested.",
                        Some(invocation_id),
                        Some(model_label.to_string()),
                    )
                }
                Some(answer) => classify_choice_values(
                    &answer.choice,
                    answer.confidence,
                    answer.choice_probability - answer.runner_up_probability,
                    candidates_by_surrogate,
                    invocation_id,
                    model_label,
                ),
            };
            (row.row, suggestion)
        })
        .collect()
}

fn out_of_time_suggestion() -> BankImportCategorySuggestion {
    BankImportCategorySuggestion::unavailable(
        "time_limit",
        "The AI did not get to this row in time. Validate again, or import fewer rows at once.",
    )
}

fn infrastructure_suggestion() -> BankImportCategorySuggestion {
    BankImportCategorySuggestion::unavailable(
        "classification_infrastructure",
        "AI classification infrastructure failed; validation remains unchanged.",
    )
}

/// The suggestions of a preview that does not ask the AI: the user or the workspace has reached the AI request limit,
/// or the request could not be counted.
pub fn suggestions_without_request(
    rows: &[BankImportClassificationRow],
    error: &laravel::Error,
) -> HashMap<usize, BankImportCategorySuggestion> {
    let suggestion = if error.is::<TooManyAttempts>() {
        BankImportCategorySuggestion::unavailable(
            "rate_limited",
            "Too many AI requests in the last minute. Validate again in a minute for a suggestion.",
        )
    } else {
        infrastructure_suggestion()
    };
    rows.iter().map(|row| (row.row, suggestion.clone())).collect()
}

fn error_suggestion(error: &AiError) -> BankImportCategorySuggestion {
    if error == &AiError::SchemaInvalid {
        return BankImportCategorySuggestion::abstained(
            "schema_invalid",
            "The provider response did not match the required decision schema; no category was suggested.",
            None,
            None,
        );
    }
    let (reason, message) = unavailable_for_error(error);
    BankImportCategorySuggestion::unavailable(reason, message)
}

/// One way to ask the AI for the chunks of a file. A missing model, a missing price or a switch that is off stops it at once. A refused
/// key or an unsupported request can belong to a fallback model that only one chunk needed, so it must happen for two
/// chunks in a row.
#[derive(Default)]
struct AskPath {
    refused_in_a_row: usize,
    stopped: Option<AiError>,
}

impl AskPath {
    fn record(&mut self, error: Option<&AiError>) {
        self.refused_in_a_row = if matches!(error, Some(AiError::Auth | AiError::Unsupported)) {
            self.refused_in_a_row + 1
        } else {
            0
        };
        if self.refused_in_a_row >= 2
            || matches!(
                error,
                Some(AiError::Unconfigured(_) | AiError::TurnedOff | AiError::NoPrice)
            )
        {
            self.stopped = error.cloned();
        }
    }
}

// Decided: an error of a model that was asked always wins over a refusal that asked no model. When the two jobs of a
// bank import, the decision models and then the text models, both give no result, its rows show, in this order: (a)
// the error of the text job when it asked a model; (b) else the error of the decision job when it asked a model; (c)
// else a money limit when either job was refused by one (the decision job's first), else a missing price when either
// job had it, else the configuration answer (not set up, not supported or switched off).
//
// | decision \ text | asked and failed | money limit | no price | configuration |
// | --- | --- | --- | --- | --- |
// | asked and failed | text | decision | decision | decision |
// | money limit | text | decision | decision | decision |
// | no price | text | text | no price | decision |
// | configuration | text | text | text | text when the decision job is not set up or not supported, else decision |
fn shown_error<'a>(decision: &'a AiError, text: &'a AiError) -> &'a AiError {
    let either = |holds: fn(&AiError) -> bool| [decision, text].into_iter().find(|error| holds(error));
    if text.was_asked() {
        text
    } else if decision.was_asked() {
        decision
    } else if let Some(refusal) = either(AiError::is_money_limit).or_else(|| either(|error| *error == AiError::NoPrice))
    {
        refusal
    } else if matches!(decision, AiError::Unconfigured(_) | AiError::Unsupported) {
        text
    } else {
        decision
    }
}

fn unavailable_for_error(error: &AiError) -> (&'static str, String) {
    let cause = match error {
        AiError::TurnedOff => "it is turned off for this workspace",
        AiError::KeyUnreadable => "the server could not read the stored key",
        AiError::Truncated => "the reply was cut off",
        AiError::Refused => "the model declined",
        AiError::DailyLimit | AiError::ServerLimit => "the AI has used its money for today",
        AiError::OverDailyLimit | AiError::OverServerLimit => "this is more than the AI may cost in one day",
        AiError::NoPrice => "the models have no prices",
        other => other.class(),
    };
    (
        match error {
            AiError::Unconfigured(_) => "ai_unconfigured",
            AiError::TurnedOff => "ai_turned_off",
            AiError::Budget | AiError::RequestCap => "budget_exhausted",
            AiError::DailyLimit => "ai_daily_limit",
            AiError::ServerLimit => "ai_server_limit",
            AiError::OverDailyLimit => "ai_over_daily_limit",
            AiError::OverServerLimit => "ai_over_server_limit",
            AiError::NoPrice => "ai_no_price",
            AiError::Auth => "provider_auth",
            AiError::KeyUnreadable => "provider_key_unreadable",
            AiError::RateLimited => "provider_rate_limited",
            AiError::Timeout => "provider_timeout",
            AiError::Unreachable => "provider_unreachable",
            AiError::BlockedUrl(_) => "provider_blocked_url",
            AiError::SchemaInvalid => "schema_invalid",
            AiError::Truncated => "reply_cut_off",
            AiError::Refused => "reply_refused",
            AiError::Unsupported => "unsupported_provider",
            AiError::Provider(_) | AiError::InTransaction => "provider_error",
        },
        format!("AI classification is unavailable ({cause}); validation remains unchanged."),
    )
}

/// Classifies bank-import rows as advisory metadata only. All provider and telemetry failures are
/// converted to per-row unavailable/abstained metadata so validation never depends on AI availability.
/// Rows without an answer at `deadline` are unavailable too, so a slow model cannot hold up the preview.
pub async fn classify_bank_import_rows(
    workspace_id: Uuid,
    user_id: Option<i64>,
    bank_account_id: Uuid,
    accounts: &[Account],
    rows: &[BankImportClassificationRow],
    deadline: Instant,
) -> HashMap<usize, BankImportCategorySuggestion> {
    let candidates = candidates(workspace_id, bank_account_id, accounts);
    if rows.is_empty() {
        return HashMap::new();
    }
    if candidates.is_empty() {
        return rows
            .iter()
            .map(|row| {
                (
                    row.row,
                    BankImportCategorySuggestion::abstained(
                        "no_eligible_accounts",
                        "No active workspace accounts other than the selected bank account are available; no category was suggested.",
                        None,
                        None,
                    ),
                )
            })
            .collect();
    }

    let candidates_by_surrogate: HashMap<String, &Account> = candidates
        .iter()
        .map(|candidate| (candidate.surrogate.clone(), &candidate.account))
        .collect();
    let criteria = criteria(&candidates);
    let ai = Ai::for_workspace(workspace_id, user_id).until(deadline);
    let mut suggestions = HashMap::new();
    let mut decision_path = AskPath::default();
    let mut structured_path = AskPath::default();

    let mut waiting = rows;
    while !waiting.is_empty() {
        let count = if decision_path.stopped.is_some() {
            waiting.len().min(MAX_ROWS_PER_DECISION)
        } else {
            rows_in_decision(waiting, &criteria)
        };
        let (chunk, rest) = waiting.split_at(count);
        waiting = rest;
        if ai.out_of_time() {
            suggestions.extend(chunk.iter().map(|row| (row.row, out_of_time_suggestion())));
            continue;
        }
        let decided = match &decision_path.stopped {
            Some(error) => Ok(Err(error.clone())),
            None => {
                let request = decision_request(chunk, &criteria);
                ai.decide(BANK_IMPORT_CLASSIFICATION, &request).await
            }
        };
        match decided {
            Ok(Ok(outcome)) => {
                decision_path.record(None);
                for row in chunk {
                    let name = question_name(row.row);
                    suggestions.insert(
                        row.row,
                        classify_answer(
                            outcome.value.answers.get(&name),
                            &candidates_by_surrogate,
                            outcome.invocation_id,
                            &outcome.model_label,
                        ),
                    );
                }
            }
            Ok(Err(native_error)) => {
                decision_path.record(Some(&native_error));
                if matches!(native_error, AiError::RequestCap | AiError::TurnedOff) {
                    for row in chunk {
                        suggestions.insert(row.row, error_suggestion(&native_error));
                    }
                    continue;
                }
                if ai.out_of_time() {
                    suggestions.extend(chunk.iter().map(|row| (row.row, out_of_time_suggestion())));
                    continue;
                }

                let classified = match &structured_path.stopped {
                    Some(error) => Ok(Err(error.clone())),
                    None => {
                        let structured = structured_request(chunk, &criteria);
                        ai.json::<StructuredClassificationResponse>(BANK_IMPORT_CLASSIFICATION_STRUCTURED, &structured)
                            .await
                    }
                };
                match classified {
                    Ok(Ok(outcome)) => {
                        structured_path.record(None);
                        suggestions.extend(classify_structured_response(
                            chunk,
                            &outcome.value,
                            &candidates_by_surrogate,
                            outcome.invocation_id,
                            &outcome.model_label,
                        ));
                    }
                    Ok(Err(_)) if ai.out_of_time() => {
                        suggestions.extend(chunk.iter().map(|row| (row.row, out_of_time_suggestion())));
                    }
                    Ok(Err(structured_error)) => {
                        structured_path.record(Some(&structured_error));
                        let error = shown_error(&native_error, &structured_error);
                        for row in chunk {
                            suggestions.insert(row.row, error_suggestion(error));
                        }
                    }
                    Err(_) => {
                        suggestions.extend(chunk.iter().map(|row| (row.row, infrastructure_suggestion())));
                    }
                }
            }
            Err(_) => {
                suggestions.extend(chunk.iter().map(|row| (row.row, infrastructure_suggestion())));
            }
        }
    }

    suggestions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_chart_of_accounts_gets_fewer_rows_in_one_request() {
        let rows: Vec<_> = (1..=30)
            .map(|row| BankImportClassificationRow {
                row,
                entry_date: "2026-12-10".to_string(),
                amount: "1250.00".to_string(),
                is_inflow: false,
                description: "Card payment to a supplier of office goods".to_string(),
                reference: Some("CHK-2041".to_string()),
                party: None,
            })
            .collect();
        let size = |rows: &[BankImportClassificationRow], criteria: &[_]| {
            let request = decision_request(rows, criteria);
            json!([request.state, request.questions]).to_string().len()
        };
        for (accounts, expected) in [(22, 25), (200, 11), (500, 4), (5000, 1)] {
            let criteria: Vec<_> = (1..=accounts)
                .map(|number| {
                    let text = format!("{number} · Office supplies and expenses — type expense, subtype operating_expense, normal balance debit");
                    (format!("acct_{number:03}"), Some(text.into()))
                })
                .collect();
            let count = rows_in_decision(&rows, &criteria);
            assert_eq!(count, expected);
            assert!(count == 1 || size(&rows[..count], &criteria) <= MAX_DECISION_BYTES);
        }
    }
}
