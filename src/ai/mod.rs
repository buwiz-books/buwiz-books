//! Workspace-configured AI inference. Every call resolves the workspace's own models for a
//! capability, tries them in order, and records one telemetry row per attempt. Callers get typed
//! suggestions back and must validate them deterministically before showing them.

pub mod decision;
pub mod errors;
pub mod providers;
pub mod request;
pub mod usage;

use std::time::Instant;

use laravel::db::{self, Json};
use laravel::str::Uuid;
use serde::de::DeserializeOwned;
use typesafe_sdk::SystemOneResponse;

pub use decision::DecisionRequest;
pub use errors::AiError;
pub use providers::RequestBudget;
pub use request::{AiMessage, AiRequest, AiTool, AiToolCall, OutputSchema, Part};

use crate::models::{AiCapability, AiProviderKind};
use crate::tenancy::with_admin_context;
use providers::{ProviderDecisionReply, ProviderReply, ProviderTarget};

/// A named use of AI in the app. The name keys task overrides and telemetry.
#[derive(Clone, Copy, Debug)]
pub struct AiTask {
    pub name: &'static str,
    pub capability: AiCapability,
}

/// Metadata for an AI task that workspace admins can route to a specific model chain.
#[derive(Clone, Copy, Debug)]
pub struct AiTaskSpec {
    pub name: &'static str,
    pub capability: AiCapability,
    pub label: &'static str,
    pub hint: &'static str,
}

pub const ROUTABLE_TASKS: &[AiTaskSpec] = &[
    AiTaskSpec {
        name: "assistant_plan",
        capability: AiCapability::Text,
        label: "Assistant routing & planning",
        hint: "Fast non-reasoning model recommended for Books AI intent routing and single-pass planning.",
    },
    AiTaskSpec {
        name: "assistant_query_plan",
        capability: AiCapability::Text,
        label: "Assistant ledger query planning",
        hint: "Builds typed read-only ledger queries (codemode.query) when planning runs in two steps.",
    },
    AiTaskSpec {
        name: "workspace_assistant",
        capability: AiCapability::Text,
        label: "Assistant chat",
        hint: "General Books assistant replies and explanations.",
    },
    AiTaskSpec {
        name: "rule_scan",
        capability: AiCapability::Text,
        label: "Business rule scan notes",
        hint: "Explains suggested accounting rule matches during scans.",
    },
    AiTaskSpec {
        name: "statement_extraction",
        capability: AiCapability::Vision,
        label: "Statement OCR & extraction",
        hint: "Reads uploaded bank statement scans and PDFs.",
    },
    AiTaskSpec {
        name: "bank_import_classification",
        capability: AiCapability::Decision,
        label: "Bank import classification",
        hint: "Fast category decisions for imported bank lines.",
    },
    AiTaskSpec {
        name: "bank_import_classification_structured",
        capability: AiCapability::Text,
        label: "Bank import structured fallback",
        hint: "Structured text fallback when no decision model is configured.",
    },
];

pub fn find_routable_task(name: &str) -> Option<&'static AiTaskSpec> {
    ROUTABLE_TASKS.iter().find(|spec| spec.name == name)
}

#[derive(Debug)]
pub struct AiOutcome<T> {
    pub value: T,
    pub invocation_id: Uuid,
    pub model_label: String,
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
}

impl CandidateRow {
    fn label(&self) -> String {
        format!(
            "{} · {}",
            self.connection_label,
            self.model_name.as_deref().unwrap_or(&self.model_id)
        )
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
}

impl Ai {
    pub fn for_workspace(workspace_id: Uuid, user_id: Option<i64>) -> Self {
        Self {
            workspace_id,
            user_id,
            deadline: None,
        }
    }

    /// Stops `json`, `text`, `complete` and `decide` at `deadline`, across retries and fallback
    /// models. A stopped call is recorded as timed out, so it does not leave an open reservation.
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

