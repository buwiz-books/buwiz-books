//! Workspace-configured AI inference. Every call resolves the workspace's own models for a
//! capability, tries them in order, and records one telemetry row per call. Callers get typed
//! suggestions back and must validate them deterministically before showing them.

pub mod decision;
pub mod errors;
pub mod mask;
pub mod providers;
pub mod request;
pub mod switches;
pub mod usage;

use std::collections::VecDeque;
use std::time::Instant;

use laravel::db::{self, Json};
use laravel::str::Uuid;
use serde::de::DeserializeOwned;
use typesafe_sdk::SystemOneResponse;

pub use decision::DecisionRequest;
pub use errors::AiError;
pub use providers::RequestBudget;
pub use request::{AiMessage, AiRequest, AiTool, AiToolCall, OutputSchema, Part, TypicalUse};
pub use switches::AiSwitch;

use crate::models::{AiCapability, AiProviderKind};
use crate::tenancy::with_admin_context;
use providers::{HttpAttempts, ProviderDecisionReply, ProviderReply, ProviderTarget};
use usage::TokenEstimate;

/// Every use of AI in the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiTaskName {
    AssistantPlan,
    AssistantQueryPlan,
    WorkspaceAssistant,
    RuleScan,
    StatementExtraction,
    BankImportClassification,
    BankImportClassificationStructured,
    EveningWords,
}

