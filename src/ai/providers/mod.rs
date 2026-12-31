mod anthropic;
mod decisions;
mod gemini;
mod model_names;
mod openai;
mod subq;
mod systemone;

pub(crate) use systemone::validate_base_url as validate_systemone_base_url;

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use laravel::config::app::Environment;
use laravel::db;
use laravel::http::client::{self, PendingRequest, Response, StreamedResponse};
use laravel::str::Uuid;
use laravel::stream::StreamExt;

use typesafe_sdk::SystemOneResponse;

use crate::ai::decision::DecisionRequest;
use crate::ai::errors::AiError;
use crate::ai::request::{AiRequest, AiToolCall};
use crate::ai::usage;
use crate::http::outbound::{ParsedOutboundUrl, pin_to_checked_addrs, validate_outbound_url, verify_outbound_target};
use crate::models::{AiCapability, AiProviderKind};

/// Shared wall-clock deadline and total HTTP attempt cap enforced across
/// transport retries, native-schema fallback, JSON repair, and model fallback.
#[derive(Clone, Debug)]
pub struct RequestBudget {
    inner: Arc<RequestBudgetInner>,
    /// Whether a send that is told to try again later waits before it returns.
    waits_for_retry: bool,
}

#[derive(Debug)]
struct RequestBudgetInner {
    max_http_attempts: u32,
    http_attempts: AtomicU32,
    deadline: Instant,
}

impl RequestBudget {
    pub fn new(max_http_attempts: u32, deadline: Duration) -> Self {
        Self {
            inner: Arc::new(RequestBudgetInner {
                max_http_attempts,
                http_attempts: AtomicU32::new(0),
                deadline: Instant::now() + deadline,
            }),
            waits_for_retry: true,
        }
    }

    /// The same budget for a send whose next attempt goes to another model.
    pub(crate) fn without_retry_wait(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            waits_for_retry: false,
        }
    }

    pub fn max_http_attempts(&self) -> u32 {
        self.inner.max_http_attempts
    }

    pub fn http_attempts_used(&self) -> u32 {
        self.inner.http_attempts.load(Ordering::Acquire)
    }

    pub fn remaining_http_attempts(&self) -> u32 {
        self.inner.max_http_attempts.saturating_sub(self.http_attempts_used())
    }

    pub fn remaining_time(&self) -> Option<Duration> {
        let now = Instant::now();
        (now < self.inner.deadline).then(|| self.inner.deadline.saturating_duration_since(now))
    }

    pub fn can_attempt(&self) -> bool {
        self.remaining_http_attempts() > 0 && self.remaining_time().is_some()
    }

    pub(crate) fn try_consume_http_attempt(&self) -> Result<Duration, AiError> {
        let Some(remaining) = self.remaining_time() else {
            return Err(AiError::Timeout);
        };
        let mut current = self.inner.http_attempts.load(Ordering::Acquire);
        loop {
            if current >= self.inner.max_http_attempts {
                return Err(AiError::Timeout);
            }
            match self.inner.http_attempts.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Ok(remaining),
                Err(observed) => current = observed,
            }
        }
    }
}

/// Counts the HTTP requests of one call, and stops it at what is left of the monthly request cap.
/// Clones share the count, so it is still there when the call is dropped at its deadline.
#[derive(Clone, Debug, Default)]
pub struct HttpAttempts {
    sent: Arc<AtomicU32>,
    free: Arc<AtomicU32>,
    limit: Option<u32>,
    call: Option<ReservedCall>,
}

/// The reservation that the requests of a call count for. It has room for one request that may cost money, and
/// for each one that was added later.
#[derive(Clone, Debug)]
struct ReservedCall {
    workspace_id: Uuid,
    invocation_id: Uuid,
    added: Arc<AtomicU32>,
}

