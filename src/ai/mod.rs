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

use std::sync::OnceLock;
use std::time::Instant;

use laravel::db::{self, Json};
use laravel::str::Uuid;
use serde::de::DeserializeOwned;
use typesafe_sdk::SystemOneResponse;

pub use decision::DecisionRequest;
pub use errors::AiError;
pub use providers::RequestBudget;
pub use request::{AiMessage, AiRequest, AiTool, AiToolCall, OutputSchema, Part};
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
        }
    }

    /// The switch that people turn this task off with.
    pub fn switch(self) -> AiSwitch {
        match self {
            Self::AssistantPlan | Self::AssistantQueryPlan | Self::WorkspaceAssistant => AiSwitch::Chat,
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

// Decided: a model that a money limit refuses (the day of the workspace, the day of the server or the budget of the
// month) is skipped and the next model is asked. The refusal is the answer only when no model could be asked, so a
// cheaper or free model still helps. The price: the answer can come from a model lower in the list. The monthly cap
// on requests counts requests, not money, and stops at once.
/// The models of a chain that were not asked, because a money limit has no room for their estimate.
#[derive(Default)]
struct Skipped {
    limit: Option<AiError>,
    /// Whether one of the models could be asked.
    fits: bool,
}

impl Skipped {
    /// Keeps the limit that ends with the day before one that needs a cheaper model.
    fn add(&mut self, limit: AiError) {
        if matches!(
            self.limit,
            None | Some(AiError::OverDailyLimit | AiError::OverServerLimit)
        ) {
            self.limit = Some(limit);
        }
    }

    /// The limit when no model fits, else how the last model that was asked failed.
    fn or(self, last_error: AiError) -> AiError {
        self.limit.filter(|_| !self.fits).unwrap_or(last_error)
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
        if reply.refused {
            return None;
        }
        if reply.truncated {
            let limit = AiProviderKind::parse(&self.kind).map_or(request.max_tokens, |kind| {
                providers::output_limit(kind, &self.model_id, request.max_tokens)
            });
            return Some(
                request
                    .clone()
                    .max_tokens(limit.saturating_mul(2))
                    .timeout(request.timeout.saturating_mul(2)),
            );
        }
        request.schema.is_some().then(|| repair_request(request, &reply.text))
    }

    fn estimate(&self, request: &AiRequest) -> TokenEstimate {
        let longest_answer = AiProviderKind::parse(&self.kind).map_or(request.max_tokens, |kind| {
            providers::output_limit(kind, &self.model_id, request.max_tokens)
        });
        request.estimate(longest_answer)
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

pub struct Ai {
    workspace_id: Uuid,
    user_id: Option<i64>,
    deadline: Option<Instant>,
    only_model: Option<String>,
    day_limit: OnceLock<AiError>,
    cut_off_model: OnceLock<String>,
}

impl Ai {
    pub fn for_workspace(workspace_id: Uuid, user_id: Option<i64>) -> Self {
        Self {
            workspace_id,
            user_id,
            deadline: None,
            only_model: None,
            day_limit: OnceLock::new(),
            cut_off_model: OnceLock::new(),
        }
    }

    /// Asks only the model with this label. A chain without it counts as not set up.
    ///
    /// Decided: once a read has a finished page, it asks only the model of that page, for every later page and for
    /// every reason (a refusal, a cut-off reply, a limit, an error). A page that this model cannot give fails or
    /// waits as that reason says. The only way to another model is the new start from the first page (when waiting
    /// for the next day does not help).
    pub fn staying_with(mut self, model_label: Option<String>) -> Self {
        self.only_model = model_label;
        self
    }

    /// The used-up day that refused a model of `json`, `text` or `complete` before any model was asked, or that
    /// refused to send a request again. The next day has room for it.
    pub fn day_limit(&self) -> Option<&AiError> {
        self.day_limit.get()
    }

    /// The first model of `json`, `text` or `complete` whose reply was cut off.
    pub fn cut_off_model(&self) -> Option<&str> {
        self.cut_off_model.get().map(String::as_str)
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
    /// provider error the next attempt goes to the next model; only the last model is asked again.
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
        let mut with_keys = Vec::with_capacity(candidates.len());
        for candidate in candidates {
            match candidate.api_key() {
                Ok(api_key) => with_keys.push((candidate, api_key)),
                Err(error) => last_error = error,
            }
        }
        let fingerprint = request.fingerprint();
        let mut candidates = with_keys.into_iter().peekable();
        while let Some((mut candidate, api_key)) = candidates.next() {
            if !budget.can_attempt() {
                break;
            }
            let is_last = candidates.peek().is_none();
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
                    Ok(Some(slot)) => {
                        skipped.fits = true;
                        slot
                    }
                    Ok(None) => {
                        if budget.http_attempts_used() == 0 {
                            last_error = AiError::Unconfigured(capability.as_str());
                        }
                        break;
                    }
                    Err(error) if error.is_money_limit() => {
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
                        cut_off = reply.truncated;
                        match candidate.second_request(request, reply) {
                            Some(second) if attempt == 0 && budget.can_attempt() => attempt_request = second,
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
                        if !falls_back || !budget.can_attempt() {
                            return Ok(Err(last_error));
                        }
                        if attempt == 0 {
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
                    Ok(Some(slot)) => {
                        skipped.fits = true;
                        slot
                    }
                    Ok(None) => break,
                    // Decided: a page whose reply was cut off gets one larger request if the money allows it. If a
                    // money limit refuses that request, the page counts as cut off and the read goes on with its
                    // other pages. It is not kept for the next day, because the same page would be sent, paid for
                    // and cut off again. The price: a person types the numbers of that page.
                    Err(error) if error.is_money_limit() && attempt > 0 => break,
                    Err(error) if error.is_money_limit() => {
                        if !skipped.fits && matches!(error, AiError::DailyLimit | AiError::ServerLimit) {
                            self.day_limit.get_or_init(|| error.clone());
                        }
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
                        cut_off = reply.truncated;
                        if cut_off {
                            self.cut_off_model.get_or_init(|| candidate.label());
                        }
                        match candidate.second_request(request, reply) {
                            Some(second) => attempt_request = second,
                            None => break,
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
                        if error.is_day_limit() && !cut_off {
                            self.day_limit.get_or_init(|| error.clone());
                        }
                        last_error = after_cut_off(cut_off, error);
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
                Ok(Some(slot)) => {
                    skipped.fits = true;
                    slot
                }
                Ok(None) => continue,
                Err(error) if error.is_money_limit() => {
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
        let chain = with_admin_context(async move || {
            if !task.name.switch().is_on(workspace_id).await? {
                return Ok(Err(AiError::TurnedOff));
            }
            candidates(workspace_id, task.name, &capabilities).await
        })
        .await?;
        let mut candidates = match chain {
            Ok(candidates) => candidates,
            Err(error) => return Ok(Err(error)),
        };
        let Some(only) = &self.only_model else {
            return Ok(Ok(candidates));
        };
        // Decided: a read knows its model by the same label that the import check compares (connection and model
        // name). Renaming a model while a read is stopped makes that read start again from the first page. The
        // price: its finished pages are paid again; a rename is rare and done on purpose, and a second identity
        // beside the label would let the two disagree.
        candidates.retain(|candidate| candidate.label() == *only);
        if candidates.is_empty() {
            return Ok(Err(AiError::Unconfigured(task.capability.as_str())));
        }
        Ok(Ok(candidates))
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
        let outcome = usage::reserve(usage::Reservation {
            workspace_id,
            user_id: self.user_id,
            task: task.name.as_str(),
            capability: capability.as_str(),
            connection_id: candidate.connection_id,
            model_id: candidate.model_row_id,
            prompt_fingerprint,
            estimate,
        })
        .await?;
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
/// prices are usable.
/// Reads in the caller's transaction.
async fn candidates(
    workspace_id: Uuid,
    task: AiTaskName,
    capabilities: &[AiCapability],
) -> laravel::Result<Result<Vec<CandidateRow>, AiError>> {
    let Some(capability) = capabilities.first().copied() else {
        return Ok(Err(AiError::Unconfigured("")));
    };
    let mut left_out_for_price = false;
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
    }
    Ok(Err(if left_out_for_price {
        AiError::NoPrice
    } else {
        AiError::Unconfigured(capability.as_str())
    }))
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

/// A refused reply is never an answer. Neither is a structured reply that was cut off: it can
/// still parse with a part of its data missing.
fn usable<T>(request: &AiRequest, reply: &ProviderReply, value: Option<T>) -> Option<T> {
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

/// A cut-off reply stays the reason when the larger request after it takes too long, asks for more than the
/// model can write, or reaches a limit for one day.
fn after_cut_off(cut_off: bool, error: AiError) -> AiError {
    if cut_off && (error.is_day_limit() || matches!(error, AiError::Timeout | AiError::Unsupported)) {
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
