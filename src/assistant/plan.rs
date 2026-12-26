//! Narrow planning schema projection, pure local routing (F5.1), and bounded
//! `assistant_plan` gateway invocation (F5.2) for ordinary chat.
//!
//! Projects eligible F3 operations from the single TMP registry into a strict
//! planning schema, routes explicit/exact/ambiguous/multi-intent/attachment/
//! denied/unsupported turns without calling any AI provider, and enforces a
//! shared HTTP attempt + deadline budget with planner-only strict JSON parsing
//! when unresolved ordinary questions require one structured intent proposal.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::activity::{Fields, IntentDraft, eligible_operation};
use super::codemode_query::{
    AccountTypeFilter, CurrencyMode, Dataset, GroupDimension, Measure, OrderBy, QueryFilters, QueryPlan,
    TransactionTypeFilter,
};
use super::periods::{Calendar, MAX_DAYS, Period, Range};
use super::tmp::{Effect, Operation, OutputMode, Parameter, TokenKind, books_registry};
use crate::ai::{Ai, AiError, AiRequest, AiTask, AiTaskName, RequestBudget, parse_json_strict};
use crate::config::services::Assistant;
use crate::models::{AiCapability, WorkspaceRole};

pub const ASSISTANT_PLAN: AiTask = AiTask {
    name: AiTaskName::AssistantPlan,
    capability: AiCapability::Text,
};
pub const ASSISTANT_QUERY_PLAN: AiTask = AiTask {
    name: AiTaskName::AssistantQueryPlan,
    capability: AiCapability::Text,
};
pub const PLAN_MAX_HTTP_ATTEMPTS: u32 = 2;
pub const PLAN_DEADLINE: Duration = Duration::from_secs(10);
pub const PLAN_REASONING_DEADLINE: Duration = Duration::from_secs(20);
/// Shared by every model call of one turn, so Books answers before the framework's 30-second handler timeout.
pub const TURN_TIME_LIMIT: Duration = Duration::from_secs(25);
/// Holds the longest reply that each schema allows.
pub const PLAN_MAX_TOKENS: u32 = 1280;
pub const QUERY_PLAN_MAX_TOKENS: u32 = 256;
pub const PLAN_SCHEMA_NAME: &str = "assistant_plan";
pub const QUERY_PLAN_SCHEMA_NAME: &str = "assistant_query_plan";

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
            fields: op
                .parameters
                .iter()
                .filter(|p| p.kind != TokenKind::String)
                .map(PlannedField::from_parameter)
                .collect(),
        }
    }
}

/// An operation that a typed question may start. The chat can't draw an exceptions card yet.
fn answerable_operation(op: &Operation, role: WorkspaceRole, local_pilot: bool) -> Option<Operation> {
    eligible_operation(op, role, local_pilot).filter(|op| op.output_policy.mode != OutputMode::ExceptionsCard)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlanningCatalog {
    operations: Vec<PlannedOperation>,
}

impl PlanningCatalog {
    pub fn for_role(role: WorkspaceRole, local_pilot: bool) -> Self {
        Self::from_operations(books_registry().all(), role, local_pilot)
    }

    pub fn from_operations(operations: &[Operation], role: WorkspaceRole, local_pilot: bool) -> Self {
        let operations = operations
            .iter()
            .filter_map(|op| answerable_operation(op, role, local_pilot))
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
        self.json_schema_for_mode(scope_choices, true)
    }

    /// Narrow JSON Schema for `assistant_plan`, optionally omitting the inline
    /// `query_plan` union object for mandatory-reasoning models (which think
    /// significantly faster over two small flat schemas than one nested `anyOf`).
    pub fn json_schema_for_mode(&self, scope_choices: &[ScopeChoice], inline_query_plan: bool) -> Option<Value> {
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

        let mut source_enum = vec!["question"];
        for scope in scope_choices {
            if !scope.id.trim().is_empty() && !source_enum.contains(&scope.id.as_str()) {
                source_enum.push(&scope.id);
            }
        }

        let includes_codemode = inline_query_plan && self.operations.iter().any(|op| op.id == "codemode.query");
        let mut required = vec![json!("kind"), json!("operation"), json!("hints"), json!("unused")];
        let mut properties = serde_json::Map::from_iter([
            (
                "kind".to_string(),
                json!({
                    "type": "string",
                    "enum": ["propose", "clarify", "unsupported"]
                }),
            ),
            (
                "operation".to_string(),
                json!({
                    "type": ["string", "null"],
                    "enum": operation_enum
                }),
            ),
            (
                "hints".to_string(),
                json!({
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
                }),
            ),
            (
                "unused".to_string(),
                json!({
                    "type": "array",
                    "maxItems": 5,
                    "items": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": 200
                    }
                }),
            ),
        ]);
        if includes_codemode {
            required.push(json!("query_plan"));
            properties.insert(
                "query_plan".to_string(),
                json!({
                    "anyOf": [
                        model_query_plan_schema(),
                        { "type": "null" }
                    ]
                }),
            );
        }

        Some(json!({
            "type": "object",
            "additionalProperties": false,
            "required": required,
            "properties": properties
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

impl UnavailableReason {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoEligibleOperations | Self::OperationNotEligible { .. } => "not_released",
            Self::UnknownOperation | Self::EmptyQuestion => "not_understood",
            Self::UnsupportedMutation => "not_supported",
        }
    }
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
    /// Words of the question that no field of the operation covers.
    pub unused: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_plan: Option<ModelQueryPlan>,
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
    /// The model answers that a query plan can't hold what the question asks.
    Unsupported,
    Provider(AiError),
}

impl PlanCallError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Disabled => "planning_off",
            Self::NoEligibleOperations => "not_released",
            Self::Unsupported => "not_supported",
            Self::Provider(error) => error.class(),
        }
    }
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
    build_plan_request_for_mode(question, catalog, scope_choices, true)
}