impl HttpAttempts {
    pub fn for_call(workspace_id: Uuid, invocation_id: Uuid, limit: Option<u32>) -> Self {
        Self {
            limit,
            call: Some(ReservedCall {
                workspace_id,
                invocation_id,
                added: Arc::default(),
            }),
            ..Self::default()
        }
    }

    /// Makes sure that the day has room for the next request when an earlier one may cost money.
    async fn make_room(&self) -> Result<(), AiError> {
        let Some(call) = &self.call else {
            return Ok(());
        };
        if self.billable() <= call.added.load(Ordering::Acquire) {
            return Ok(());
        }
        usage::reserve_resend(call.workspace_id, call.invocation_id)
            .await
            .unwrap_or_else(|error| {
                laravel::report(error);
                Err(AiError::Timeout)
            })?;
        call.added.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    pub fn sent(&self) -> u32 {
        self.sent.load(Ordering::Acquire)
    }

    /// The requests that may cost money. A request that is still open when the call is dropped is one of them.
    pub fn billable(&self) -> u32 {
        self.sent().saturating_sub(self.free.load(Ordering::Acquire))
    }

    fn record_failure(&self, error: &client::Error) {
        if costs_nothing(error) {
            self.record_free();
        }
    }

    fn record_free(&self) {
        self.free.fetch_add(1, Ordering::AcqRel);
    }

    fn may_send(&self) -> bool {
        self.limit.is_none_or(|limit| self.sent() < limit)
    }

    fn record(&self) {
        self.sent.fetch_add(1, Ordering::AcqRel);
    }
}

/// Whether a provider that answers with this status clearly refused the request.
fn refuses_for_free(status: u16) -> bool {
    matches!(status, 400..=407 | 409..=499 | 503 | 529)
}

/// Whether the provider clearly refused the request or never got it. After any other failure the work may be done
/// and paid for on the other side.
fn costs_nothing(error: &client::Error) -> bool {
    match error {
        client::Error::Status(response) => refuses_for_free(response.status().as_u16()),
        client::Error::Invalid(_) => true,
        client::Error::Connection(error) => match error.source() {
            Some(source) => source
                .downcast_ref::<client::reqwest::Error>()
                .is_some_and(client::reqwest::Error::is_connect),
            None => !error.is_timeout(),
        },
        _ => false,
    }
}

/// Everything an adapter needs for one call. The caller decrypts the key before the call.
pub struct ProviderTarget<'a> {
    pub kind: AiProviderKind,
    pub base_url: &'a str,
    pub api_key: &'a str,
    pub model_id: &'a str,
    pub supports_json_schema: bool,
    /// Maximum HTTP attempts inside one logical provider call, including the first.
    pub max_http_attempts: u32,
    /// Optional shared attempt + deadline budget across retries, schema fallback, repair, and model fallback.
    pub budget: Option<&'a RequestBudget>,
    pub attempts: HttpAttempts,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProviderReply {
    pub text: String,
    pub tokens_in: Option<i32>,
    pub tokens_out: Option<i32>,
    pub tool_calls: Vec<AiToolCall>,
    /// Whether the provider reported that output stopped at the token limit.
    pub truncated: bool,
    /// Whether the model declined to answer, or a safety filter stopped the request or the reply.
    pub refused: bool,
}

#[derive(Clone, Debug)]
pub struct ProviderDecisionReply {
    pub response: SystemOneResponse,
    pub tokens_in: Option<i32>,
    pub tokens_out: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderModel {
    pub id: String,
    pub display_name: Option<String>,
    /// Capabilities the provider advertises. They are only shown as hints: the user declares capabilities.
    pub capability_hints: Vec<AiCapability>,
}

/// How much of one model's reply is read before the call fails.
pub(crate) const MAX_REPLY_BYTES: usize = 1024 * 1024;
/// How much of a provider's model list is read before the call fails.
pub(crate) const MAX_MODEL_LIST_BYTES: usize = 2 * 1024 * 1024;
const MAX_LISTED_MODELS: usize = 2000;
/// How many commas and opening brackets a reply may have. Every JSON value comes after one of them,
/// so this limits how many values a reply is parsed into.
const MAX_REPLY_SEPARATORS: usize = 100_000;

/// Minimum completion token budget for models that think by default and charge
/// internal thinking tokens against `max_tokens` / `max_completion_tokens`.
pub const REASONING_MIN_MAX_TOKENS: u32 = 2048;

/// Returns true for models that always perform internal chain-of-thought reasoning
/// (such as SubQ Savant and OpenAI o1/o3/o4/gpt-5/gpt-6 reasoning families) and count
/// reasoning tokens against the completion token cap.
pub fn is_reasoning_model(kind: AiProviderKind, model_id: &str) -> bool {
    let id = model_id.to_ascii_lowercase();
    match kind {
        AiProviderKind::SubQ => id.starts_with("subq-savant"),
        AiProviderKind::OpenAi | AiProviderKind::OpenAiCompatible => {
            ["o1", "o3", "o4", "gpt-5", "gpt-6"]
                .iter()
                .any(|family| model_names::in_family(&id, family))
                && !id.starts_with("gpt-5-chat")
        }
        _ => false,
    }
}

/// Returns true for models that think before they answer unless a request turns it off, and count
/// that thinking against its token limit. This says nothing about how long they take:
/// `is_reasoning_model` names the slower families.
pub fn thinks_by_default(kind: AiProviderKind, model_id: &str) -> bool {
    let id = model_id.to_ascii_lowercase();
    match kind {
        AiProviderKind::Anthropic => anthropic::is_claude_5_or_newer(&id),
        AiProviderKind::Gemini => gemini::is_gemini_2_5_or_newer(&id),
        // Routers put the vendor in front, as in `openai/gpt-5-mini`.
        AiProviderKind::OpenAiCompatible => {
            is_reasoning_model(kind, id.split_once('/').map_or(&id, |(_, model)| model))
        }
        _ => is_reasoning_model(kind, &id),
    }
}

/// The most tokens that a picture of this size counts as, or `None` when the provider counts by model.
pub(crate) fn picture_tokens(kind: AiProviderKind, (width, height): (u32, u32)) -> Option<usize> {
    let squares = |edge: u32| width.div_ceil(edge) as usize * height.div_ceil(edge) as usize;
    match kind {
        // One token for each square of 28 pixels.
        AiProviderKind::Anthropic => Some(squares(28)),
        // Models up to 2.5 count 258 for each square of 768 pixels, newer ones 1,120 for a picture.
        AiProviderKind::Gemini => Some((squares(768) * 258).max(1_120)),
        _ => None,
    }
}

/// The token limit a request for `max_tokens` gets: a model that thinks first needs room for it.
pub(crate) fn output_limit(kind: AiProviderKind, model_id: &str, max_tokens: u32) -> u32 {
    if thinks_by_default(kind, model_id) {
        max_tokens.max(REASONING_MIN_MAX_TOKENS)
    } else {
        max_tokens
    }
}

pub(crate) fn prepare_reasoning_request(target: &ProviderTarget<'_>, request: &AiRequest) -> Option<AiRequest> {
    if !thinks_by_default(target.kind, target.model_id) {
        return None;
    }
    let mut adjusted = request.clone();
    let mut changed = false;
    // Reasoning models default to higher thinking budgets, which can exhaust bounded deadlines.
    if target.budget.is_some() && adjusted.reasoning_effort.is_none() {
        adjusted = adjusted.reasoning_effort("low");
        changed = true;
    }
    // Thinking tokens are charged against max_tokens / max_completion_tokens, so a small cap would
    // cut off structured JSON.
    let limit = output_limit(target.kind, target.model_id, request.max_tokens);
    if adjusted.max_tokens < limit {
        adjusted = adjusted.max_tokens(limit);
        changed = true;
    }
    changed.then_some(adjusted)
}

/// Whether calls to this model can do the work of `capability` at all, whatever an admin declares.
pub fn serves(kind: AiProviderKind, model_id: &str, capability: AiCapability) -> bool {
    let only_decides = match kind {
        AiProviderKind::SubQ => subq::is_snap(model_id),
        AiProviderKind::SystemOneCompatible => true,
        AiProviderKind::Gemini => model_names::gemini_decides(model_id),
        _ => false,
    };
    match capability {
        AiCapability::Decision => {
            only_decides || (kind == AiProviderKind::OpenAi && model_names::openai_decides(model_id))
        }
        AiCapability::Text | AiCapability::Vision => !only_decides && kind != AiProviderKind::Classifier,
        AiCapability::ImageGeneration | AiCapability::Embeddings => true,
    }
}

pub async fn complete(target: &ProviderTarget<'_>, request: &AiRequest) -> Result<ProviderReply, AiError> {
    let adjusted = prepare_reasoning_request(target, request);
    let request = adjusted.as_ref().unwrap_or(request);
    match target.kind {
        AiProviderKind::OpenAi | AiProviderKind::OpenAiCompatible => openai::complete(target, request).await,
        AiProviderKind::Anthropic => anthropic::complete(target, request).await,
        AiProviderKind::Gemini => gemini::complete(target, request).await,
        AiProviderKind::SubQ => subq::complete(target, request).await,
        AiProviderKind::SystemOneCompatible | AiProviderKind::Classifier => Err(AiError::Unsupported),
    }
}

pub(crate) fn decision_answers_match(request: &DecisionRequest, response: &SystemOneResponse) -> bool {
    systemone::answers_match(request, response)
}

pub async fn decide(target: &ProviderTarget<'_>, request: &DecisionRequest) -> Result<ProviderDecisionReply, AiError> {
    match target.kind {
        AiProviderKind::SubQ => subq::decide(target, request).await,
        AiProviderKind::SystemOneCompatible => systemone::decide(target, request).await,
        AiProviderKind::Gemini => decisions::gemini(target, request).await,
        AiProviderKind::OpenAi => decisions::openai(target, request).await,
        _ => Err(AiError::Unsupported),
    }
}

pub async fn list_models(target: &ProviderTarget<'_>) -> Result<Vec<ProviderModel>, AiError> {
    let mut models = match target.kind {
        AiProviderKind::OpenAi | AiProviderKind::OpenAiCompatible => openai::list_models(target).await,
        AiProviderKind::Anthropic => anthropic::list_models(target).await,
        AiProviderKind::Gemini => gemini::list_models(target).await,
        AiProviderKind::SubQ => subq::list_models(target).await,
        AiProviderKind::SystemOneCompatible => systemone::list_models(target).await,
        AiProviderKind::Classifier => Ok(Vec::new()),
    }?;
    models.truncate(MAX_LISTED_MODELS);
    Ok(models)
}

/// User-supplied base URLs are re-checked on every call so a DNS change cannot point them inward.
async fn guard_base_url(target: &ProviderTarget<'_>) -> Result<Option<ParsedOutboundUrl>, AiError> {
    if !target.kind.requires_base_url() {
        return Ok(None);
    }
    let env = &laravel::config().app.env;
    let allow_local = env.is_local();
    let checked = if matches!(env, Environment::Testing) {
        validate_outbound_url(target.base_url, allow_local)
    } else {
        verify_outbound_target(target.base_url, allow_local).await
    };
    checked.map(Some).map_err(|err| AiError::BlockedUrl(err.to_string()))
}

pub(crate) fn endpoint(target: &ProviderTarget<'_>, path: &str) -> String {
    format!(
        "{}/{}",
        target.base_url.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

fn retry_after_delay(value: &str) -> Option<Duration> {
    let value = value.trim();
    if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Some(Duration::from_secs(value.parse().unwrap_or(u64::MAX)));
    }
    let date = laravel::time::fmt::rfc2822::DateTimeParser::new()
        .parse_timestamp(value)
        .ok()?;
    Some(Duration::try_from(date.duration_since(laravel::now().timestamp())).unwrap_or_default())
}

/// How long a request waits before it is sent again. The wait doubles after each failure without a reply.
const RESEND_WAIT: Duration = Duration::from_millis(250);

/// How long to wait before the request is sent again after its `failures`th failure, or `None` when that would
/// not help.
fn resend_wait(error: &client::Error, failures: u32) -> Option<Duration> {
    let wait = RESEND_WAIT * 2_u32.saturating_pow(failures - 1);
    match error {
        client::Error::Connection(_) => Some(wait),
        client::Error::Status(response) => match response.status().as_u16() {
            429 | 503 => {
                let asked = response.header("retry-after").and_then(retry_after_delay);
                Some(asked.unwrap_or_default().max(wait))
            }
            500.. => Some(wait),
            _ => None,
        },
        _ => None,
    }
}

/// Sends with retries on connection failures, 429 and 5xx (honouring `Retry-After`) and on replies
/// that break off, reads at most `max_bytes` of the reply, and maps any failure to an `AiError`
/// without echoing the response body, which may contain the key.
pub(crate) async fn send(
    target: &ProviderTarget<'_>,
    request: PendingRequest,
    timeout: std::time::Duration,
    max_bytes: usize,
) -> Result<Vec<u8>, AiError> {
    // The reply can take minutes, and an open transaction would keep its locks for that long.
    if matches!(db::in_transaction(), Ok(true)) {
        laravel::report(laravel::Error::msg(
            "an AI provider call was refused because a database transaction is open",
        ));
        return Err(AiError::InTransaction);
    }
    let request = match guard_base_url(target).await? {
        Some(checked) => pin_to_checked_addrs(request, &checked),
        None => request,
    };
    if !target.attempts.may_send() {
        return Err(AiError::RequestCap);
    }
    // Bounded retries belong to the gateway, which reserves a call for each send.
    let (max_attempts, timeout, limit) = if let Some(budget) = target.budget {
        let limit = timeout.min(budget.try_consume_http_attempt()?);
        (1, limit, limit)
    } else {
        (target.max_http_attempts, timeout, timeout * 2)
    };
    let request = request.timeout(timeout).ensure_successful();
    // The client's timeout limits each wait for more of a streamed reply, not the whole of it.
    let deadline = Instant::now() + limit;
    let exchange = tokio::time::timeout_at(deadline.into(), async {
        let mut failures = 0;
        let mut failed = None;
        loop {
            // The provider was asked, so its error stays the answer when the day has no room to ask it again.
            if let Err(error) = target.attempts.make_room().await {
                return failed.unwrap_or(Ok(Err(error)));
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            target.attempts.record();
            let outcome = match request.clone().total_timeout(remaining).stream().await {
                Ok(response) => Ok(read_body(response, max_bytes).await),
                Err(error) => Err(error),
            };
            failures += 1;
            let wait = match &outcome {
                Ok(Err(AiError::Unreachable | AiError::Timeout)) => Some(RESEND_WAIT),
                Ok(_) => None,
                Err(error) => {
                    target.attempts.record_failure(error);
                    resend_wait(error, failures)
                }
            };
            match wait {
                Some(wait)
                    if failures < max_attempts
                        && target.attempts.may_send()
                        && Instant::now().checked_add(wait).is_some_and(|next| next < deadline) =>
                {
                    failed = Some(outcome);
                    tokio::time::sleep(wait).await;
                }
                _ => return outcome,
            }
        }
    });
    match exchange.await.map_err(|_| AiError::Timeout)? {
        Ok(body) => body,
        Err(client::Error::Status(response)) => Err(failure(target, &response).await),
        Err(error) => Err(AiError::from_client(error)),
    }
}

async fn read_body(response: StreamedResponse, max_bytes: usize) -> Result<Vec<u8>, AiError> {
    let announced = response
        .header("content-length")
        .and_then(|length| length.parse::<usize>().ok());
    if announced.is_some_and(|length| length > max_bytes) {
        return Err(AiError::SchemaInvalid);
    }
    let mut body = Vec::new();
    let mut chunks = response.chunks();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(AiError::from_client)?;
        if body.len() + chunk.len() > max_bytes {
            return Err(AiError::SchemaInvalid);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// The error for a failure status, after the wait that the provider asked of a budgeted call.
async fn failure(target: &ProviderTarget<'_>, response: &Response) -> AiError {
    let status = response.status().as_u16();
    if let Some(budget) = target.budget
        && budget.waits_for_retry
        && matches!(status, 429 | 503)
        && let Some(delay) = response.headers().get("retry-after")
        && budget.can_attempt()
    {
        let wait = delay.to_str().ok().and_then(retry_after_delay);
        let Some(wait) = wait.filter(|d| budget.remaining_time().is_some_and(|left| *d < left)) else {
            return AiError::Timeout;
        };
        tokio::time::sleep(wait).await;
    }
    if target.kind == AiProviderKind::Gemini && status == 400 && names_a_bad_key(response) {
        return AiError::Auth;
    }
    if target.kind == AiProviderKind::Gemini && status == 400 && names_a_safety_block(response) {
        return AiError::Refused;
    }
    status_error(target, status)
}

pub(crate) fn status_error(target: &ProviderTarget<'_>, status: u16) -> AiError {
    // Preserve the transient HTTP status until the gateway decides whether to retry.
    if target.budget.is_some() && status == 504 {
        return AiError::Provider(504);
    }
    AiError::from_status(status)
}

/// Google answers a wrong API key with a 400 whose error details give the reason.
fn names_a_bad_key(response: &Response) -> bool {
    response.json::<serde_json::Value>().is_ok_and(|body| {
        body["error"]["details"]
            .as_array()
            .is_some_and(|details| details.iter().any(|detail| detail["reason"] == "API_KEY_INVALID"))
    })
}

/// Google's Decisions API answers input that its safety filters block with a 400.
fn names_a_safety_block(response: &Response) -> bool {
    response.json::<serde_json::Value>().is_ok_and(|body| {
        matches!(
            body["error"]["code"].as_str(),
            Some("safety" | "prohibited_content" | "blocklist" | "image_safety" | "content_blocked")
        )
    })
}

pub(crate) fn json_body(body: &[u8]) -> Result<serde_json::Value, AiError> {
    let separators = body.iter().filter(|byte| matches!(byte, b',' | b'[' | b'{')).count();
    if separators > MAX_REPLY_SEPARATORS {
        return Err(AiError::SchemaInvalid);
    }
    serde_json::from_slice(body).map_err(|_| AiError::SchemaInvalid)
}

/// The count that the provider reports, if it does. A count below 0 breaks the whole reply, because it would
/// lower what the workspace has used.
pub(crate) fn token_count(value: &serde_json::Value) -> Result<Option<i32>, AiError> {
    match value.as_i64() {
        Some(count) if count < 0 => Err(AiError::SchemaInvalid),
        count => Ok(count.and_then(|count| i32::try_from(count).ok())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_counts_by_its_size_when_the_provider_says_how() {
        let page = (1_545, 2_000);
        assert_eq!(picture_tokens(AiProviderKind::Anthropic, page), Some(56 * 72));
        assert_eq!(picture_tokens(AiProviderKind::Gemini, page), Some(9 * 258));
        assert_eq!(picture_tokens(AiProviderKind::Gemini, (300, 300)), Some(1_120));
        assert_eq!(picture_tokens(AiProviderKind::OpenAi, page), None);
    }
}