impl AiTaskName {
    /// The key of task overrides and telemetry.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AssistantPlan => "assistant_plan",
            Self::AssistantQueryPlan => "assistant_query_plan",
            Self::WorkspaceAssistant => "workspace_assistant",
            Self::RuleScan => "rule_scan",
            Self::StatementExtraction => "statement_extraction",
            Self::BankImportClassification => "bank_import_classification",
            Self::BankImportClassificationStructured => "bank_import_classification_structured",
            Self::EveningWords => "evening_words",
        }
    }

    /// The switch that people turn this task off with.
    pub fn switch(self) -> AiSwitch {
        match self {
            Self::AssistantPlan | Self::AssistantQueryPlan | Self::WorkspaceAssistant | Self::EveningWords => {
                AiSwitch::Chat
            }
            Self::StatementExtraction => AiSwitch::Statements,
            Self::BankImportClassification | Self::BankImportClassificationStructured => AiSwitch::BankCategories,
            Self::RuleScan => AiSwitch::RuleNotes,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct AiTask {
    pub name: AiTaskName,
    pub capability: AiCapability,
}

/// Metadata for an AI task that workspace admins can route to a specific model chain.
#[derive(Clone, Copy, Debug)]
pub struct AiTaskSpec {
    pub name: AiTaskName,
    pub capability: AiCapability,
    pub label: &'static str,
    pub hint: &'static str,
}

pub const ROUTABLE_TASKS: &[AiTaskSpec] = &[
    AiTaskSpec {
        name: AiTaskName::AssistantPlan,
        capability: AiCapability::Text,
        label: "Assistant routing & planning",
        hint: "Fast non-reasoning model recommended for Books AI intent routing and single-pass planning.",
    },
    AiTaskSpec {
        name: AiTaskName::AssistantQueryPlan,
        capability: AiCapability::Text,
        label: "Assistant ledger query planning",
        hint: "Builds typed read-only ledger queries (codemode.query) when planning runs in two steps.",
    },
    AiTaskSpec {
        name: AiTaskName::WorkspaceAssistant,
        capability: AiCapability::Text,
        label: "Assistant chat",
        hint: "General Books assistant replies and explanations.",
    },
    AiTaskSpec {
        name: AiTaskName::RuleScan,
        capability: AiCapability::Text,
        label: "Business rule scan notes",
        hint: "Explains suggested accounting rule matches during scans.",
    },
    AiTaskSpec {
        name: AiTaskName::StatementExtraction,
        capability: AiCapability::Vision,
        label: "Statement OCR & extraction",
        hint: "Reads uploaded bank statement scans and PDFs.",
    },
    AiTaskSpec {
        name: AiTaskName::BankImportClassification,
        capability: AiCapability::Decision,
        label: "Bank import classification",
        hint: "Fast category decisions for imported bank lines.",
    },
    AiTaskSpec {
        name: AiTaskName::BankImportClassificationStructured,
        capability: AiCapability::Text,
        label: "Bank import structured fallback",
        hint: "Structured text fallback when no decision model is configured.",
    },
    AiTaskSpec {
        name: AiTaskName::EveningWords,
        capability: AiCapability::Text,
        label: "Sentence about an evening",
        hint: "Puts the numbers of one sentence on the card that closes a day. Only models that passed the exam are asked.",
    },
];

pub fn find_routable_task(name: &str) -> Option<&'static AiTaskSpec> {
    ROUTABLE_TASKS.iter().find(|spec| spec.name.as_str() == name)
}

#[derive(Debug)]
pub struct AiOutcome<T> {
    pub value: T,
    pub invocation_id: Uuid,
    pub model_label: String,
    /// Whether the reply stopped at the token limit, so `value` may be only its first part.
    pub truncated: bool,
}

#[derive(Debug)]
pub struct BoundedAiOutcome<T> {
    pub value: T,
    pub invocation_id: Uuid,
    pub model_label: String,
    pub http_attempts: u32,
    pub tokens_in: Option<i32>,
    pub tokens_out: Option<i32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AiCompletion {
    pub text: String,
    pub tool_calls: Vec<AiToolCall>,
}

#[derive(db::FromRow)]
struct CandidateRow {
    model_row_id: Uuid,
    model_id: String,
    model_name: Option<String>,
    capabilities: Json<Vec<String>>,
    enabled: bool,
    connection_id: Uuid,
    connection_label: String,
    kind: String,
    base_url: Option<String>,
    api_key_encrypted: String,
    supports_json_schema: bool,
    revoked_at: Option<laravel::time::Timestamp>,
    status: String,
    priced: bool,
}

// Decided: a model that a money limit refuses is skipped for the next one, so a cheaper or free model still helps.
// The price: the answer can come from a model lower in the list. README: "How the limits for the AI work".
/// What the models of a chain did with the request that the chain is at.
#[derive(Default)]
struct Skipped {
    refusal: Option<AiError>,
    failure: Option<AiError>,
}

impl Skipped {
    /// Keeps the limit that ends with the day before one that needs a cheaper model, and a missing price last.
    fn add(&mut self, refusal: AiError) {
        let replaces = match self.refusal {
            None | Some(AiError::NoPrice) => true,
            Some(AiError::OverDailyLimit | AiError::OverServerLimit) => refusal != AiError::NoPrice,
            Some(_) => false,
        };
        if replaces {
            self.refusal = Some(refusal);
        }
    }

    fn failed(&mut self, error: &AiError) {
        if error.was_asked() {
            self.failure = Some(error.clone());
        }
    }

    /// The repair of an unusable reply and the larger request after a cut-off one are requests of their own.
    fn starts_another_request(&mut self) {
        *self = Self::default();
    }

    fn or(self, last_error: AiError) -> AiError {
        match self.refusal {
            Some(refusal) => self.failure.unwrap_or(refusal),
            None => last_error,
        }
    }
}

/// A call that is reserved and may be sent.
struct Slot {
    invocation_id: Uuid,
    attempts: HttpAttempts,
}

impl CandidateRow {
    fn label(&self) -> String {
        format!(
            "{} · {}",
            self.connection_label,
            self.model_name.as_deref().unwrap_or(&self.model_id)
        )
    }

    /// The key, decrypted before anything is reserved or sent. A key that cannot be decrypted is a
    /// server problem, so it is logged and says nothing about the connection.
    fn api_key(&self) -> Result<String, AiError> {
        laravel::crypt::decrypt_string(&self.api_key_encrypted).map_err(|_| {
            tracing::warn!(connection_id = %self.connection_id, "the stored AI provider key cannot be decrypted, check APP_KEY");
            AiError::KeyUnreadable
        })
    }

    /// The second request to this model after a reply that could not be used, or `None` when only
    /// another model can help.
    fn second_request(&self, request: &AiRequest, reply: &ProviderReply) -> Option<AiRequest> {
        let limit = AiProviderKind::parse(&self.kind).map_or(request.max_tokens, |kind| {
            providers::output_limit(kind, &self.model_id, request.max_tokens)
        });
        second_request(limit, request, reply)
    }

    fn estimate(&self, request: &AiRequest) -> TokenEstimate {
        let longest_answer = AiProviderKind::parse(&self.kind).map_or(request.max_tokens, |kind| {
            providers::output_limit(kind, &self.model_id, request.max_tokens)
        });
        request.estimate(longest_answer)
    }

    fn typical_estimate(&self, request: &AiRequest, typical: &TypicalUse) -> TokenEstimate {
        let kind = AiProviderKind::parse(&self.kind);
        let thinks = kind.is_some_and(|kind| providers::thinks_by_default(kind, &self.model_id));
        let picture = kind
            .and_then(|kind| providers::picture_tokens(kind, typical.picture))
            .unwrap_or(TokenEstimate::TOKENS_PER_PICTURE);
        request.estimate_with(typical.answer + if thinks { typical.thinking } else { 0 }, picture)
    }

    fn serves(&self, capability: AiCapability) -> bool {
        AiProviderKind::parse(&self.kind).is_some_and(|kind| providers::serves(kind, &self.model_id, capability))
    }

    fn usable_for(&self, capabilities: &[AiCapability]) -> bool {
        self.enabled
            && self.revoked_at.is_none()
            && capabilities
                .iter()
                .all(|capability| self.capabilities.0.iter().any(|c| c == capability.as_str()))
    }
}

#[derive(db::FromRow)]
struct ChainRow {
    model_ids: Json<Vec<Uuid>>,
}

#[derive(Clone)]
pub struct Ai {
    workspace_id: Uuid,
    user_id: Option<i64>,
    deadline: Option<Instant>,
    /// Models that the calls of this gateway ask after the others.
    moved_to_the_end: Vec<Uuid>,
    /// The only models that the calls of this gateway ask, or nothing for all.
    only: Option<Vec<(AiProviderKind, String)>>,
}

impl Ai {
    pub fn for_workspace(workspace_id: Uuid, user_id: Option<i64>) -> Self {
        Self {
            workspace_id,
            user_id,
            deadline: None,
            moved_to_the_end: Vec::new(),
            only: None,
        }
    }

    /// Asks only these models of the chain, each by its provider and its ID.
    pub fn only(mut self, models: Vec<(AiProviderKind, String)>) -> Self {
        self.only = Some(models);
        self
    }

    fn may_ask(&self, row: &CandidateRow) -> bool {
        self.only.as_ref().is_none_or(|models| {
            models
                .iter()
                .any(|(kind, model_id)| kind.as_str() == row.kind && *model_id == row.model_id)
        })
    }

    /// Stops `json`, `text`, `complete` and `decide` at `deadline`, across retries, fallback models
    /// and the wait for a reservation. A stopped call is recorded as timed out, so it does not leave
    /// an open reservation.
    pub fn until(mut self, deadline: Instant) -> Self {
        self.deadline = Some(deadline);
        self
    }

    pub fn out_of_time(&self) -> bool {
        self.deadline.is_some_and(|deadline| Instant::now() >= deadline)
    }

    async fn before_deadline<T>(
        &self,
        call: impl Future<Output = laravel::Result<Result<T, AiError>>>,
    ) -> laravel::Result<Result<T, AiError>> {
        let Some(deadline) = self.deadline else {
            return call.await;
        };
        tokio::time::timeout_at(deadline.into(), call)
            .await
            .unwrap_or(Ok(Err(AiError::Timeout)))
    }

    /// Whether `task` can run now, or why it cannot: its switch is off, or neither its override nor
    /// its capability default has a usable model.
    pub async fn ready(&self, task: AiTask) -> laravel::Result<Result<(), AiError>> {
        Ok(self.chain(task, &[task.capability]).await?.map(|_| ()))
    }

    pub async fn has_candidate(&self, task: AiTask) -> laravel::Result<bool> {
        Ok(self.ready(task).await?.is_ok())
    }

    /// Returns true when the resolved candidate chain for `task` contains any
    /// mandatory-reasoning model (e.g. SubQ Savant, OpenAI o1/o3/o4/gpt-5).
    pub async fn has_reasoning_candidate(&self, task: AiTask) -> laravel::Result<bool> {
        let candidates = self.chain(task, &[task.capability]).await?.unwrap_or_default();
        Ok(candidates.iter().any(|candidate| {
            AiProviderKind::parse(&candidate.kind)
                .is_some_and(|kind| providers::is_reasoning_model(kind, &candidate.model_id))
        }))
    }

    /// Runs a structured request and parses the reply into `T`, repairing an invalid reply once
    /// per model before falling back to the next model in the chain.
    pub async fn json<T: DeserializeOwned>(
        &self,
        task: AiTask,
        request: &AiRequest,
    ) -> laravel::Result<Result<AiOutcome<T>, AiError>> {
        self.run(task, request, |reply| parse_json(&reply.text)).await
    }

    /// Runs a schema-only structured request under a shared HTTP attempt + wall-clock deadline
    /// budget, using strict whole-response JSON parsing (rejecting prose/fences). After a transient
    /// provider error the next attempt goes to the next model; only the last model that can be asked is
    /// asked again.
    pub async fn json_strict_bounded<T: DeserializeOwned>(
        &self,
        task: AiTask,
        request: &AiRequest,
        budget: &RequestBudget,
    ) -> laravel::Result<Result<BoundedAiOutcome<T>, AiError>> {
        if request.schema.is_none() || !request.tools.is_empty() || request.requires_vision() {
            return Ok(Err(AiError::Unsupported));
        }
        if !budget.can_attempt() {
            return Ok(Err(AiError::Timeout));
        }

        let capability = task.capability;
        let candidates = match self.chain(task, &[capability]).await? {
            Ok(candidates) => candidates,
            Err(error) => return Ok(Err(error)),
        };

        let mut last_error = AiError::Timeout;
        let mut skipped = Skipped::default();
        let mut later = VecDeque::with_capacity(candidates.len());
        for candidate in candidates {
            match candidate.api_key() {
                Ok(api_key) => later.push_back((candidate, api_key)),
                Err(error) => last_error = error,
            }
        }
        let fingerprint = request.fingerprint();
        while let Some((mut candidate, api_key)) = later.pop_front() {
            if !budget.can_attempt() {
                break;
            }
            let is_last = !self
                .can_ask_one_of(&later, task, capability, request, &fingerprint, budget)
                .await?;
            let send_budget = if is_last {
                budget.clone()
            } else {
                budget.without_retry_wait()
            };
            let mut attempt_request = request.clone();
            let mut cut_off = false;
            for attempt in 0..2 {
                if !budget.can_attempt() {
                    break;
                }
                let Some(remaining) = budget.remaining_time() else {
                    break;
                };
                let reserved = tokio::time::timeout(
                    remaining,
                    self.reserve(
                        task,
                        capability,
                        &candidate,
                        Some(&fingerprint),
                        candidate.estimate(&attempt_request),
                    ),
                )
                .await
                .unwrap_or(Ok(Err(AiError::Timeout)))?;
                let slot = match reserved {
                    Ok(Some(slot)) => slot,
                    Ok(None) => {
                        if budget.http_attempts_used() == 0 {
                            last_error = AiError::Unconfigured(capability.as_str());
                        }
                        break;
                    }
                    Err(error) if error.is_money_limit() || error == AiError::NoPrice => {
                        skipped.add(error);
                        break;
                    }
                    Err(error) => return Ok(Err(error)),
                };

                let started = Instant::now();
                let reply = self
                    .call_with_budget(&candidate, &api_key, &attempt_request, &slot, Some(&send_budget))
                    .await?;
                let elapsed = i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX);
                let parsed = reply
                    .as_ref()
                    .ok()
                    .map(|reply| (usable(request, reply, parse_json_strict::<T>(&reply.text)), reply));

                match parsed {
                    Some((Some(value), reply)) => {
                        self.record_answer(&slot, reply.tokens_in, reply.tokens_out, elapsed)
                            .await;
                        return Ok(Ok(BoundedAiOutcome {
                            value,
                            invocation_id: slot.invocation_id,
                            model_label: candidate.label(),
                            http_attempts: budget.http_attempts_used(),
                            tokens_in: reply.tokens_in,
                            tokens_out: reply.tokens_out,
                        }));
                    }
                    Some((None, reply)) => {
                        let error = unusable_reply_error(reply);
                        self.finalize_invocation(&slot, Some(&error), reply.tokens_in, reply.tokens_out, elapsed)
                            .await?;
                        last_error = error;
                        skipped.failed(&last_error);
                        cut_off = reply.truncated;
                        match candidate.second_request(request, reply) {
                            Some(second) if attempt == 0 && budget.can_attempt() => {
                                skipped.starts_another_request();
                                attempt_request = second;
                            }
                            _ => break,
                        }
                    }
                    None => {
                        let transport_error = reply.err().unwrap_or(AiError::Unsupported);
                        let error = match transport_error {
                            AiError::Provider(status) => AiError::from_status(status),
                            ref other => other.clone(),
                        };
                        self.finalize_invocation(&slot, Some(&error), None, None, elapsed)
                            .await?;
                        if error == AiError::Auth {
                            mark_connection_invalid(self.workspace_id, candidate.connection_id).await?;
                        }
                        let falls_back = error.falls_back();
                        last_error = after_cut_off(cut_off, error);
                        skipped.failed(&last_error);
                        if !falls_back || !budget.can_attempt() {
                            return Ok(Err(last_error));
                        }
                        if attempt == 0 {
                            // The failed call can have used the room that a later model had before it.
                            let is_last = is_last
                                || !self
                                    .can_ask_one_of(&later, task, capability, request, &fingerprint, budget)
                                    .await?;
                            match transport_error {
                                AiError::Unsupported
                                    if candidate.supports_json_schema
                                        && matches!(
                                            AiProviderKind::parse(&candidate.kind),
                                            Some(
                                                AiProviderKind::OpenAi
                                                    | AiProviderKind::OpenAiCompatible
                                                    | AiProviderKind::SubQ
                                            )
                                        ) =>
                                {
                                    candidate.supports_json_schema = false;
                                    continue;
                                }
                                AiError::Unreachable | AiError::RateLimited | AiError::Provider(500..=599)
                                    if is_last =>
                                {
                                    let backoff = std::time::Duration::from_millis(250);
                                    if budget.remaining_time().is_none_or(|left| left <= backoff) {
                                        return Ok(Err(last_error));
                                    }
                                    tokio::time::sleep(backoff).await;
                                    continue;
                                }
                                _ => {}
                            }
                        }
                        break;
                    }
                }
            }
        }
        Ok(Err(skipped.or(last_error)))
    }

    pub async fn text(&self, task: AiTask, request: &AiRequest) -> laravel::Result<Result<AiOutcome<String>, AiError>> {
        self.run(task, request, |reply| {
            Some(reply.text.trim().to_string()).filter(|t| !t.is_empty())
        })
        .await
    }

    pub async fn complete(
        &self,
        task: AiTask,
        request: &AiRequest,
    ) -> laravel::Result<Result<AiOutcome<AiCompletion>, AiError>> {
        self.run(task, request, |reply| {
            if reply.text.trim().is_empty() && reply.tool_calls.is_empty() {
                return None;
            }
            Some(AiCompletion {
                text: reply.text.clone(),
                tool_calls: reply.tool_calls.clone(),
            })
        })
        .await
    }

    async fn run<T>(
        &self,
        task: AiTask,
        request: &AiRequest,
        parse: impl Fn(&ProviderReply) -> Option<T>,
    ) -> laravel::Result<Result<AiOutcome<T>, AiError>> {
        let capability = if request.requires_vision() {
            AiCapability::Vision
        } else {
            task.capability
        };
        let candidates = match self.chain(task, &[capability]).await? {
            Ok(candidates) => candidates,
            Err(error) => return Ok(Err(error)),
        };

        let fingerprint = request.fingerprint();
        let mut last_error = AiError::Unconfigured(capability.as_str());
        let mut skipped = Skipped::default();
        for candidate in &candidates {
            let api_key = match candidate.api_key() {
                Ok(api_key) => api_key,
                Err(error) => {
                    if matches!(last_error, AiError::Unconfigured(_)) {
                        last_error = error;
                    }
                    continue;
                }
            };
            let mut attempt_request = request.clone();
            let mut cut_off = false;
            for attempt in 0..2 {
                if self.out_of_time() {
                    return Ok(Err(AiError::Timeout));
                }
                let reserved = self
                    .before_deadline(self.reserve(
                        task,
                        capability,
                        candidate,
                        Some(&fingerprint),
                        candidate.estimate(&attempt_request),
                    ))
                    .await?;
                let slot = match reserved {
                    Ok(Some(slot)) => slot,
                    Ok(None) => break,
                    Err(error) if error.is_money_limit() || error == AiError::NoPrice => {
                        skipped.add(error);
                        break;
                    }
                    Err(error) => return Ok(Err(error)),
                };

                let started = Instant::now();
                let reply = self
                    .before_deadline(self.call_with_budget(candidate, &api_key, &attempt_request, &slot, None))
                    .await?;
                let elapsed = i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX);
                let parsed = reply
                    .as_ref()
                    .ok()
                    .map(|reply| (usable(request, reply, parse(reply)), reply));

                match parsed {
                    Some((Some(value), reply)) => {
                        self.record_answer(&slot, reply.tokens_in, reply.tokens_out, elapsed)
                            .await;
                        return Ok(Ok(AiOutcome {
                            value,
                            invocation_id: slot.invocation_id,
                            model_label: candidate.label(),
                            truncated: reply.truncated,
                        }));
                    }
                    Some((None, reply)) => {
                        let error = unusable_reply_error(reply);
                        self.finalize_invocation(&slot, Some(&error), reply.tokens_in, reply.tokens_out, elapsed)
                            .await?;
                        last_error = error;
                        skipped.failed(&last_error);
                        cut_off = reply.truncated;
                        match candidate.second_request(request, reply) {
                            Some(second) if attempt == 0 => {
                                skipped.starts_another_request();
                                attempt_request = second;
                            }
                            _ => break,
                        }
                    }
                    None => {
                        let error = reply.err().unwrap_or(AiError::Unsupported);
                        self.finalize_invocation(&slot, Some(&error), None, None, elapsed)
                            .await?;
                        if error == AiError::Auth {
                            mark_connection_invalid(self.workspace_id, candidate.connection_id).await?;
                        }
                        let falls_back = error.falls_back();
                        last_error = after_cut_off(cut_off, error);
                        skipped.failed(&last_error);
                        if !falls_back {
                            return Ok(Err(last_error));
                        }
                        break;
                    }
                }
            }
        }
        Ok(Err(skipped.or(last_error)))
    }

    /// Runs typed System One questions on a native decision provider. The chain leaves out models
    /// whose provider cannot decide.
    pub async fn decide(
        &self,
        task: AiTask,
        request: &DecisionRequest,
    ) -> laravel::Result<Result<AiOutcome<SystemOneResponse>, AiError>> {
        let mut required = vec![AiCapability::Decision];
        if request.has_images() {
            required.push(AiCapability::Vision);
        }
        let capability = AiCapability::Decision;
        let candidates = match self.chain(task, &required).await? {
            Ok(candidates) => candidates,
            Err(error) => return Ok(Err(error)),
        };

        let fingerprint = request.prompt.map(request::fingerprint);
        let mut last_error = AiError::Unconfigured(capability.as_str());
        let mut skipped = Skipped::default();
        for candidate in &candidates {
            if self.out_of_time() {
                return Ok(Err(AiError::Timeout));
            }
            let api_key = match candidate.api_key() {
                Ok(api_key) => api_key,
                Err(error) => {
                    if matches!(last_error, AiError::Unconfigured(_)) {
                        last_error = error;
                    }
                    continue;
                }
            };
            let reserved = self
                .before_deadline(self.reserve(task, capability, candidate, fingerprint.as_deref(), request.estimate()))
                .await?;
            let slot = match reserved {
                Ok(Some(slot)) => slot,
                Ok(None) => continue,
                Err(error) if error.is_money_limit() || error == AiError::NoPrice => {
                    skipped.add(error);
                    continue;
                }
                Err(error) => return Ok(Err(error)),
            };

            let started = Instant::now();
            let reply = self
                .before_deadline(self.call_decision(candidate, &api_key, request, &slot))
                .await?;
            let elapsed = i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX);
            match reply {
                Ok(reply) => {
                    if !providers::decision_answers_match(request, &reply.response) {
                        let error = AiError::SchemaInvalid;
                        self.finalize_invocation(&slot, Some(&error), reply.tokens_in, reply.tokens_out, elapsed)
                            .await?;
                        last_error = error;
                        skipped.failed(&last_error);
                        continue;
                    }
                    self.record_answer(&slot, reply.tokens_in, reply.tokens_out, elapsed)
                        .await;
                    return Ok(Ok(AiOutcome {
                        value: reply.response,
                        invocation_id: slot.invocation_id,
                        model_label: candidate.label(),
                        truncated: false,
                    }));
                }
                Err(error) => {
                    self.finalize_invocation(&slot, Some(&error), None, None, elapsed)
                        .await?;
                    if error == AiError::Auth {
                        mark_connection_invalid(self.workspace_id, candidate.connection_id).await?;
                    }
                    let falls_back = error.falls_back();
                    last_error = error;
                    skipped.failed(&last_error);
                    if !falls_back {
                        return Ok(Err(last_error));
                    }
                }
            }
        }
        Ok(Err(skipped.or(last_error)))
    }

    async fn call_with_budget(
        &self,
        candidate: &CandidateRow,
        api_key: &str,
        request: &AiRequest,
        slot: &Slot,
        budget: Option<&RequestBudget>,
    ) -> laravel::Result<Result<ProviderReply, AiError>> {
        let Some(kind) = AiProviderKind::parse(&candidate.kind) else {
            return Ok(Err(AiError::Unsupported));
        };
        let base_url = candidate
            .base_url
            .as_deref()
            .or(kind.default_base_url())
            .unwrap_or_default();
        let target = ProviderTarget {
            kind,
            base_url,
            api_key,
            model_id: &candidate.model_id,
            supports_json_schema: candidate.supports_json_schema,
            max_http_attempts: budget.map_or(3, RequestBudget::max_http_attempts),
            budget,
            attempts: slot.attempts.clone(),
        };
        Ok(providers::complete(&target, request).await)
    }

    async fn call_decision(
        &self,
        candidate: &CandidateRow,
        api_key: &str,
        request: &DecisionRequest,
        slot: &Slot,
    ) -> laravel::Result<Result<ProviderDecisionReply, AiError>> {
        let Some(kind) = AiProviderKind::parse(&candidate.kind) else {
            return Ok(Err(AiError::Unsupported));
        };
        let base_url = candidate
            .base_url
            .as_deref()
            .or(kind.default_base_url())
            .unwrap_or_default();
        let target = ProviderTarget {
            kind,
            base_url,
            api_key,
            model_id: &candidate.model_id,
            supports_json_schema: candidate.supports_json_schema,
            max_http_attempts: 3,
            budget: None,
            attempts: slot.attempts.clone(),
        };
        Ok(providers::decide(&target, request).await)
    }

    /// The models to ask for `task`, in order. Every call gets its models here, so a switch that is
    /// off stops the task whatever its override or fallbacks are.
    async fn chain(
        &self,
        task: AiTask,
        capabilities: &[AiCapability],
    ) -> laravel::Result<Result<Vec<CandidateRow>, AiError>> {
        let workspace_id = self.workspace_id;
        let capabilities = capabilities.to_vec();
        with_admin_context(async move || {
            if !task.name.switch().is_on(workspace_id).await? {
                return Ok(Err(AiError::TurnedOff));
            }
            candidates(workspace_id, task.name, &capabilities).await
        })
        .await
        .map(|chain| {
            chain.and_then(|mut candidates| {
                candidates.retain(|row| self.may_ask(row));
                if candidates.is_empty() {
                    return Err(AiError::Unconfigured(task.capability.as_str()));
                }
                candidates.sort_by_key(|row| {
                    (
                        row.status == "invalid",
                        self.moved_to_the_end.contains(&row.model_row_id),
                    )
                });
                Ok(candidates)
            })
        })
    }

    // Decided: the models that cannot pay for all requests move to the end of the chain, in their old order, so a
    // model that fits is asked first and a call always has a next model. The price: when the models that fit fail, a
    // dear model can use the money that the check counted on.
    /// This gateway with the models that have room for all `requests` together first, or the money limit when no
    /// model has. A limit that ends with the day is named before one that needs a cheaper model or a higher limit.
    /// Only looks: each call still reserves its own money, for its longest answer. So the last request counts with
    /// that whole reservation, and the others with their typical use.
    pub async fn for_all(
        &self,
        task: AiTask,
        requests: &[(AiRequest, TypicalUse)],
    ) -> laravel::Result<Result<Self, AiError>> {
        // One request alone meets the same limits when it is made.
        let [others @ .., (last, _)] = requests else {
            return Ok(Ok(self.clone()));
        };
        if others.is_empty() {
            return Ok(Ok(self.clone()));
        }
        let capability = if last.requires_vision() {
            AiCapability::Vision
        } else {
            task.capability
        };
        let Ok(candidates) = self.chain(task, &[capability]).await? else {
            return Ok(Ok(self.clone()));
        };
        let mut limit = None;
        let mut fitting = Vec::new();
        for candidate in &candidates {
            // A connection whose key was refused cannot be counted on.
            if candidate.status == "invalid" || candidate.api_key().is_err() {
                continue;
            }
            let whole = others
                .iter()
                .map(|(request, typical)| candidate.typical_estimate(request, typical))
                .fold(candidate.estimate(last), TokenEstimate::plus);
            let reservation = self.reservation(task, capability, candidate, None, whole);
            match usage::preview(reservation).await? {
                usage::ReservationOutcome::Rejected(error @ (AiError::DailyLimit | AiError::ServerLimit)) => {
                    if !matches!(limit, Some(AiError::DailyLimit | AiError::ServerLimit)) {
                        limit = Some(error);
                    }
                }
                usage::ReservationOutcome::Rejected(AiError::OverDailyLimit) => {
                    if matches!(limit, None | Some(AiError::OverServerLimit)) {
                        limit = Some(AiError::OverDailyLimit);
                    }
                }
                usage::ReservationOutcome::Rejected(AiError::OverServerLimit) => {
                    limit = limit.or(Some(AiError::OverServerLimit));
                }
                usage::ReservationOutcome::Rejected(AiError::Budget)
                | usage::ReservationOutcome::Unpriced
                | usage::ReservationOutcome::ModelGone => {}
                usage::ReservationOutcome::Reserved { .. } => fitting.push(candidate.model_row_id),
                usage::ReservationOutcome::Rejected(_) | usage::ReservationOutcome::Busy => {
                    if fitting.is_empty() {
                        return Ok(Ok(self.clone()));
                    }
                }
            }
        }
        if fitting.is_empty() {
            return Ok(limit.map_or_else(|| Ok(self.clone()), Err));
        }
        let mut ai = self.clone();
        let models = candidates.iter().map(|candidate| candidate.model_row_id);
        ai.moved_to_the_end = models.filter(|model| !fitting.contains(model)).collect();
        Ok(Ok(ai))
    }

    async fn can_ask_one_of(
        &self,
        later: &VecDeque<(CandidateRow, String)>,
        task: AiTask,
        capability: AiCapability,
        request: &AiRequest,
        fingerprint: &str,
        budget: &RequestBudget,
    ) -> laravel::Result<bool> {
        for (next, _) in later {
            let Some(remaining) = budget.remaining_time() else {
                return Ok(true);
            };
            let reservation = self.reservation(task, capability, next, Some(fingerprint), next.estimate(request));
            if tokio::time::timeout(remaining, usage::has_room(reservation))
                .await
                .unwrap_or(Ok(true))?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn reservation<'a>(
        &self,
        task: AiTask,
        capability: AiCapability,
        candidate: &CandidateRow,
        prompt_fingerprint: Option<&'a str>,
        estimate: TokenEstimate,
    ) -> usage::Reservation<'a> {
        usage::Reservation {
            workspace_id: self.workspace_id,
            user_id: self.user_id,
            task: task.name.as_str(),
            capability: capability.as_str(),
            connection_id: candidate.connection_id,
            model_id: candidate.model_row_id,
            prompt_fingerprint,
            estimate,
        }
    }

    /// Reserves a call to `candidate`, or returns `None` when an admin has deleted the model since the
    /// chain was read.
    async fn reserve(
        &self,
        task: AiTask,
        capability: AiCapability,
        candidate: &CandidateRow,
        prompt_fingerprint: Option<&str>,
        estimate: TokenEstimate,
    ) -> laravel::Result<Result<Option<Slot>, AiError>> {
        // A second request or a fallback can come minutes after the chain was read.
        let workspace_id = self.workspace_id;
        if !with_admin_context(async move || task.name.switch().is_on(workspace_id).await).await? {
            return Ok(Err(AiError::TurnedOff));
        }
        let outcome =
            usage::reserve(self.reservation(task, capability, candidate, prompt_fingerprint, estimate)).await?;
        Ok(match outcome {
            usage::ReservationOutcome::Reserved {
                invocation_id,
                requests_left,
            } => Ok(Some(Slot {
                invocation_id,
                attempts: HttpAttempts::for_call(workspace_id, invocation_id, requests_left),
            })),
            usage::ReservationOutcome::Rejected(error) => Err(error),
            usage::ReservationOutcome::Unpriced => Err(AiError::NoPrice),
            usage::ReservationOutcome::ModelGone => Ok(None),
            usage::ReservationOutcome::Busy => Err(AiError::Timeout),
        })
    }

    /// Saves the outcome of a call that has its answer. The answer is paid for, so it is not lost when
    /// the database fails here: the row stays reserved, which still counts.
    async fn record_answer(&self, slot: &Slot, tokens_in: Option<i32>, tokens_out: Option<i32>, latency_ms: i32) {
        if let Err(error) = self
            .finalize_invocation(slot, None, tokens_in, tokens_out, latency_ms)
            .await
        {
            laravel::report(error);
        }
    }

    async fn finalize_invocation(
        &self,
        slot: &Slot,
        error: Option<&AiError>,
        tokens_in: Option<i32>,
        tokens_out: Option<i32>,
        latency_ms: i32,
    ) -> laravel::Result<Uuid> {
        usage::finalize(usage::Finalization {
            invocation_id: slot.invocation_id,
            workspace_id: self.workspace_id,
            error,
            http_attempts: slot.attempts.sent(),
            billable_attempts: slot.attempts.billable(),
            tokens_in,
            tokens_out,
            latency_ms,
        })
        .await
    }
}

