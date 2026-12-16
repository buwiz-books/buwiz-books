//! Narrow planning schema projection, pure local routing (F5.1), and bounded
//! `assistant_plan` gateway invocation (F5.2) for ordinary chat.
//!
//! Projects eligible F3 operations from the single TMP registry into a strict
//! planning schema, routes explicit/exact/ambiguous/multi-intent/attachment/
//! denied/unsupported turns without calling any AI provider, and enforces a
//! shared HTTP attempt + deadline budget with planner-only strict JSON parsing
//! when unresolved ordinary questions require one structured intent proposal.

use std::collections::BTreeSet;
use std::time::Duration;

use laravel::str::Uuid;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::activity::{eligible_operation, eligible_operations};
use super::tmp::{Operation, Parameter, TokenKind, books_registry};
use crate::ai::{Ai, AiError, AiRequest, AiTask, RequestBudget};
use crate::config::services::Assistant;
use crate::models::{AiCapability, WorkspaceRole};

pub const ASSISTANT_PLAN: AiTask = AiTask {
    name: "assistant_plan",
    capability: AiCapability::Text,
};
pub const PLAN_MAX_HTTP_ATTEMPTS: u32 = 2;
pub const PLAN_DEADLINE: Duration = Duration::from_secs(10);
pub const PLAN_MAX_TOKENS: u32 = 256;
pub const PLAN_SCHEMA_NAME: &str = "assistant_plan";