    /// Returns true when `task` resolves to at least one usable model candidate via either its
    /// task-specific override or its capability default.
    pub async fn has_candidate(&self, task: AiTask) -> laravel::Result<bool> {
        Ok(!self.chain(task, &[task.capability]).await?.is_empty())
    }

    /// Returns true when the resolved candidate chain for `task` contains any
    /// mandatory-reasoning model (e.g. SubQ Savant, OpenAI o1/o3/o4/gpt-5).
    pub async fn has_reasoning_candidate(&self, task: AiTask) -> laravel::Result<bool> {
        let candidates = self.chain(task, &[task.capability]).await?;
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
    /// budget, using strict whole-response JSON parsing (rejecting prose/fences).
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
        let candidates = self.chain(task, &[capability]).await?;
        if candidates.is_empty() {
            return Ok(Err(AiError::Unconfigured(capability.as_str())));
        }

        let mut last_error = AiError::Timeout;
        for mut candidate in candidates {
            if !budget.can_attempt() {
                break;
            }
            let mut attempt_request = request.clone();
            for attempt in 0..2 {
                if !budget.can_attempt() {
                    break;
                }
                let invocation_id = match self.reserve(task, capability, &candidate).await? {
                    usage::ReservationOutcome::Rejected(_) => return Ok(Err(AiError::Budget)),
                    usage::ReservationOutcome::Reserved(invocation_id) => invocation_id,
                };

                let started = Instant::now();
                let reply = self
                    .call_with_budget(&candidate, &attempt_request, Some(budget))
                    .await?;
                let elapsed = i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX);
                let parsed = reply
                    .as_ref()
                    .ok()
                    .map(|reply| (parse_json_strict::<T>(&reply.text), reply));

                match parsed {
                    Some((Some(value), reply)) => {
                        self.finalize_invocation(invocation_id, None, reply.tokens_in, reply.tokens_out, elapsed)
                            .await?;
                        return Ok(Ok(BoundedAiOutcome {
                            value,
                            invocation_id,
                            model_label: candidate.label(),
                            http_attempts: budget.http_attempts_used(),
                            tokens_in: reply.tokens_in,
                            tokens_out: reply.tokens_out,
                        }));
                    }
                    Some((None, reply)) => {
                        let error = AiError::SchemaInvalid;
                        self.finalize_invocation(
                            invocation_id,
                            Some(&error),
                            reply.tokens_in,
                            reply.tokens_out,
                            elapsed,
                        )
                        .await?;
                        last_error = error;
                        if attempt == 0 && budget.can_attempt() {
                            attempt_request = repair_request(request, &reply.text);
                        } else {
                            break;
                        }
                    }
                    None => {
                        let transport_error = reply.err().unwrap_or(AiError::Unsupported);
                        let error = match transport_error {
                            AiError::Provider(status) => AiError::from_status(status),
                            ref other => other.clone(),
                        };
                        self.finalize_invocation(invocation_id, Some(&error), None, None, elapsed)
                            .await?;
                        if error == AiError::Auth {
                            mark_connection_invalid(self.workspace_id, candidate.connection_id).await?;
                        }
                        let falls_back = error.falls_back();
                        last_error = error;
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
                                AiError::Unreachable | AiError::RateLimited | AiError::Provider(500..=599) => {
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
        Ok(Err(last_error))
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
        let candidates = self.chain(task, &[capability]).await?;
        if candidates.is_empty() {
            return Ok(Err(AiError::Unconfigured(capability.as_str())));
        }

        let mut last_error = AiError::Unconfigured(capability.as_str());
        for candidate in &candidates {
            let mut attempt_request = request.clone();
            for attempt in 0..2 {
                if self.out_of_time() {
                    return Ok(Err(AiError::Timeout));
                }
                let invocation_id = match self.reserve(task, capability, candidate).await? {
                    usage::ReservationOutcome::Rejected(_) => return Ok(Err(AiError::Budget)),
                    usage::ReservationOutcome::Reserved(invocation_id) => invocation_id,
                };

                let started = Instant::now();
                let reply = self.before_deadline(self.call(candidate, &attempt_request)).await?;
                let elapsed = i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX);
                let parsed = reply.as_ref().ok().map(|reply| (parse(reply), reply));

                match parsed {
                    Some((Some(value), reply)) => {
                        self.finalize_invocation(invocation_id, None, reply.tokens_in, reply.tokens_out, elapsed)
                            .await?;
                        return Ok(Ok(AiOutcome {
                            value,
                            invocation_id,
                            model_label: candidate.label(),
                        }));
                    }
                    Some((None, reply)) => {
                        let error = AiError::SchemaInvalid;
                        self.finalize_invocation(
                            invocation_id,
                            Some(&error),
                            reply.tokens_in,
                            reply.tokens_out,
                            elapsed,
                        )
                        .await?;
                        last_error = error;
                        if attempt == 0 {
                            attempt_request = repair_request(request, &reply.text);
                        }
                    }
                    None => {
                        let error = reply.err().unwrap_or(AiError::Unsupported);
                        self.finalize_invocation(invocation_id, Some(&error), None, None, elapsed)
                            .await?;
                        if error == AiError::Auth {
                            mark_connection_invalid(self.workspace_id, candidate.connection_id).await?;
                        }
                        let falls_back = error.falls_back();
                        last_error = error;
                        if !falls_back {
                            return Ok(Err(last_error));
                        }
                        break;
                    }
                }
            }
        }
        Ok(Err(last_error))
    }

    /// Runs typed System One questions on a native decision provider. Providers without a
    /// System One endpoint fall through the chain as unsupported.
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
        let candidates = self.chain(task, &required).await?;
        if candidates.is_empty() {
            return Ok(Err(AiError::Unconfigured(capability.as_str())));
        }

        let mut last_error = AiError::Unconfigured(capability.as_str());
        for candidate in &candidates {
            if self.out_of_time() {
                return Ok(Err(AiError::Timeout));
            }
            let invocation_id = match self.reserve(task, capability, candidate).await? {
                usage::ReservationOutcome::Rejected(_) => return Ok(Err(AiError::Budget)),
                usage::ReservationOutcome::Reserved(invocation_id) => invocation_id,
            };

            let started = Instant::now();
            let reply = self.before_deadline(self.call_decision(candidate, request)).await?;
            let elapsed = i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX);
            match reply {
                Ok(reply) => {
                    if !providers::decision_answers_match(request, &reply.response) {
                        let error = AiError::SchemaInvalid;
                        self.finalize_invocation(
                            invocation_id,
                            Some(&error),
                            reply.tokens_in,
                            reply.tokens_out,
                            elapsed,
                        )
                        .await?;
                        last_error = error;
                        continue;
                    }
                    self.finalize_invocation(invocation_id, None, reply.tokens_in, reply.tokens_out, elapsed)
                        .await?;
                    return Ok(Ok(AiOutcome {
                        value: reply.response,
                        invocation_id,
                        model_label: candidate.label(),
                    }));
                }
                Err(error) => {
                    self.finalize_invocation(invocation_id, Some(&error), None, None, elapsed)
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
        Ok(Err(last_error))
    }

    async fn call(
        &self,
        candidate: &CandidateRow,
        request: &AiRequest,
    ) -> laravel::Result<Result<ProviderReply, AiError>> {
        self.call_with_budget(candidate, request, None).await
    }

    async fn call_with_budget(
        &self,
        candidate: &CandidateRow,
        request: &AiRequest,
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
        let Ok(api_key) = laravel::crypt::decrypt_string(&candidate.api_key_encrypted) else {
            return Ok(Err(AiError::Auth));
        };
        let target = ProviderTarget {
            kind,
            base_url,
            api_key: &api_key,
            model_id: &candidate.model_id,
            supports_json_schema: candidate.supports_json_schema,
            max_http_attempts: budget.map_or(3, RequestBudget::max_http_attempts),
            budget,
        };
        Ok(providers::complete(&target, request).await)
    }

    async fn call_decision(
        &self,
        candidate: &CandidateRow,
        request: &DecisionRequest,
    ) -> laravel::Result<Result<ProviderDecisionReply, AiError>> {
        let Some(kind) = AiProviderKind::parse(&candidate.kind) else {
            return Ok(Err(AiError::Unsupported));
        };
        let base_url = candidate
            .base_url
            .as_deref()
            .or(kind.default_base_url())
            .unwrap_or_default();
        let Ok(api_key) = laravel::crypt::decrypt_string(&candidate.api_key_encrypted) else {
            return Ok(Err(AiError::Auth));
        };
        let target = ProviderTarget {
            kind,
            base_url,
            api_key: &api_key,
            model_id: &candidate.model_id,
            supports_json_schema: candidate.supports_json_schema,
            max_http_attempts: 3,
            budget: None,
        };
        Ok(providers::decide(&target, request).await)
    }

    /// The task override's usable models if one exists and yields at least one usable candidate
    /// for `capabilities`, else the capability default's usable models, in order.
    async fn chain(&self, task: AiTask, capabilities: &[AiCapability]) -> laravel::Result<Vec<CandidateRow>> {
        let Some(capability) = capabilities.first().copied() else {
            return Ok(Vec::new());
        };
        let workspace_id = self.workspace_id;
        let task_name = task.name.to_string();
        let capability_name = capability.as_str().to_string();
        let chains: Vec<Vec<Uuid>> = with_admin_context(async move || {
            let rows: Vec<ChainRow> = db::query!(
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
            Ok(rows.into_iter().map(|row| row.model_ids.0).collect())
        })
        .await?;

        for model_ids in chains {
            if model_ids.is_empty() {
                continue;
            }
            let ids_json = serde_json::to_string(&model_ids).map_err(|e| laravel::Error::msg(e.to_string()))?;
            let rows: Vec<CandidateRow> = with_admin_context(async move || {
                db::query!(
                    "SELECT m.id AS model_row_id, m.model_id, m.display_name AS model_name, m.capabilities,
                            m.enabled, c.id AS connection_id, c.label AS connection_label, c.kind, c.base_url,
                            c.api_key_encrypted, c.supports_json_schema, c.revoked_at
                     FROM ai_models m
                     INNER JOIN ai_connections c
                         ON c.workspace_id = m.workspace_id AND c.id = m.connection_id
                     WHERE m.workspace_id = {workspace_id}
                       AND {ids_json}::jsonb @> jsonb_build_array(m.id::text)"
                )
                .select_as()
                .await
            })
            .await?;

            let mut ordered: Vec<CandidateRow> = Vec::new();
            let mut rows = rows;
            for id in model_ids {
                if let Some(index) = rows.iter().position(|row| row.model_row_id == id) {
                    let row = rows.swap_remove(index);
                    if row.usable_for(capabilities) {
                        ordered.push(row);
                    }
                }
            }
            if !ordered.is_empty() {
                return Ok(ordered);
            }
        }
        Ok(Vec::new())
    }

    async fn reserve(
        &self,
        task: AiTask,
        capability: AiCapability,
        candidate: &CandidateRow,
    ) -> laravel::Result<usage::ReservationOutcome> {
        usage::reserve(usage::Reservation {
            workspace_id: self.workspace_id,
            user_id: self.user_id,
            task: task.name,
            capability: capability.as_str(),
            connection_id: Some(candidate.connection_id),
            model_id: Some(candidate.model_row_id),
        })
        .await
    }

    async fn finalize_invocation(
        &self,
        invocation_id: Uuid,
        error: Option<&AiError>,
        tokens_in: Option<i32>,
        tokens_out: Option<i32>,
        latency_ms: i32,
    ) -> laravel::Result<Uuid> {
        usage::finalize(usage::Finalization {
            invocation_id,
            workspace_id: self.workspace_id,
            error,
            tokens_in,
            tokens_out,
            latency_ms,
        })
        .await
    }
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