/// The task override's usable models if one exists and yields at least one usable candidate for
/// `capabilities`, else the capability default's usable models, in order, with the connections whose
/// key was refused at the end. Every workspace has a money limit for the day, so only models with both token
/// prices are asked.
/// Reads in the caller's transaction.
async fn candidates(
    workspace_id: Uuid,
    task: AiTaskName,
    capabilities: &[AiCapability],
) -> laravel::Result<Result<Vec<CandidateRow>, AiError>> {
    let Some(capability) = capabilities.first().copied() else {
        return Ok(Err(AiError::Unconfigured("")));
    };
    let task_name = task.as_str();
    let capability_name = capability.as_str();
    let chains: Vec<ChainRow> = db::query!(
        "SELECT model_ids FROM (
             SELECT model_ids, 0 AS rank FROM ai_task_overrides
             WHERE workspace_id = {workspace_id} AND task = {task_name}
               AND jsonb_array_length(model_ids) > 0
             UNION ALL
             SELECT model_ids, 1 AS rank FROM ai_capability_defaults
             WHERE workspace_id = {workspace_id} AND capability = {capability_name}
         ) chains
         ORDER BY rank"
    )
    .select_as()
    .await?;

    for ChainRow {
        model_ids: Json(model_ids),
    } in chains
    {
        if model_ids.is_empty() {
            continue;
        }
        let ids_json = serde_json::to_string(&model_ids).map_err(|e| laravel::Error::msg(e.to_string()))?;
        let mut rows: Vec<CandidateRow> = db::query!(
            "SELECT m.id AS model_row_id, m.model_id, m.display_name AS model_name, m.capabilities,
                    m.enabled, c.id AS connection_id, c.label AS connection_label, c.kind, c.base_url,
                    c.api_key_encrypted, c.supports_json_schema, c.revoked_at, c.status,
                    (m.input_price_per_mtok IS NOT NULL AND m.output_price_per_mtok IS NOT NULL) AS priced
             FROM ai_models m
             INNER JOIN ai_connections c
                 ON c.workspace_id = m.workspace_id AND c.id = m.connection_id
             WHERE m.workspace_id = {workspace_id}
               AND {ids_json}::jsonb @> jsonb_build_array(m.id::text)"
        )
        .select_as()
        .await?;

        let mut ordered: Vec<CandidateRow> = Vec::new();
        let mut left_out_for_price = false;
        for id in model_ids {
            if let Some(index) = rows.iter().position(|row| row.model_row_id == id) {
                let row = rows.swap_remove(index);
                if row.usable_for(capabilities) && row.serves(capability) {
                    if !row.priced {
                        left_out_for_price = true;
                    } else {
                        ordered.push(row);
                    }
                }
            }
        }
        if !ordered.is_empty() {
            ordered.sort_by_key(|row| row.status == "invalid");
            return Ok(Ok(ordered));
        }
        // Decided: a job's own models are the admin's choice of where its data goes, so a missing price never moves
        // the job to the default chain. The price: the job stops until an admin adds a price.
        if left_out_for_price {
            return Ok(Err(AiError::NoPrice));
        }
    }
    Ok(Err(AiError::Unconfigured(capability.as_str())))
}