const MUTATION_PHRASES: &[&str] = &[
    "change this entry",
    "edit this entry",
    "update this entry",
    "delete this entry",
    "void this entry",
    "post this entry",
    "change journal",
    "edit journal",
    "update journal",
    "delete journal",
    "void journal",
    "post journal",
    "create journal",
    "record journal",
    "delete transaction",
    "void transaction",
    "edit transaction",
    "update transaction",
    "post transaction",
    "delete account",
    "update account",
    "close period",
    "reopen period",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ScopeChoice {
    pub id: String,
    pub label: String,
}

impl ScopeChoice {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlannedField {
    pub name: String,
    pub description: String,
    pub kind: TokenKind,
    pub required: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<String>,
    pub accepts_scope: bool,
}

impl PlannedField {
    fn from_parameter(param: &Parameter) -> Self {
        Self {
            name: param.name.clone(),
            description: param.description.clone(),
            kind: param.kind,
            required: param.required,
            values: param.values.clone(),
            accepts_scope: param.default.as_deref() == Some("@view"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlannedOperation {
    pub id: String,
    pub label: String,
    pub description: String,
    pub metric_version: u32,
    pub fields: Vec<PlannedField>,
}

impl PlannedOperation {
    fn from_operation(op: &Operation) -> Self {
        Self {
            id: op.id.clone(),
            label: op.label.clone(),
            description: op.description.clone(),
            metric_version: op.metric_version,
            fields: op.parameters.iter().map(PlannedField::from_parameter).collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlanningCatalog {
    operations: Vec<PlannedOperation>,
}

impl PlanningCatalog {
    pub fn for_role(role: WorkspaceRole, local_pilot: bool) -> Self {
        let operations = eligible_operations(role, local_pilot)
            .iter()
            .map(PlannedOperation::from_operation)
            .collect();
        Self { operations }
    }

    pub fn from_operations(operations: &[Operation], role: WorkspaceRole, local_pilot: bool) -> Self {
        let operations = operations
            .iter()
            .filter_map(|op| eligible_operation(op, role, local_pilot))
            .map(|op| PlannedOperation::from_operation(&op))
            .collect();
        Self { operations }
    }

    pub fn is_empty(&self) -> bool {
        self.operations.is_empty()
    }

    pub fn operations(&self) -> &[PlannedOperation] {
        &self.operations
    }

    pub fn get(&self, id: &str) -> Option<&PlannedOperation> {
        self.operations.iter().find(|op| op.id == id)
    }

    /// Narrow JSON Schema for `assistant_plan` structured output.
    /// Returns `None` when no operations are eligible so no provider call can be constructed.
    pub fn json_schema(&self, scope_choices: &[ScopeChoice]) -> Option<Value> {
        if self.operations.is_empty() {
            return None;
        }

        let mut operation_enum: Vec<Value> = self.operations.iter().map(|op| json!(op.id)).collect();
        operation_enum.push(Value::Null);

        let field_names: BTreeSet<&str> = self
            .operations
            .iter()
            .flat_map(|op| op.fields.iter().map(|f| f.name.as_str()))
            .collect();
        let field_enum: Vec<Value> = field_names.into_iter().map(|name| json!(name)).collect();

        let max_hints = self
            .operations
            .iter()
            .map(|op| op.fields.len())
            .max()
            .unwrap_or(0)
            .max(1);

        let has_valid_scope = scope_choices.iter().any(|s| !s.id.trim().is_empty());
        let source_enum = if has_valid_scope {
            json!(["question", "scope"])
        } else {
            json!(["question"])
        };

        Some(json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["kind", "operation", "hints"],
            "properties": {
                "kind": {
                    "type": "string",
                    "enum": ["propose", "clarify", "unsupported"]
                },
                "operation": {
                    "type": ["string", "null"],
                    "enum": operation_enum
                },
                "hints": {
                    "type": "array",
                    "maxItems": max_hints,
                    "items": {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["field", "source", "text"],
                        "properties": {
                            "field": {
                                "type": "string",
                                "enum": field_enum
                            },
                            "source": {
                                "type": "string",
                                "enum": source_enum
                            },
                            "text": {
                                "type": "string",
                                "minLength": 1,
                                "maxLength": 200
                            }
                        }
                    }
                }
            }
        }))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TurnInput<'a> {
    pub question: &'a str,
    pub explicit_operation: Option<&'a str>,
    pub provided_fields: &'a [String],
    pub has_attachments: bool,
    pub scope_choices: &'a [ScopeChoice],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchSource {
    Explicit,
    ExactPhrase,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnavailableReason {
    NoEligibleOperations,
    OperationNotEligible { operation_id: String },
    UnknownOperation,
    EmptyQuestion,
    UnsupportedMutation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouteDecision {
    Direct {
        operation_id: String,
        metric_version: u32,
        source: MatchSource,
        missing_fields: Vec<String>,
    },
    NeedsPlan {
        operations: Vec<String>,
        schema: Value,
    },
    Ambiguous {
        candidates: Vec<String>,
    },
    MultiIntent {
        candidates: Vec<String>,
    },
    SeparateAttachments,
    Denied,
    Unavailable {
        reason: UnavailableReason,
    },
}

impl RouteDecision {
    pub fn requires_provider(&self) -> bool {
        matches!(self, Self::NeedsPlan { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanKind {
    Propose,
    Clarify,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PlanHint {
    pub field: String,
    pub source: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelPlan {
    pub kind: PlanKind,
    pub operation: Option<String>,
    pub hints: Vec<PlanHint>,
}

#[derive(Debug)]
pub struct PlanCallOutcome {
    pub plan: ModelPlan,
    pub invocation_id: Uuid,
    pub model_label: String,
    pub http_attempts: u32,
    pub tokens_in: Option<i32>,
    pub tokens_out: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanCallError {
    Disabled,
    NoEligibleOperations,
    Provider(AiError),
}

pub fn planning_enabled() -> bool {
    laravel::config().section::<Assistant>().planning_enabled
}

/// Builds the narrow, schema-only `AiRequest` for `assistant_plan`. Contains
/// only the current question, the eligible operation metadata, and opaque scope
/// choices — never conversation history, balances, account lists, or tools.
pub fn build_plan_request(
    question: &str,
    catalog: &PlanningCatalog,
    scope_choices: &[ScopeChoice],
) -> Option<AiRequest> {
    let trimmed = question.trim();
    if trimmed.is_empty() || catalog.is_empty() {
        return None;
    }
    let schema = catalog.json_schema(scope_choices)?;
    let payload = json!({
        "question": trimmed,
        "allowed_operations": catalog.operations(),
        "scope_choices": scope_choices,
    });
    let system = concat!(
        "You are Books' narrow intent planner. Select at most one operation from allowed_operations, ",
        "or return kind \"clarify\" or \"unsupported\". ",
        "Never invent IDs, totals, dates, links, permissions, or approvals. ",
        "Every hint must set source to \"question\" with literal words copied from the question, ",
        "or to an id from scope_choices. ",
        "Reply with a single JSON object matching the schema and nothing else."
    );
    Some(
        AiRequest::new(system)
            .text(payload.to_string())
            .schema(PLAN_SCHEMA_NAME, schema)
            .max_tokens(PLAN_MAX_TOKENS)
            .timeout(PLAN_DEADLINE),
    )
}

/// Runs one logical `assistant_plan` call through the existing AI gateway with
/// the default 2-HTTP-attempt cap, 10-second wall-clock deadline, strict
/// whole-response JSON parsing, and existing workspace quota reservations.
pub async fn plan_question(
    workspace_id: Uuid,
    user_id: Option<i64>,
    role: WorkspaceRole,
    local_pilot: bool,
    question: &str,
    scope_choices: &[ScopeChoice],
) -> laravel::Result<Result<PlanCallOutcome, PlanCallError>> {
    if !planning_enabled() {
        return Ok(Err(PlanCallError::Disabled));
    }
    let catalog = PlanningCatalog::for_role(role, local_pilot);
    if catalog.is_empty() {
        return Ok(Err(PlanCallError::NoEligibleOperations));
    }
    let budget = RequestBudget::new(PLAN_MAX_HTTP_ATTEMPTS, PLAN_DEADLINE);
    plan_catalog_with_budget(workspace_id, user_id, &catalog, question, scope_choices, &budget).await
}

/// Runs one logical `assistant_plan` call against an explicit `PlanningCatalog`
/// and caller-supplied `RequestBudget`.
pub async fn plan_catalog_with_budget(
    workspace_id: Uuid,
    user_id: Option<i64>,
    catalog: &PlanningCatalog,
    question: &str,
    scope_choices: &[ScopeChoice],
    budget: &RequestBudget,
) -> laravel::Result<Result<PlanCallOutcome, PlanCallError>> {
    if !planning_enabled() {
        return Ok(Err(PlanCallError::Disabled));
    }
    let Some(request) = build_plan_request(question, catalog, scope_choices) else {
        return Ok(Err(PlanCallError::NoEligibleOperations));
    };
    let result = Ai::for_workspace(workspace_id, user_id)
        .json_strict_bounded::<ModelPlan>(ASSISTANT_PLAN, &request, budget)
        .await?;
    Ok(match result {
        Ok(outcome) => Ok(PlanCallOutcome {
            plan: outcome.value,
            invocation_id: outcome.invocation_id,
            model_label: outcome.model_label,
            http_attempts: outcome.http_attempts,
            tokens_in: outcome.tokens_in,
            tokens_out: outcome.tokens_out,
        }),
        Err(error) => Err(PlanCallError::Provider(error)),
    })
}

pub fn route_books_turn(role: WorkspaceRole, local_pilot: bool, input: &TurnInput<'_>) -> RouteDecision {
    route_turn(books_registry().all(), role, local_pilot, input)
}

pub fn route_turn(
    operations: &[Operation],
    role: WorkspaceRole,
    local_pilot: bool,
    input: &TurnInput<'_>,
) -> RouteDecision {
    if !operations.iter().any(|op| op.policy.allows(role)) {
        return RouteDecision::Denied;
    }

    if input.has_attachments {
        return RouteDecision::SeparateAttachments;
    }

    if let Some(explicit) = input.explicit_operation {
        return route_explicit(operations, role, local_pilot, explicit, input);
    }

    let trimmed = input.question.trim();
    if trimmed.is_empty() {
        return RouteDecision::Unavailable {
            reason: UnavailableReason::EmptyQuestion,
        };
    }

    // Leading `/` or `!` with no extra arguments is an explicit operation command.
    if let Some(command) = parse_explicit_command(trimmed, operations) {
        return route_explicit(operations, role, local_pilot, command, input);
    }

    let normalized = normalize_phrase(trimmed);
    if normalized.is_empty() {
        return RouteDecision::Unavailable {
            reason: UnavailableReason::EmptyQuestion,
        };
    }

    // 1. Exact unambiguous match on the full question bypasses inference.
    let exact_matches: Vec<&Operation> = operations
        .iter()
        .filter(|op| exact_operation_match(op, &normalized))
        .collect();
    if !exact_matches.is_empty() {
        return resolve_matched_operations(&exact_matches, role, local_pilot, MatchSource::ExactPhrase, input);
    }

    // 2. Reject explicit mutating/elevated write requests before planning (F6 owns writes).
    if contains_mutation_phrase(&normalized) {
        return RouteDecision::Unavailable {
            reason: UnavailableReason::UnsupportedMutation,
        };
    }

    // 3. Detect embedded operation phrases for multi-intent, denied, or excluded ops.
    let embedded_matches: Vec<&Operation> = operations
        .iter()
        .filter(|op| embedded_operation_match(op, &normalized))
        .collect();

    if embedded_matches.len() >= 2 {
        let permitted: Vec<&Operation> = embedded_matches
            .iter()
            .copied()
            .filter(|op| op.policy.allows(role))
            .collect();
        if permitted.is_empty() {
            return RouteDecision::Denied;
        }
        let eligible_ids: Vec<String> = permitted
            .iter()
            .filter_map(|op| eligible_operation(op, role, local_pilot).map(|e| e.id))
            .collect();
        return RouteDecision::MultiIntent {
            candidates: eligible_ids,
        };
    }

    if let [only] = embedded_matches.as_slice() {
        if !only.policy.allows(role) {
            return RouteDecision::Denied;
        }
        if eligible_operation(only, role, local_pilot).is_none() {
            return RouteDecision::Unavailable {
                reason: UnavailableReason::OperationNotEligible {
                    operation_id: only.id.clone(),
                },
            };
        }
    }

    // 4. Empty eligible catalog never calls a provider.
    let catalog = PlanningCatalog::from_operations(operations, role, local_pilot);
    let Some(schema) = catalog.json_schema(input.scope_choices) else {
        return RouteDecision::Unavailable {
            reason: UnavailableReason::NoEligibleOperations,
        };
    };

    // 5. Short ambiguous queries that match 2+ eligible operations' labels/intents ask the user.
    let ambiguous_eligible: Vec<String> = operations
        .iter()
        .filter_map(|op| eligible_operation(op, role, local_pilot))
        .filter(|op| ambiguous_token_match(op, &normalized))
        .map(|op| op.id)
        .collect();
    if ambiguous_eligible.len() >= 2 {
        return RouteDecision::Ambiguous {
            candidates: ambiguous_eligible,
        };
    }

    // 6. Unresolved ordinary question with a non-empty eligible set needs one narrow plan.
    RouteDecision::NeedsPlan {
        operations: catalog.operations().iter().map(|op| op.id.clone()).collect(),
        schema,
    }
}

fn route_explicit(
    operations: &[Operation],
    role: WorkspaceRole,
    local_pilot: bool,
    raw_key: &str,
    input: &TurnInput<'_>,
) -> RouteDecision {
    let key = raw_key.trim();
    if key.is_empty() {
        return RouteDecision::Unavailable {
            reason: UnavailableReason::UnknownOperation,
        };
    }
    let stripped = key.strip_prefix('!').unwrap_or(key).trim();
    let normalized = normalize_phrase(stripped);
    let matches: Vec<&Operation> = operations
        .iter()
        .filter(|op| {
            op.id.eq_ignore_ascii_case(stripped)
                || op.slash.eq_ignore_ascii_case(stripped)
                || exact_operation_match(op, &normalized)
        })
        .collect();
    if matches.is_empty() {
        return RouteDecision::Unavailable {
            reason: UnavailableReason::UnknownOperation,
        };
    }
    resolve_matched_operations(&matches, role, local_pilot, MatchSource::Explicit, input)
}

fn resolve_matched_operations(
    matches: &[&Operation],
    role: WorkspaceRole,
    local_pilot: bool,
    source: MatchSource,
    input: &TurnInput<'_>,
) -> RouteDecision {
    if matches.len() == 1 {
        let op = matches[0];
        if !op.policy.allows(role) {
            return RouteDecision::Denied;
        }
        let Some(eligible) = eligible_operation(op, role, local_pilot) else {
            return RouteDecision::Unavailable {
                reason: UnavailableReason::OperationNotEligible {
                    operation_id: op.id.clone(),
                },
            };
        };
        let missing_fields = compute_missing_fields(&eligible, input.provided_fields, input.scope_choices);
        return RouteDecision::Direct {
            operation_id: eligible.id,
            metric_version: eligible.metric_version,
            source,
            missing_fields,
        };
    }

    let permitted: Vec<&Operation> = matches.iter().copied().filter(|op| op.policy.allows(role)).collect();
    if permitted.is_empty() {
        return RouteDecision::Denied;
    }
    let eligible_ids: Vec<String> = permitted
        .iter()
        .filter_map(|op| eligible_operation(op, role, local_pilot).map(|e| e.id))
        .collect();
    if eligible_ids.is_empty() {
        return RouteDecision::Unavailable {
            reason: UnavailableReason::NoEligibleOperations,
        };
    }
    RouteDecision::Ambiguous {
        candidates: eligible_ids,
    }
}

fn compute_missing_fields(op: &Operation, provided_fields: &[String], scope_choices: &[ScopeChoice]) -> Vec<String> {
    let has_scope = scope_choices.iter().any(|s| !s.id.trim().is_empty());
    op.parameters
        .iter()
        .filter(|param| param.required)
        .filter(|param| !provided_fields.iter().any(|f| f == &param.name))
        .filter(|param| !(has_scope && param.default.as_deref() == Some("@view")))
        .map(|param| param.name.clone())
        .collect()
}

fn parse_explicit_command<'a>(trimmed: &'a str, operations: &[Operation]) -> Option<&'a str> {
    if let Some(rest) = trimmed.strip_prefix('!') {
        return Some(rest.trim());
    }
    if trimmed.starts_with('/') {
        // Only treat as explicit command if it matches a slash command (single token)
        // or starts with `/` and has no spaces.
        if !trimmed.contains(char::is_whitespace) || operations.iter().any(|op| op.slash.eq_ignore_ascii_case(trimmed))
        {
            return Some(trimmed);
        }
    }
    None
}

fn normalize_phrase(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_space = true;
    for ch in text.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() || matches!(lower, '/' | '.' | '_') {
            out.push(lower);
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

fn exact_operation_match(op: &Operation, normalized: &str) -> bool {
    if normalized.is_empty() {
        return false;
    }
    normalize_phrase(&op.id) == normalized
        || normalize_phrase(&op.label) == normalized
        || normalize_phrase(&op.slash) == normalized
        || op.intent.iter().any(|phrase| normalize_phrase(phrase) == normalized)
}

fn contains_word_phrase(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    for (idx, _) in haystack.match_indices(needle) {
        let before_ok = idx == 0 || haystack.as_bytes()[idx - 1] == b' ';
        let end = idx + needle.len();
        let after_ok = end == haystack.len() || haystack.as_bytes()[end] == b' ';
        if before_ok && after_ok {
            return true;
        }
    }
    false
}

fn embedded_operation_match(op: &Operation, normalized: &str) -> bool {
    contains_word_phrase(normalized, &normalize_phrase(&op.id))
        || contains_word_phrase(normalized, &normalize_phrase(&op.label))
        || contains_word_phrase(normalized, &normalize_phrase(&op.slash))
        || op
            .intent
            .iter()
            .any(|phrase| contains_word_phrase(normalized, &normalize_phrase(phrase)))
}

fn ambiguous_token_match(op: &Operation, normalized: &str) -> bool {
    // Only single-word or two-word bare queries (without extra entity/period text)
    // should trigger bare-phrase ambiguity across eligible operations.
    if normalized.split_whitespace().count() > 2 {
        return false;
    }
    contains_word_phrase(&normalize_phrase(&op.label), normalized)
        || op
            .intent
            .iter()
            .any(|phrase| contains_word_phrase(&normalize_phrase(phrase), normalized))
}

fn contains_mutation_phrase(normalized: &str) -> bool {
    MUTATION_PHRASES
        .iter()
        .any(|phrase| contains_word_phrase(normalized, phrase))
}