fn build_plan_request_for_mode(
    question: &str,
    catalog: &PlanningCatalog,
    scope_choices: &[ScopeChoice],
    inline_query_plan: bool,
) -> Option<AiRequest> {
    let trimmed = question.trim();
    if trimmed.is_empty() || catalog.is_empty() {
        return None;
    }
    let schema = catalog.json_schema_for_mode(scope_choices, inline_query_plan)?;
    let payload = json!({
        "question": trimmed,
        "allowed_operations": catalog.operations(),
        "scope_choices": scope_choices,
    });
    let includes_codemode = inline_query_plan && catalog.operations().iter().any(|op| op.id == "codemode.query");
    let mut system = String::from(concat!(
        "You are Books' narrow intent planner. For one clear operation return kind \"propose\" ",
        "and its exact id from allowed_operations in operation. Omit hints for missing fields, ",
        "even required ones: Books asks for them later. Do not supply defaults. ",
        "Prefer official Books operations (reports.profit_and_loss, ledger.account_activity, ",
        "ledger.largest_expense, ledger.largest_journal, analysis.compare, analysis.breakdown) ",
        "whenever they answer the question; choose codemode.query only for ad-hoc ",
        "posted-ledger groupings or measures not covered by an official operation. ",
        "If the operation itself is ambiguous use kind \"clarify\"; if unsupported use \"unsupported\". ",
        "In either case set operation to null and hints to []. ",
        "Never invent IDs, totals, dates, links, permissions, or approvals. ",
        "Use each selected operation field at most once. Set source to \"question\" with text copied ",
        "literally from the question (just the value, not the surrounding instructions), ",
        "or to an id from scope_choices. ",
        "Never silently drop a filter or a request: copy literally in unused each part of the question that ",
        "limits or changes the answer and that no field of the chosen operation can hold, such as a branch, ",
        "supplier, person, amount limit, memo text or second request. Set unused to [] when nothing is left over. ",
        "Copy a status the user wants left out with its negation in unused, such as \"without drafts\". ",
        "A period goes in hints when the chosen operation has a period field; a period that does not fit there ",
        "(no period field, or a second period) is copied in unused. ",
        "The measure, grouping and filters of codemode.query are planned separately, so do not list those in unused. ",
        "If any part of the question asks to add, change, approve or delete something, use \"unsupported\" and ",
        "copy that part in unused. ",
    ));
    if includes_codemode {
        system.push_str(concat!(
            "When operation is \"codemode.query\", populate query_plan with the typed posted_ledger_lines plan ",
            "(never write SQL; never silently drop a filter — if the question asks for a filter query_plan ",
            "cannot represent such as a specific account, dimension, location, counterparty, memo text, ",
            "draft/unposted entries, or amount threshold, set query_plan.kind to \"unsupported\"; pass any ",
            "date range or period in hints with field \"period\" and never mark query_plan unsupported for a ",
            "date or period; default currency_mode to \"functional\" unless the question asks for original ",
            "transaction currencies, and when currency_mode is \"original\", group_by MUST include \"currency\"; ",
            "use measure \"net_income\" for profit: income minus expenses, so a loss is negative; ",
            "use measure \"balance_change\" for totals of what was earned, spent, owned or owed: an increase is positive, ",
            "so account_types MUST hold only types of one kind (such as revenue and other_income, or the expense types) or group_by MUST include account or account_type; ",
            "use measure \"net_activity\" (debit minus credit), \"total_debit\" or \"total_credit\" only when the question asks for debits and credits; ",
            "set exclude_reversals to true only when the question asks to leave out reversed entries, and to false otherwise; ",
            "otherwise default order_by to \"measure_desc\", limit to 50, account_types to [], transaction_types to []). ",
            "For all other operations, clarify, or unsupported, set query_plan to null. ",
        ));
    }
    system.push_str("Reply with a single JSON object matching the schema and nothing else.");
    Some(
        AiRequest::new(system)
            .text(payload.to_string())
            .schema(PLAN_SCHEMA_NAME, schema)
            .max_tokens(PLAN_MAX_TOKENS)
            .timeout(PLAN_DEADLINE),
    )
}