/// The names of the models that `task` asks for `capability` now, in order, or why it asks none. Reads in the
/// caller's transaction.
pub async fn model_labels(
    workspace_id: Uuid,
    task: AiTaskName,
    capability: AiCapability,
) -> laravel::Result<Result<Vec<String>, AiError>> {
    let candidates = candidates(workspace_id, task, &[capability]).await?;
    Ok(candidates.map(|candidates| candidates.iter().map(CandidateRow::label).collect()))
}

async fn mark_connection_invalid(workspace_id: Uuid, connection_id: Uuid) -> laravel::Result<()> {
    with_admin_context(async move || {
        db::query!(
            "UPDATE ai_connections SET status = 'invalid', updated_at = now()
             WHERE id = {connection_id} AND workspace_id = {workspace_id}"
        )
        .statement()
        .await?;
        Ok(())
    })
    .await
}

/// The request after an unusable reply, for a model whose answer to the first one could have `limit` tokens.
pub(crate) fn second_request(limit: u32, request: &AiRequest, reply: &ProviderReply) -> Option<AiRequest> {
    if reply.refused {
        return None;
    }
    if reply.truncated {
        return Some(
            request
                .clone()
                .max_tokens(limit.saturating_mul(2))
                .timeout(request.timeout.saturating_mul(2)),
        );
    }
    request.schema.is_some().then(|| repair_request(request, &reply.text))
}