/// Runs one logical `assistant_plan` call through the existing AI gateway with
/// the default 2-HTTP-attempt cap, model-class-aware wall-clock deadline (10s for
/// fast models, 20s when the chain includes a reasoning model), strict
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
    let reasoning = Ai::for_workspace(workspace_id, user_id)
        .has_reasoning_candidate(ASSISTANT_PLAN)
        .await?;
    let deadline = if reasoning {
        PLAN_REASONING_DEADLINE
    } else {
        PLAN_DEADLINE
    };
    let budget = RequestBudget::new(PLAN_MAX_HTTP_ATTEMPTS, deadline);
    plan_catalog_with_budget_and_options(
        workspace_id,
        user_id,
        &catalog,
        question,
        scope_choices,
        &budget,
        deadline,
        !reasoning,
    )
    .await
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
    plan_catalog_with_budget_and_options(
        workspace_id,
        user_id,
        catalog,
        question,
        scope_choices,
        budget,
        PLAN_DEADLINE,
        true,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn plan_catalog_with_budget_and_options(
    workspace_id: Uuid,
    user_id: Option<i64>,
    catalog: &PlanningCatalog,
    question: &str,
    scope_choices: &[ScopeChoice],
    budget: &RequestBudget,
    timeout: Duration,
    inline_query_plan: bool,
) -> laravel::Result<Result<PlanCallOutcome, PlanCallError>> {
    if !planning_enabled() {
        return Ok(Err(PlanCallError::Disabled));
    }
    let Some(request) = build_plan_request_for_mode(question, catalog, scope_choices, inline_query_plan) else {
        return Ok(Err(PlanCallError::NoEligibleOperations));
    };
    let request = request.timeout(timeout);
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScopeBinding {
    pub id: String,
    pub label: String,
    /// Server-verified field values (e.g., from `@view` or `last_resolve`), never supplied by the model.
    pub fields: Fields,
    /// Optional server-verified record version bound to the scope's entity for stale-view detection.
    pub record_version: Option<String>,
}

impl ScopeBinding {
    pub fn new(id: impl Into<String>, label: impl Into<String>, fields: Fields) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            fields,
            record_version: None,
        }
    }

    pub fn with_record_version(mut self, version: Option<String>) -> Self {
        self.record_version = version;
        self
    }

    pub fn choice(&self) -> ScopeChoice {
        ScopeChoice::new(self.id.clone(), self.label.clone())
    }

    fn supplies_filter(&self, field: &str) -> bool {
        self.id == "last_scope" && matches!(field, "status" | "include_children")
    }

    pub(crate) fn bind_record(&self, draft: &mut IntentDraft, field: &str) {
        draft.record_version.clone_from(&self.record_version);
        let filter = match field {
            "account" => "status",
            "category" => "include_children",
            _ => return,
        };
        if self.supplies_filter(filter)
            && let Some(value) = self.fields.get(filter)
        {
            draft.fields.entry(filter.into()).or_insert_with(|| value.clone());
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValidatedPlan {
    Draft(IntentDraft),
    Clarify,
    Unsupported,
    /// Words of the question that Books can't apply. A reading without them would be wider than asked.
    NotCovered(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanValidationError {
    MalformedOutput,
    MissingOperation,
    UnexpectedOperation,
    UnexpectedHints,
    OperationNotAllowed(String),
    UnknownField(String),
    DuplicateField(String),
    InvalidSource(String),
    InventedQuestionText { field: String, text: String },
    ModelSuppliedId { field: String },
    ScopeFieldUnavailable { field: String, scope: String },
    InvalidFieldValue { field: String },
}

/// Strictly parses a raw planner response and validates it into either the shared
/// F4 `IntentDraft` or a `Clarify` / `Unsupported` / `NotCovered` stop. Prose, Markdown fences,
/// multiple JSON objects, and malformed payloads always fail closed.
pub fn validate_raw_plan_json(
    raw: &str,
    question: &str,
    catalog: &PlanningCatalog,
    scopes: &[ScopeBinding],
    calendar: Calendar,
) -> Result<ValidatedPlan, PlanValidationError> {
    let plan = parse_json_strict::<ModelPlan>(raw).ok_or(PlanValidationError::MalformedOutput)?;
    validate_model_plan(&plan, question, catalog, scopes, calendar)
}

/// Validates one parsed `ModelPlan` against the eligible `PlanningCatalog`, the
/// literal user question, server-issued `ScopeBinding`s, and the workspace `Calendar`,
/// producing the exact same `IntentDraft` used by F4 guided actions.
pub fn validate_model_plan(
    plan: &ModelPlan,
    question: &str,
    catalog: &PlanningCatalog,
    scopes: &[ScopeBinding],
    calendar: Calendar,
) -> Result<ValidatedPlan, PlanValidationError> {
    if let Some(invented) = plan.unused.iter().find(|words| !contains_literal_span(question, words)) {
        return Err(PlanValidationError::InventedQuestionText {
            field: "unused".to_string(),
            text: invented.clone(),
        });
    }
    let mut not_covered = plan.unused.clone();

    if plan.kind != PlanKind::Propose {
        if plan.operation.is_some() {
            return Err(PlanValidationError::UnexpectedOperation);
        }
        if !plan.hints.is_empty() || plan.query_plan.is_some() {
            return Err(PlanValidationError::UnexpectedHints);
        }
        return Ok(if !not_covered.is_empty() {
            ValidatedPlan::NotCovered(not_covered)
        } else if plan.kind == PlanKind::Clarify {
            ValidatedPlan::Clarify
        } else {
            ValidatedPlan::Unsupported
        });
    }

    let Some(op_id) = plan.operation.as_deref() else {
        return Err(PlanValidationError::MissingOperation);
    };
    let Some(op) = catalog.operations().iter().find(|op| op.id == op_id) else {
        return Err(PlanValidationError::OperationNotAllowed(op_id.to_string()));
    };

    let mut seen_fields: BTreeSet<&str> = BTreeSet::new();
    let mut fields = Fields::new();
    let mut record_scope = None;

    for hint in &plan.hints {
        let Some(param) = op.fields.iter().find(|f| f.name == hint.field) else {
            if hint.field == "period" && hint.source == "question" && contains_literal_span(question, &hint.text) {
                not_covered.push(hint.text.trim().to_string());
                continue;
            }
            return Err(PlanValidationError::UnknownField(hint.field.clone()));
        };
        if !seen_fields.insert(&hint.field) {
            return Err(PlanValidationError::DuplicateField(hint.field.clone()));
        }

        if hint.source == "question" {
            let text = hint.text.trim();
            if text.is_empty() || !contains_literal_span(question, text) {
                return Err(PlanValidationError::InventedQuestionText {
                    field: hint.field.clone(),
                    text: hint.text.clone(),
                });
            }
            if Uuid::parse_str(text).is_ok() {
                return Err(PlanValidationError::ModelSuppliedId {
                    field: hint.field.clone(),
                });
            }
            let left_out =
                matches!(param.kind, TokenKind::Enum | TokenKind::Boolean) && follows_negation(question, text);
            match convert_question_hint(param, text, calendar)?.filter(|_| !left_out) {
                Some(value) => {
                    fields.insert(param.name.clone(), value);
                }
                // Books asks for a missing required period; any other filter would fall back to its default.
                None if param.kind == TokenKind::Period && param.required => {}
                None => not_covered.push(text.to_string()),
            }
        } else {
            let Some(scope) = scopes.iter().find(|s| s.id == hint.source) else {
                return Err(PlanValidationError::InvalidSource(hint.source.clone()));
            };
            if !param.accepts_scope && !scope.supplies_filter(&param.name) {
                return Err(PlanValidationError::ScopeFieldUnavailable {
                    field: hint.field.clone(),
                    scope: hint.source.clone(),
                });
            }
            let Some(value) = scope.fields.get(&param.name).filter(|v| !v.is_null()) else {
                return Err(PlanValidationError::ScopeFieldUnavailable {
                    field: hint.field.clone(),
                    scope: hint.source.clone(),
                });
            };
            if matches!(param.kind, TokenKind::Account | TokenKind::Category) {
                record_scope = Some((scope, &param.name));
            }
            fields.insert(param.name.clone(), value.clone());
        }
    }

    if !not_covered.is_empty() {
        return Ok(ValidatedPlan::NotCovered(not_covered));
    }

    if op.id == "codemode.query" {
        if let Some(model_query_plan) = &plan.query_plan {
            match model_query_plan.clone().into_validated_query_plan() {
                Ok(Some(query_plan)) => {
                    let value =
                        serde_json::to_value(query_plan).map_err(|_| PlanValidationError::InvalidFieldValue {
                            field: "plan".to_string(),
                        })?;
                    fields.insert("plan".to_string(), value);
                }
                Ok(None) => return Ok(ValidatedPlan::Unsupported),
                Err(_) => {
                    return Err(PlanValidationError::InvalidFieldValue {
                        field: "plan".to_string(),
                    });
                }
            }
        }
    } else if plan.query_plan.is_some() {
        return Err(PlanValidationError::UnexpectedHints);
    }

    let mut draft = IntentDraft::new(op.id.clone(), op.metric_version, fields);
    if let Some((scope, field)) = record_scope {
        scope.bind_record(&mut draft, field);
    }
    Ok(ValidatedPlan::Draft(draft))
}

/// Returns `None` when Books can't read the words as a value of this field.
fn convert_question_hint(
    param: &PlannedField,
    text: &str,
    calendar: Calendar,
) -> Result<Option<Value>, PlanValidationError> {
    match param.kind {
        TokenKind::Account | TokenKind::Category => Ok(Some(Value::String(text.to_string()))),
        TokenKind::Period => parse_period_hint(text, calendar)
            .map(serde_json::to_value)
            .transpose()
            .map_err(|_| PlanValidationError::InvalidFieldValue {
                field: param.name.clone(),
            }),
        TokenKind::Enum => {
            let word = collapse_whitespace_lower(text);
            let canonical = param
                .values
                .iter()
                .find(|allowed| **allowed == word || word.strip_suffix('s') == Some(allowed.as_str()));
            Ok(canonical.cloned().map(Value::String))
        }
        TokenKind::Boolean => {
            let normalized = collapse_whitespace_lower(text).replace("subcategories", "children");
            Ok(match normalized.as_str() {
                "true" | "yes" | "with children" | "include children" | "including children" => Some(Value::Bool(true)),
                "false" | "no" | "without children" | "exclude children" | "excluding children" => {
                    Some(Value::Bool(false))
                }
                _ => None,
            })
        }
        _ => Err(PlanValidationError::InvalidFieldValue {
            field: param.name.clone(),
        }),
    }
}

fn collapse_whitespace_lower(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_space = true;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            prev_space = false;
        }
    }
    out.trim().to_string()
}

fn contains_literal_span(question: &str, hint_text: &str) -> bool {
    let haystack = collapse_whitespace_lower(question);
    let needle = collapse_whitespace_lower(hint_text);
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    let needle_first_alnum = needle.chars().next().is_some_and(char::is_alphanumeric);
    let needle_last_alnum = needle.chars().last().is_some_and(char::is_alphanumeric);

    for (start, _) in haystack.match_indices(&needle) {
        let end = start + needle.len();
        let left_ok = !needle_first_alnum
            || haystack[..start]
                .chars()
                .next_back()
                .is_none_or(|ch| !ch.is_alphanumeric());
        let right_ok = !needle_last_alnum || haystack[end..].chars().next().is_none_or(|ch| !ch.is_alphanumeric());
        if left_ok && right_ok {
            return true;
        }
    }
    false
}

fn follows_negation(question: &str, words: &str) -> bool {
    let question = collapse_whitespace_lower(question);
    question
        .match_indices(&collapse_whitespace_lower(words))
        .filter_map(|(start, _)| question[..start].split_whitespace().next_back())
        .any(|before| {
            matches!(
                before.trim_matches(|ch: char| !ch.is_alphanumeric()),
                "no" | "not" | "without" | "excluding" | "exclude" | "except"
            )
        })
}

/// Deterministically parses natural-language or ISO period hints into a `Period`
/// validated against the workspace `Calendar`. Books computes all actual dates.
pub fn parse_period_hint(text: &str, calendar: Calendar) -> Option<Period> {
    let cleaned = collapse_whitespace_lower(text);
    let trimmed = cleaned.trim_matches(|ch: char| matches!(ch, '?' | '!' | '.' | ','));
    if trimmed.is_empty() {
        return None;
    }

    let period = match trimmed {
        "this month" | "current month" | "mtd" | "month to date" => Period::ThisMonth {},
        "last month" | "previous month" => {
            let (year, month) = if calendar.today.month() == 1 {
                (calendar.today.year().checked_sub(1)?, 12)
            } else {
                (calendar.today.year(), calendar.today.month() - 1)
            };
            Period::Month { year, month }
        }
        "this quarter" | "current quarter" | "qtd" | "quarter to date" => Period::ThisQuarter {},
        "last quarter" | "previous quarter" => {
            let current_q = (calendar.today.month() - calendar.fiscal_start).rem_euclid(12) / 3 + 1;
            let (year, quarter) = if current_q == 1 {
                (calendar.fiscal_year().checked_sub(1)?, 4)
            } else {
                (calendar.fiscal_year(), current_q - 1)
            };
            Period::Quarter { year, quarter }
        }
        "this year" | "current year" | "ytd" | "year to date" => Period::Ranges {
            ranges: vec![Range {
                from: calendar.today.first_of_year(),
                to: calendar.today,
            }],
        },
        "last year" | "previous year" => calendar_year(calendar.today.year().checked_sub(1)?)?,
        "today" => Period::Date { date: calendar.today },
        "yesterday" => Period::Date {
            date: calendar.today.yesterday().ok()?,
        },
        _ => parse_structured_period(trimmed, calendar)?,
    };

    period.resolve(calendar).is_some().then_some(period)
}

fn parse_structured_period(trimmed: &str, calendar: Calendar) -> Option<Period> {
    // ISO single date: YYYY-MM-DD
    if let Ok(date) = trimmed.parse::<Date>() {
        return Some(Period::Date { date });
    }

    // ISO date range: "YYYY-MM-DD to YYYY-MM-DD", "YYYY-MM-DD..YYYY-MM-DD", "YYYY-MM-DD - YYYY-MM-DD"
    for sep in [" to ", "..", " - "] {
        if let Some((left, right)) = trimmed.split_once(sep)
            && let (Ok(from), Ok(to)) = (left.trim().parse::<Date>(), right.trim().parse::<Date>())
        {
            return Some(Period::Ranges {
                ranges: vec![Range { from, to }],
            });
        }
    }

    // "last 30 days" ends today, like the app's date filter.
    if let Some(days) = trimmed
        .strip_prefix("last ")
        .and_then(|rest| rest.strip_suffix(" days"))
        .and_then(|days| days.parse::<i32>().ok())
        .filter(|days| (1..=MAX_DAYS).contains(days))
    {
        return Some(Period::Ranges {
            ranges: vec![Range {
                from: calendar.today.checked_sub((days - 1).days()).ok()?,
                to: calendar.today,
            }],
        });
    }

    // Calendar year: YYYY
    if let Some(year) = parse_year_token(trimmed) {
        return calendar_year(year);
    }

    // ISO month: YYYY-MM
    if let Some((y, m)) = trimmed.split_once('-')
        && y.len() == 4
        && m.len() == 2
        && let (Ok(year), Ok(month)) = (y.parse::<i16>(), m.parse::<i8>())
        && (1..=12).contains(&month)
    {
        return Some(Period::Month { year, month });
    }

    // Quarter forms: "q1", "q1 2026", "2026 q1", "q1-2026", "2026-q1"
    if let Some(quarter) = parse_quarter_token(trimmed) {
        return latest_started(calendar, calendar.fiscal_year(), |year| Period::Quarter {
            year,
            quarter,
        });
    }
    let parts: Vec<&str> = trimmed
        .split(|ch: char| ch.is_whitespace() || ch == '-')
        .filter(|part| !part.is_empty())
        .collect();
    if parts.len() == 2 {
        if let (Some(quarter), Some(year)) = (parse_quarter_token(parts[0]), parse_year_token(parts[1])) {
            return Some(Period::Quarter { year, quarter });
        }
        if let (Some(year), Some(quarter)) = (parse_year_token(parts[0]), parse_quarter_token(parts[1])) {
            return Some(Period::Quarter { year, quarter });
        }
        if let (Some(month), Some(year)) = (parse_month_name(parts[0]), parse_year_token(parts[1])) {
            return Some(Period::Month { year, month });
        }
        if let (Some(year), Some(month)) = (parse_year_token(parts[0]), parse_month_name(parts[1])) {
            return Some(Period::Month { year, month });
        }
    }

    // Month name alone: "dec", "december"
    if let Some(month) = parse_month_name(trimmed) {
        return latest_started(calendar, calendar.today.year(), |year| Period::Month { year, month });
    }

    None
}

/// A month or quarter without a year means this year's, or last year's when this year's has not started.
fn latest_started(calendar: Calendar, year: i16, period: impl Fn(i16) -> Period) -> Option<Period> {
    let this_year = period(year);
    let starts = this_year.resolve(calendar)?.first()?.from;
    if starts > calendar.today {
        return Some(period(year.checked_sub(1)?));
    }
    Some(this_year)
}

fn calendar_year(year: i16) -> Option<Period> {
    let from = Date::new(year, 1, 1).ok()?;
    Some(Period::Ranges {
        ranges: vec![Range {
            from,
            to: from.last_of_year(),
        }],
    })
}

fn parse_quarter_token(token: &str) -> Option<i8> {
    match token {
        "q1" => Some(1),
        "q2" => Some(2),
        "q3" => Some(3),
        "q4" => Some(4),
        _ => None,
    }
}

fn parse_year_token(token: &str) -> Option<i16> {
    (token.len() == 4)
        .then(|| token.parse::<i16>().ok())
        .flatten()
        .filter(|year| (1000..=9999).contains(year))
}

fn parse_month_name(token: &str) -> Option<i8> {
    match token.trim_end_matches('.') {
        "jan" | "january" => Some(1),
        "feb" | "february" => Some(2),
        "mar" | "march" => Some(3),
        "apr" | "april" => Some(4),
        "may" => Some(5),
        "jun" | "june" => Some(6),
        "jul" | "july" => Some(7),
        "aug" | "august" => Some(8),
        "sep" | "sept" | "september" => Some(9),
        "oct" | "october" => Some(10),
        "nov" | "november" => Some(11),
        "dec" | "december" => Some(12),
        _ => None,
    }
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

    // 2. Reject known mutations before planning.
    if contains_mutation_phrase(&normalized) {
        return RouteDecision::Unavailable {
            reason: UnavailableReason::UnsupportedMutation,
        };
    }

    // 3. Detect embedded operation phrases for multi-intent, denied, or excluded ops.
    let separate_amount = separate_amount_clause(operations, &normalized);
    let embedded_matches: Vec<&Operation> = operations
        .iter()
        .filter(|op| {
            embedded_operation_match(op, &normalized)
                || (separate_amount && op.intent.iter().any(|phrase| phrase == "how much in"))
        })
        .collect();

    // Don't silently discard a disabled write when selecting the reads in a mixed request.
    if embedded_matches.iter().any(|op| op.effect != Effect::ReadOnly) {
        return RouteDecision::Unavailable {
            reason: UnavailableReason::UnsupportedMutation,
        };
    }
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
            .filter_map(|op| answerable_operation(op, role, local_pilot).map(|e| e.id))
            .collect();
        if eligible_ids.is_empty() {
            return RouteDecision::Unavailable {
                reason: UnavailableReason::NoEligibleOperations,
            };
        }
        return RouteDecision::MultiIntent {
            candidates: eligible_ids,
        };
    }

    if let [only] = embedded_matches.as_slice() {
        if !only.policy.allows(role) {
            return RouteDecision::Denied;
        }
        if answerable_operation(only, role, local_pilot).is_none() {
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
        .filter_map(|op| answerable_operation(op, role, local_pilot))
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
        let Some(eligible) = answerable_operation(op, role, local_pilot) else {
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
        .filter_map(|op| answerable_operation(op, role, local_pilot).map(|e| e.id))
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
    out.trim().trim_end_matches('.').to_string()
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
    matches_word_phrase(haystack, needle, |_| true)
}

fn matches_word_phrase(haystack: &str, needle: &str, accept_prefix: impl Fn(&str) -> bool) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    for (idx, _) in haystack.match_indices(needle) {
        let before_ok = idx == 0 || haystack.as_bytes()[idx - 1] == b' ';
        let end = idx + needle.len();
        // A sentence-ending period is a boundary; a dot inside an operation ID isn't.
        let rest = haystack[end..].trim_start_matches('.');
        let after_ok = rest.is_empty() || rest.starts_with(' ');
        if before_ok && after_ok && accept_prefix(&haystack[..idx]) {
            return true;
        }
    }
    false
}

/// The phrases that ask for this operation inside a longer sentence. "Cash in Bank" there names the record.
fn specific_phrases(op: &Operation) -> impl Iterator<Item = String> + '_ {
    [&op.label, &op.id, &op.slash]
        .into_iter()
        .chain(&op.intent)
        .filter(|phrase| !matches!(phrase.as_str(), "how much in" | "cash in bank"))
        .map(|phrase| normalize_phrase(phrase))
        .filter(|phrase| !phrase.is_empty())
}

fn embedded_operation_match(op: &Operation, normalized: &str) -> bool {
    specific_phrases(op).any(|phrase| {
        if op.effect == Effect::ReadOnly || phrase == op.id || phrase == op.slash {
            return contains_word_phrase(normalized, &phrase);
        }
        matches_word_phrase(normalized, &phrase, is_write_request)
    })
}

fn is_write_request(prefix: &str) -> bool {
    // "Before I approve this proposal" / "before I can approve this proposal" describes
    // the user's own action, not a command.
    let mut words = prefix.split_ascii_whitespace().rev().peekable();
    if matches!(
        words.peek(),
        Some(&("can" | "could" | "should" | "would" | "will" | "may" | "might"))
    ) {
        words.next();
    }
    !matches!(
        (words.next(), words.next()),
        (Some("i" | "we"), Some("before" | "after" | "when" | "if" | "once"))
    )
}

fn separate_amount_clause(operations: &[Operation], normalized: &str) -> bool {
    if !contains_word_phrase(normalized, "how much in") {
        return false;
    }
    let phrases: Vec<_> = operations
        .iter()
        .filter(|op| op.effect == Effect::ReadOnly)
        .flat_map(specific_phrases)
        .collect();
    let amount_only = |clause: &str| {
        contains_word_phrase(clause, "how much in")
            && !phrases.iter().any(|phrase| contains_word_phrase(clause, phrase))
    };
    // Split at request boundaries, not at conjunctions inside record names.
    let mut start = 0;
    for (index, _) in normalized.match_indices(' ') {
        let Some((join, right)) = normalized[index + 1..].split_once(' ') else {
            break;
        };
        if !matches!(join, "and" | "plus" | "then" | "also" | "or") {
            continue;
        }
        let starter = right.split_ascii_whitespace().next().unwrap_or_default();
        if matches!(
            starter,
            "can" | "could" | "would" | "please" | "show" | "tell" | "give" | "what" | "how"
        ) || phrases.iter().any(|phrase| {
            right
                .strip_prefix(phrase)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
        }) {
            if amount_only(&normalized[start..index]) {
                return true;
            }
            start = normalized.len() - right.len();
        }
    }
    start > 0 && amount_only(&normalized[start..])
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelQueryPlanKind {
    Plan,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelQueryPlan {
    pub kind: ModelQueryPlanKind,
    pub measure: Measure,
    pub group_by: Vec<GroupDimension>,
    pub currency_mode: CurrencyMode,
    pub exclude_reversals: bool,
    pub order_by: OrderBy,
    pub limit: u16,
    pub account_types: Vec<AccountTypeFilter>,
    pub transaction_types: Vec<TransactionTypeFilter>,
}

impl ModelQueryPlan {
    pub fn into_validated_query_plan(self) -> laravel::Result<Option<QueryPlan>> {
        if self.kind == ModelQueryPlanKind::Unsupported {
            return Ok(None);
        }
        let plan = QueryPlan {
            dataset: Dataset::PostedLedgerLines,
            measure: self.measure,
            group_by: self.group_by,
            filters: QueryFilters {
                account_types: self.account_types,
                transaction_types: self.transaction_types,
                exclude_reversals: self.exclude_reversals,
                ..QueryFilters::default()
            },
            currency_mode: self.currency_mode,
            order_by: self.order_by,
            limit: self.limit,
        };
        plan.validate()?;
        Ok(Some(plan))
    }
}

fn model_query_plan_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": [
            "kind",
            "measure",
            "group_by",
            "currency_mode",
            "exclude_reversals",
            "order_by",
            "limit",
            "account_types",
            "transaction_types"
        ],
        "properties": {
            "kind": {
                "type": "string",
                "enum": ["plan", "unsupported"]
            },
            "measure": {
                "type": "string",
                "enum": [
                    "net_income",
                    "balance_change",
                    "net_activity",
                    "total_debit",
                    "total_credit",
                    "line_count",
                    "journal_count"
                ]
            },
            "group_by": {
                "type": "array",
                "maxItems": 2,
                "items": {
                    "type": "string",
                    "enum": ["account", "account_type", "dimension", "location", "month", "transaction_type", "currency"]
                }
            },
            "currency_mode": {
                "type": "string",
                "enum": ["functional", "original"]
            },
            "exclude_reversals": {
                "type": "boolean"
            },
            "order_by": {
                "type": "string",
                "enum": ["measure_desc", "measure_asc", "group_asc", "group_desc"]
            },
            "limit": {
                "type": "integer",
                "minimum": 1,
                "maximum": 200
            },
            "account_types": {
                "type": "array",
                "maxItems": 8,
                "items": {
                    "type": "string",
                    "enum": [
                        "asset",
                        "liability",
                        "equity",
                        "revenue",
                        "expense",
                        "cost_of_revenue",
                        "other_income",
                        "other_expense"
                    ]
                }
            },
            "transaction_types": {
                "type": "array",
                "maxItems": 4,
                "items": {
                    "type": "string",
                    "enum": ["pay_in", "pay_out", "transfer", "journal"]
                }
            }
        }
    })
}

pub fn build_codemode_query_plan_request(question: &str) -> Option<AiRequest> {
    let trimmed = question.trim();
    if trimmed.is_empty() {
        return None;
    }
    let schema = model_query_plan_schema();
    let system = concat!(
        "You translate a read-only accounting exploration question into a typed Books posted_ledger_lines query plan. ",
        "Never write SQL, never invent IDs or totals, and NEVER silently drop a filter requested by the user. ",
        "If the question asks for a filter or scope this schema cannot represent (such as a specific account, ",
        "dimension, location, counterparty, memo text, draft/unposted entries, or amount threshold), return ",
        "kind \"unsupported\" instead of omitting the filter. Otherwise return kind \"plan\". ",
        "Date ranges and periods (e.g. December 2026, Q4 2026) are handled separately by Books; ",
        "never return \"unsupported\" because of a date or period. ",
        "Use transaction_types when the question restricts to pay_in, pay_out, transfer, or journal entries, ",
        "and account_types when restricting by account type. ",
        "Use currency_mode \"functional\" unless the question asks for original transaction currencies; ",
        "when currency_mode is \"original\", group_by MUST include \"currency\". ",
        "Use measure \"net_income\" for profit: income minus expenses, so a loss is negative. ",
        "Use measure \"balance_change\" for totals of what was earned, spent, owned or owed: an increase is positive, ",
        "so account_types MUST hold only types of one kind (such as revenue and other_income, or the expense types) or group_by MUST include account or account_type. ",
        "Use measure \"net_activity\" (debit minus credit), \"total_debit\" or \"total_credit\" only when the question asks for debits and credits. ",
        "Set exclude_reversals to true only when the question asks to leave out reversed entries, and to false otherwise. ",
        "Otherwise default order_by to \"measure_desc\", limit to 50, account_types to [], and transaction_types to []. ",
        "Reply with a single JSON object matching the schema and nothing else."
    );
    Some(
        AiRequest::new(system)
            .text(json!({ "question": trimmed }).to_string())
            .schema(QUERY_PLAN_SCHEMA_NAME, schema)
            .max_tokens(QUERY_PLAN_MAX_TOKENS)
            .timeout(PLAN_DEADLINE),
    )
}

/// Runs one narrow structured-output call to synthesize a typed `QueryPlan` for
/// `codemode.query`, then validates it with `QueryPlan::validate()`. It gets at most the time
/// left until `turn_deadline`.
pub async fn plan_codemode_query(
    workspace_id: Uuid,
    user_id: Option<i64>,
    question: &str,
    turn_deadline: Instant,
) -> laravel::Result<Result<QueryPlan, PlanCallError>> {
    if !planning_enabled() {
        return Ok(Err(PlanCallError::Disabled));
    }
    let Some(request) = build_codemode_query_plan_request(question) else {
        return Ok(Err(PlanCallError::NoEligibleOperations));
    };
    let ai = Ai::for_workspace(workspace_id, user_id);
    let deadline = if ai.has_reasoning_candidate(ASSISTANT_QUERY_PLAN).await? {
        PLAN_REASONING_DEADLINE
    } else {
        PLAN_DEADLINE
    };
    let deadline = deadline.min(turn_deadline.saturating_duration_since(Instant::now()));
    let request = request.timeout(deadline);
    let budget = RequestBudget::new(PLAN_MAX_HTTP_ATTEMPTS, deadline);
    let result = ai
        .json_strict_bounded::<ModelQueryPlan>(ASSISTANT_QUERY_PLAN, &request, &budget)
        .await?;
    Ok(match result {
        Ok(call) => match call.value.into_validated_query_plan() {
            Ok(Some(plan)) => Ok(plan),
            Ok(None) => Err(PlanCallError::Unsupported),
            Err(_) => Err(PlanCallError::Provider(AiError::SchemaInvalid)),
        },
        Err(err) => Err(PlanCallError::Provider(err)),
    })
}

#[cfg(test)]
mod codemode_plan_tests {
    use super::*;

    #[test]
    fn planning_catalog_omits_string_plan_field_from_codemode_query() {
        let catalog = PlanningCatalog::for_role(WorkspaceRole::Owner, true);
        let op = catalog
            .operations()
            .iter()
            .find(|op| op.id == "codemode.query")
            .expect("codemode.query should be in local pilot catalog");
        assert!(op.fields.iter().any(|f| f.name == "period"));
        assert!(
            op.fields.iter().all(|f| f.name != "plan"),
            "plan string field must be synthesized by plan_codemode_query, not literal question hints"
        );
    }

    #[test]
    fn model_query_plan_validates_filters_and_fails_closed_on_unsupported_or_invalid() {
        let ok = ModelQueryPlan {
            kind: ModelQueryPlanKind::Plan,
            measure: Measure::TotalDebit,
            group_by: vec![GroupDimension::AccountType],
            currency_mode: CurrencyMode::Functional,
            exclude_reversals: true,
            order_by: OrderBy::MeasureDesc,
            limit: 50,
            account_types: vec![],
            transaction_types: vec![TransactionTypeFilter::PayOut],
        }
        .into_validated_query_plan()
        .expect("valid plan")
        .expect("supported plan");
        assert_eq!(ok.filters.transaction_types, vec![TransactionTypeFilter::PayOut]);

        let unsupported = ModelQueryPlan {
            kind: ModelQueryPlanKind::Unsupported,
            measure: Measure::TotalDebit,
            group_by: vec![GroupDimension::AccountType],
            currency_mode: CurrencyMode::Functional,
            exclude_reversals: true,
            order_by: OrderBy::MeasureDesc,
            limit: 50,
            account_types: vec![],
            transaction_types: vec![],
        }
        .into_validated_query_plan()
        .expect("unsupported is not a schema error");
        assert!(unsupported.is_none());

        let bad = ModelQueryPlan {
            kind: ModelQueryPlanKind::Plan,
            measure: Measure::NetActivity,
            group_by: vec![GroupDimension::AccountType],
            currency_mode: CurrencyMode::Original,
            exclude_reversals: true,
            order_by: OrderBy::MeasureDesc,
            limit: 50,
            account_types: vec![],
            transaction_types: vec![],
        }
        .into_validated_query_plan();
        assert!(bad.is_err());
    }

    #[test]
    fn single_pass_model_plan_validates_inline_query_plan_and_rejects_misuse() {
        let catalog = PlanningCatalog::for_role(WorkspaceRole::Accountant, true);
        let calendar = Calendar {
            today: Date::constant(2026, 12, 15),
            fiscal_start: 1,
        };
        let valid_mqp = ModelQueryPlan {
            kind: ModelQueryPlanKind::Plan,
            measure: Measure::TotalDebit,
            group_by: vec![GroupDimension::AccountType],
            currency_mode: CurrencyMode::Functional,
            exclude_reversals: true,
            order_by: OrderBy::MeasureDesc,
            limit: 50,
            account_types: vec![],
            transaction_types: vec![],
        };

        let inline_plan = ModelPlan {
            kind: PlanKind::Propose,
            operation: Some("codemode.query".into()),
            hints: vec![PlanHint {
                field: "period".into(),
                source: "question".into(),
                text: "Dec 2026".into(),
            }],
            unused: vec![],
            query_plan: Some(valid_mqp.clone()),
        };
        let ValidatedPlan::Draft(draft) = validate_model_plan(
            &inline_plan,
            "Show total debits by account type for Dec 2026",
            &catalog,
            &[],
            calendar,
        )
        .expect("single-pass codemode.query draft validates") else {
            panic!("expected Draft");
        };
        assert!(draft.fields.contains_key("plan"));
        assert!(draft.fields.contains_key("period"));

        let unsupported_inline = ModelPlan {
            kind: PlanKind::Propose,
            operation: Some("codemode.query".into()),
            hints: vec![],
            unused: vec![],
            query_plan: Some(ModelQueryPlan {
                kind: ModelQueryPlanKind::Unsupported,
                ..valid_mqp.clone()
            }),
        };
        assert_eq!(
            validate_model_plan(
                &unsupported_inline,
                "Show posted entries with memo containing rent",
                &catalog,
                &[],
                calendar
            ),
            Ok(ValidatedPlan::Unsupported)
        );

        let misused_on_other_op = ModelPlan {
            kind: PlanKind::Propose,
            operation: Some("reports.profit_and_loss".into()),
            hints: vec![],
            unused: vec![],
            query_plan: Some(valid_mqp),
        };
        assert_eq!(
            validate_model_plan(&misused_on_other_op, "Show P&L", &catalog, &[], calendar),
            Err(PlanValidationError::UnexpectedHints)
        );
    }

    #[test]
    fn model_query_plan_rejects_omitted_filter_arrays() {
        let missing_tx = json!({
            "kind": "plan",
            "measure": "total_debit",
            "group_by": ["account_type"],
            "currency_mode": "functional",
            "exclude_reversals": true,
            "order_by": "measure_desc",
            "limit": 50,
            "account_types": []
        });
        assert!(serde_json::from_value::<ModelQueryPlan>(missing_tx).is_err());

        let missing_acct = json!({
            "kind": "plan",
            "measure": "total_debit",
            "group_by": ["account_type"],
            "currency_mode": "functional",
            "exclude_reversals": true,
            "order_by": "measure_desc",
            "limit": 50,
            "transaction_types": []
        });
        assert!(serde_json::from_value::<ModelQueryPlan>(missing_acct).is_err());
    }
}