/// A refused reply is never an answer. Neither is a structured reply that was cut off: it can
/// still parse with a part of its data missing.
pub(crate) fn usable<T>(request: &AiRequest, reply: &ProviderReply, value: Option<T>) -> Option<T> {
    value.filter(|_| !reply.refused && (request.schema.is_none() || !reply.truncated))
}

fn unusable_reply_error(reply: &ProviderReply) -> AiError {
    if reply.refused {
        AiError::Refused
    } else if reply.truncated {
        AiError::Truncated
    } else {
        AiError::SchemaInvalid
    }
}

/// A cut-off reply stays the reason when the larger request after it takes too long or asks for more
/// than the model can write.
fn after_cut_off(cut_off: bool, error: AiError) -> AiError {
    if cut_off && matches!(error, AiError::Timeout | AiError::Unsupported) {
        AiError::Truncated
    } else {
        error
    }
}

fn repair_request(request: &AiRequest, invalid_reply: &str) -> AiRequest {
    let excerpt: String = invalid_reply.chars().take(2000).collect();
    request.clone().message(AiMessage::User(vec![request::Part::Text(format!(
        "Your previous reply did not match the required JSON Schema:\n{excerpt}\nReply again with only the corrected JSON object."
    ))]))
}

/// Accepts a bare object or one wrapped in prose or a Markdown fence.
pub fn parse_json<T: DeserializeOwned>(text: &str) -> Option<T> {
    let trimmed = text.trim();
    if let Ok(value) = serde_json::from_str(trimmed) {
        return Some(value);
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    serde_json::from_str(trimmed.get(start..=end)?).ok()
}

/// Planner-only strict parser: requires the entire response (ignoring surrounding
/// whitespace) to be one JSON object. Rejects prose wrappers, Markdown fences,
/// trailing text, and non-object JSON values.
pub fn parse_json_strict<T: DeserializeOwned>(text: &str) -> Option<T> {
    let trimmed = text.trim();
    if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
        return None;
    }
    serde_json::from_str(trimmed).ok()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_cut_off_reply_is_asked_again_with_twice_the_tokens_and_twice_the_time() {
        let candidate = CandidateRow {
            model_row_id: laravel::str::uuid(),
            model_id: "gpt-4.1-mini".to_string(),
            model_name: None,
            capabilities: Json(Vec::new()),
            enabled: true,
            connection_id: laravel::str::uuid(),
            connection_label: "OpenAI".to_string(),
            kind: "openai".to_string(),
            base_url: None,
            api_key_encrypted: String::new(),
            supports_json_schema: true,
            revoked_at: None,
            status: "ok".to_string(),
            priced: true,
        };
        let request = AiRequest::new("Read the page.")
            .max_tokens(8000)
            .timeout(Duration::from_secs(120));
        let cut_off = ProviderReply {
            truncated: true,
            ..ProviderReply::default()
        };

        let second = candidate.second_request(&request, &cut_off).expect("a second request");
        assert_eq!(second.max_tokens, 16_000);
        assert_eq!(second.timeout, Duration::from_secs(240));
    }
}
