use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use laravel::{
    config::app::Environment,
    db::{self, Json as DbJson},
    str::{self, Uuid},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::approval::{ApprovalGate, Review};
use super::codemode_query::QueryPlan;
use super::periods::{Calendar, MAX_DAYS, Period, Range, prior_range};
use super::plan::{
    PlanningCatalog, RouteDecision, ScopeBinding, ScopeChoice, TURN_TIME_LIMIT, TurnInput, ValidatedPlan,
    plan_codemode_query, plan_question, route_books_turn, validate_model_plan,
};
use super::tmp::{
    Approval, Effect, EvidenceKind, InvocationGate, Operation, OutputMode, Registry, Risk, books_registry,
    check_invocation_gate,
};
use super::tokens::{Binding, Candidate, Lookup, Resolution, Resolver, Token, TokenResolver, check_range_count};
use crate::accounting::{CategoryActivityService, LedgerReadService, ReportService, period_label};
use crate::config::services::Assistant;
use crate::models::WorkspaceRole;
use crate::tenancy::{CurrentWorkspace, WorkspaceContext, with_workspace_context};

const ACCOUNT: &str = "ledger.account_activity";
const CATEGORY: &str = "accounts.category_activity";
const PROFIT_AND_LOSS: &str = "reports.profit_and_loss";
const LARGEST_EXPENSE: &str = "ledger.largest_expense";
const LARGEST_JOURNAL: &str = "ledger.largest_journal";
const COMPARE: &str = "analysis.compare";
const BREAKDOWN: &str = "analysis.breakdown";
const EXC_STATEMENT_LINES: &str = "exceptions.statement_lines";
const EXC_DUPLICATES: &str = "exceptions.duplicates";
const EXC_STAGED_MISSING: &str = "exceptions.staged_missing";
const EXC_STALE_PROPOSALS: &str = "exceptions.stale_proposals";
const CODEMODE_QUERY: &str = "codemode.query";
const BREAKDOWN_TOP_N: usize = 5;
const TTL: i64 = 300;
const MAX_ACTIONS: usize = 4;
const MAX_OPERATION_CHARS: usize = 100;
const MAX_FIELDS_BYTES: usize = 4096;
const MAX_VERSION_CHARS: usize = 128;
const MAX_WORKFLOW_STEPS: usize = 4;
const WORKFLOW_LATENCY_CAP_MS: u128 = 10_000;
pub type Fields = BTreeMap<String, Value>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Action {
    operation: String,
    metric_version: u32,
    fields: Fields,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum StepOutput {
    Scope,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StepBinding {
    from_step: usize,
    output: StepOutput,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkflowStep {
    operation: String,
    metric_version: u32,
    #[serde(default)]
    fields: Fields,
    #[serde(default)]
    bind: BTreeMap<String, StepBinding>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    version: u8,
    thread: Uuid,
    turn: Uuid,
    message: Message,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ViewHint {
    #[serde(default)]
    account: Option<Uuid>,
    #[serde(default)]
    category: Option<Uuid>,
    #[serde(default)]
    period: Option<Period>,
    #[serde(default)]
    version: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Message {
    Operation(Action),
    Batch {
        actions: Vec<Action>,
    },
    Workflow {
        steps: Vec<WorkflowStep>,
    },
    Resume {
        draft: Uuid,
        fields: Fields,
    },
    FollowUp {
        scope: Uuid,
    },
    Dismiss {
        draft: Uuid,
    },
    Approve {
        action_id: Uuid,
        nonce: String,
    },
    Revoke {
        action_id: Uuid,
        nonce: String,
    },
    Cancel,
    Question {
        question: String,
        #[serde(default)]
        view: Option<ViewHint>,
        #[serde(default)]
        scope: Option<Uuid>,
    },
}

fn pilot() -> bool {
    let config = laravel::config();
    matches!(config.app.env, Environment::Testing)
        || (config.app.env.is_local() && config.section::<Assistant>().activity_pilot)
}

// The v1 catalog stays preview-only. Only these parity-tested handlers have a
// local test projection. Production requires separate, reviewed release evidence.
pub(crate) fn eligible_operation(op: &Operation, role: WorkspaceRole, local: bool) -> Option<Operation> {
    if !supported_read(op) || op.risk != Risk::Low || op.approval != Approval::NotRequired {
        return None;
    }
    let mut op = op.clone();
    if local && op.preview_only && !op.verified && !op.enabled && op.evidence.is_empty() {
        op.preview_only = false;
        op.verified = true;
        op.enabled = true;
        op.evidence.push(EvidenceKind::ParityTest);
    }
    (check_invocation_gate(&op, role) == InvocationGate::Allowed
        && op.evidence.contains(&EvidenceKind::ParityTest)
        && (local || op.evidence.contains(&EvidenceKind::HumanReview)))
    .then_some(op)
}

fn supported_read(op: &Operation) -> bool {
    let expected_mode = match op.id.as_str() {
        ACCOUNT | CATEGORY | PROFIT_AND_LOSS => OutputMode::MetricCard,
        LARGEST_EXPENSE | LARGEST_JOURNAL => OutputMode::RankingCard,
        COMPARE => OutputMode::ComparisonCard,
        BREAKDOWN => OutputMode::BreakdownCard,
        EXC_STATEMENT_LINES | EXC_DUPLICATES | EXC_STAGED_MISSING | EXC_STALE_PROPOSALS => OutputMode::ExceptionsCard,
        CODEMODE_QUERY => OutputMode::JsonProjection,
        _ => return false,
    };
    let evidence_ok = if matches!(expected_mode, OutputMode::ExceptionsCard | OutputMode::JsonProjection) {
        op.output_policy.evidence.is_none()
    } else {
        op.output_policy.evidence == Some(OutputMode::JournalList)
    };
    op.metric_version == 1
        && op.effect == Effect::ReadOnly
        && op.output_policy.mode == expected_mode
        && evidence_ok
        && op.limits.max_days == Some(MAX_DAYS as u32)
        && (1..=10).contains(&op.limits.max_refs)
        && (1..=32768).contains(&op.limits.max_bytes)
}

// Never promote previews, include restricted reads in planning, or approve a batch.
fn reviewable(op: &Operation, role: WorkspaceRole) -> bool {
    pilot()
        && supported_read(op)
        && op.evidence.contains(&EvidenceKind::ParityTest)
        && op.evidence.contains(&EvidenceKind::HumanReview)
        && check_invocation_gate(op, role) == InvocationGate::ApprovalRequired
}

pub(crate) fn eligible_operations(role: WorkspaceRole, local: bool) -> Vec<Operation> {
    books_registry()
        .all()
        .iter()
        .filter_map(|op| eligible_operation(op, role, local))
        .collect()
}

pub fn catalog(role: WorkspaceRole) -> Vec<Value> {
    let local = pilot();
    eligible_operations(role, local)
        .into_iter()
        .map(|op|json!({"id":op.id,"metric_version":op.metric_version,"effect":op.effect,"evidence":op.evidence,"pilot":local}))
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Owner {
    workspace: Uuid,
    actor: i64,
    thread: Uuid,
    turn: Uuid,
    role: WorkspaceRole,
}

impl Owner {
    fn gate(self, registry: &Registry, action_id: Uuid) -> ApprovalGate<'_> {
        ApprovalGate {
            registry,
            workspace: self.workspace,
            actor: self.actor,
            role: self.role,
            thread: self.thread,
            turn: self.turn,
            action_id,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntentDraft {
    pub operation: String,
    pub metric_version: u32,
    pub fields: Fields,
    pub(crate) record_version: Option<String>,
}

impl IntentDraft {
    pub fn new(operation: String, metric_version: u32, fields: Fields) -> Self {
        Self {
            operation,
            metric_version,
            fields,
            record_version: None,
        }
    }

    fn from_action(action: Action) -> Option<Self> {
        let registry = books_registry();
        let key = action.operation.trim();
        let operation = if let Some(op) = registry.get(key) {
            op
        } else {
            let mut matches = registry.all().iter().filter(|op| {
                op.label.eq_ignore_ascii_case(key)
                    || op.slash.eq_ignore_ascii_case(key)
                    || op.intent.iter().any(|phrase| phrase.eq_ignore_ascii_case(key))
            });
            let only = matches.next()?;
            if matches.next().is_some() {
                return None;
            }
            only
        };
        Some(Self {
            operation: operation.id.clone(),
            metric_version: action.metric_version,
            fields: action.fields,
            record_version: None,
        })
    }
}

enum Purpose {
    Picker(Vec<String>),
    Scope,
    Review,
}

impl Purpose {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Picker(_) => "picker",
            Self::Scope => "scope",
            Self::Review => "review",
        }
    }

    fn missing_fields(&self) -> Vec<String> {
        match self {
            Self::Picker(missing) => missing.clone(),
            Self::Scope | Self::Review => Vec::new(),
        }
    }
}

const MAX_EPHEMERAL_REFS_PER_ACTOR: i64 = 128;

#[derive(db::FromRow)]
struct EphemeralRefRow {
    missing_fields: DbJson<Vec<String>>,
    draft: DbJson<IntentDraft>,
}

async fn mark_turn_cancelled_in_context(owner: Owner) -> laravel::Result<()> {
    let ws = owner.workspace;
    let actor = owner.actor;
    let thread = owner.thread;
    let turn = owner.turn;
    let now = laravel::now().timestamp();
    let expires_at = now + Duration::from_secs(TTL as u64);
    db::query!(
        "DELETE FROM assistant_cancelled_turns
         WHERE workspace_id = {ws} AND actor_id = {actor} AND expires_at <= {now}"
    )
    .delete()
    .await?;
    db::query!(
        "INSERT INTO assistant_cancelled_turns (workspace_id, actor_id, thread_id, turn_id, expires_at)
         VALUES ({ws}, {actor}, {thread}, {turn}, {expires_at})
         ON CONFLICT (workspace_id, actor_id, thread_id, turn_id)
         DO UPDATE SET expires_at = EXCLUDED.expires_at"
    )
    .insert()
    .await?;
    Ok(())
}

async fn mark_turn_cancelled(owner: Owner) -> laravel::Result<()> {
    with_workspace_context(owner.workspace, Some(owner.actor), owner.role, async move |_| {
        mark_turn_cancelled_in_context(owner).await
    })
    .await
}

async fn is_turn_cancelled_in_context(owner: Owner) -> laravel::Result<bool> {
    let ws = owner.workspace;
    let actor = owner.actor;
    let thread = owner.thread;
    let turn = owner.turn;
    let now = laravel::now().timestamp();
    let found: Option<i32> = db::query!(
        "SELECT 1 FROM assistant_cancelled_turns
         WHERE workspace_id = {ws}
           AND actor_id = {actor}
           AND thread_id = {thread}
           AND turn_id = {turn}
           AND expires_at > {now}"
    )
    .scalar()
    .await?;
    Ok(found.is_some())
}

async fn is_turn_cancelled(owner: Owner) -> laravel::Result<bool> {
    with_workspace_context(owner.workspace, Some(owner.actor), owner.role, async move |_| {
        is_turn_cancelled_in_context(owner).await
    })
    .await
}

async fn dismiss(id: Uuid, owner: Owner) -> laravel::Result<bool> {
    let ws = owner.workspace;
    let actor = owner.actor;
    let thread = owner.thread;
    let turn = owner.turn;
    let role = owner.role.as_str().to_owned();
    let now = laravel::now().timestamp();
    with_workspace_context(ws, Some(actor), owner.role, async move |_| {
        let deleted = db::query!(
            "DELETE FROM assistant_ephemeral_refs
             WHERE id = {id}
               AND workspace_id = {ws}
               AND actor_id = {actor}
               AND thread_id = {thread}
               AND turn_id = {turn}
               AND role = {role}
               AND purpose = 'picker'
               AND expires_at > {now}"
        )
        .delete()
        .await?;
        if deleted == 0 {
            return Ok(false);
        }
        mark_turn_cancelled_in_context(owner).await?;
        Ok(true)
    })
    .await
}

async fn peek_thread_scope_draft_in_context(id: Uuid, owner: Owner) -> laravel::Result<Option<IntentDraft>> {
    let ws = owner.workspace;
    let actor = owner.actor;
    let thread = owner.thread;
    let role = owner.role.as_str().to_owned();
    let now = laravel::now().timestamp();
    let draft: Option<DbJson<IntentDraft>> = db::query!(
        "SELECT draft FROM assistant_ephemeral_refs
         WHERE id = {id}
           AND workspace_id = {ws}
           AND actor_id = {actor}
           AND thread_id = {thread}
           AND role = {role}
           AND purpose = 'scope'
           AND expires_at > {now}"
    )
    .scalar()
    .await?;
    Ok(draft.map(|d| d.0))
}

async fn peek_thread_scope(id: Uuid, owner: Owner) -> laravel::Result<Option<(Fields, Option<String>)>> {
    let draft = with_workspace_context(owner.workspace, Some(owner.actor), owner.role, async move |_| {
        peek_thread_scope_draft_in_context(id, owner).await
    })
    .await?;
    Ok(draft.map(|d| (d.fields, d.record_version)))
}

async fn save_in_context(owner: Owner, draft: IntentDraft, purpose: Purpose) -> laravel::Result<Option<Uuid>> {
    let ws = owner.workspace;
    let actor = owner.actor;
    let thread = owner.thread;
    let turn = owner.turn;
    let role = owner.role.as_str().to_owned();
    let purpose_str = purpose.as_str().to_owned();
    let missing_fields = DbJson(purpose.missing_fields());
    let draft_json = DbJson(draft);
    let now = laravel::now().timestamp();
    let expires_at = now + Duration::from_secs(TTL as u64);
    let keep = MAX_EPHEMERAL_REFS_PER_ACTOR - 1;
    let id = str::uuid();

    db::query!(
        "DELETE FROM assistant_ephemeral_refs
         WHERE workspace_id = {ws} AND actor_id = {actor} AND expires_at <= {now}"
    )
    .delete()
    .await?;
    db::query!(
        "DELETE FROM assistant_ephemeral_refs
         WHERE id IN (
             SELECT id FROM assistant_ephemeral_refs
             WHERE workspace_id = {ws} AND actor_id = {actor}
             ORDER BY created_at DESC, id DESC
             OFFSET {keep}
         )"
    )
    .delete()
    .await?;
    db::query!(
        "INSERT INTO assistant_ephemeral_refs
            (id, workspace_id, actor_id, thread_id, turn_id, role, purpose, missing_fields, draft, expires_at)
         VALUES
            ({id}, {ws}, {actor}, {thread}, {turn}, {role}, {purpose_str}, {missing_fields}, {draft_json}, {expires_at})"
    )
    .insert()
    .await?;
    Ok(Some(id))
}

async fn save(owner: Owner, draft: IntentDraft, purpose: Purpose) -> laravel::Result<Option<Uuid>> {
    with_workspace_context(owner.workspace, Some(owner.actor), owner.role, async move |_| {
        save_in_context(owner, draft, purpose).await
    })
    .await
}

async fn consume(id: Uuid, owner: Owner, answers: Option<Fields>) -> laravel::Result<Option<IntentDraft>> {
    let ws = owner.workspace;
    let actor = owner.actor;
    let thread = owner.thread;
    let turn = owner.turn;
    let role = owner.role.as_str().to_owned();
    let now = laravel::now().timestamp();
    let expected_purpose = if answers.is_some() { "picker" } else { "scope" };
    with_workspace_context(ws, Some(actor), owner.role, async move |_| {
        let Some(row) = db::query!(
            "SELECT missing_fields, draft FROM assistant_ephemeral_refs
             WHERE id = {id}
               AND workspace_id = {ws}
               AND actor_id = {actor}
               AND thread_id = {thread}
               AND turn_id = {turn}
               AND role = {role}
               AND purpose = {expected_purpose}
               AND expires_at > {now}
             FOR UPDATE"
        )
        .select_one_as::<EphemeralRefRow>()
        .await?
        else {
            return Ok(None);
        };
        if let Some(fields) = &answers
            && (fields.is_empty() || !fields.keys().all(|k| row.missing_fields.0.contains(k)))
        {
            return Ok(None);
        }
        db::query!("DELETE FROM assistant_ephemeral_refs WHERE id = {id}")
            .delete()
            .await?;
        let mut draft = row.draft.0;
        if let Some(fields) = answers {
            draft.fields.extend(fields);
        }
        Ok(Some(draft))
    })
    .await
}

fn non_financial_result_meta(item: &Value) -> Value {
    let mut meta = serde_json::Map::new();
    if let Some(op) = item.get("operation").and_then(Value::as_str) {
        meta.insert("operation".to_string(), json!(op));
    }
    if let Some(record) = item.get("record").and_then(Value::as_object) {
        let mut rec = serde_json::Map::new();
        for key in ["id", "label", "kind", "code"] {
            if let Some(v) = record.get(key) {
                rec.insert(key.to_string(), v.clone());
            }
        }
        if !rec.is_empty() {
            meta.insert("record".to_string(), Value::Object(rec));
        }
    }
    if let Some(filter) = item.get("filter") {
        meta.insert("filter".to_string(), filter.clone());
    }
    if let Some(metrics) = item.get("metrics").and_then(Value::as_array) {
        let ranges: Vec<Value> = metrics
            .iter()
            .filter_map(|m| {
                let from = m.get("from").and_then(Value::as_str)?;
                let to = m.get("to").and_then(Value::as_str)?;
                Some(json!({"from": from, "to": to}))
            })
            .collect();
        if !ranges.is_empty() {
            meta.insert("ranges".to_string(), Value::Array(ranges));
        }
    }
    if let Some(scope) = item.get("scope").and_then(Value::as_str) {
        meta.insert("scope".to_string(), json!(scope));
    }
    Value::Object(meta)
}

fn enrich_non_financial_tokens(result: &Value, mut base: Value) -> Value {
    let Some(map) = base.as_object_mut() else {
        return base;
    };
    let single = non_financial_result_meta(result);
    if let Some(obj) = single.as_object()
        && !obj.is_empty()
    {
        map.insert("resolved".to_string(), Value::Object(obj.clone()));
    }
    if let Some(reason) = result.get("reason") {
        map.insert("reason".to_string(), reason.clone());
    }
    if let Some(items) = result.get("results").and_then(Value::as_array) {
        let resolved_items: Vec<Value> = items.iter().map(non_financial_result_meta).collect();
        map.insert("resolved_results".to_string(), Value::Array(resolved_items));
    }
    if let Some(steps) = result.get("steps").and_then(Value::as_array) {
        let resolved_steps: Vec<Value> = steps
            .iter()
            .filter_map(|s| s.get("result").map(non_financial_result_meta))
            .collect();
        if !resolved_steps.is_empty() {
            map.insert("resolved_steps".to_string(), Value::Array(resolved_steps));
        }
    }
    base
}

fn unavailable() -> Value {
    json!({"kind":"unavailable"})
}

/// `reason` is a code for the client and the saved turn, never the user's words.
fn unavailable_because(reason: &str) -> Value {
    json!({"kind":"unavailable","reason":reason})
}

fn not_covered(words: &[String]) -> Value {
    json!({"kind":"unavailable","reason":"not_covered","words":words})
}

fn choose_operation(candidates: &[String]) -> Value {
    json!({"kind":"choose","missing":["operation"],"operations":candidates,"candidates":[]})
}

async fn live_role_matches(owner: Owner) -> laravel::Result<bool> {
    let ws = owner.workspace;
    let actor = owner.actor;
    with_workspace_context(ws, Some(actor), owner.role, async move |_| {
        let role: Option<String> =
            db::query!("SELECT role FROM workspace_members WHERE workspace_id={ws} AND user_id={actor} FOR SHARE")
                .scalar()
                .await?;
        Ok(role.as_deref() == Some(owner.role.as_str()))
    })
    .await
}

async fn build_question_scopes(
    owner: Owner,
    view: Option<ViewHint>,
    scope_id: Option<Uuid>,
    calendar: Calendar,
) -> laravel::Result<Result<Vec<ScopeBinding>, ()>> {
    let mut scopes = Vec::new();
    if let Some(view) = view {
        let mut fields = Fields::new();
        if let Some(account_id) = view.account {
            fields.insert("account".into(), json!({"id": account_id}));
        }
        if let Some(category_id) = view.category {
            fields.insert("category".into(), json!({"id": category_id}));
        }
        if let Some(period) = view.period {
            let Some(ranges) = period.resolve(calendar) else {
                return Ok(Err(()));
            };
            fields.insert("period".into(), json!({"mode": "ranges", "ranges": ranges}));
        }
        if !fields.is_empty() {
            scopes.push(ScopeBinding::new("view_scope", "Current view", fields).with_record_version(view.version));
        }
    }
    if let Some(scope_id) = scope_id {
        let Some((mut fields, version)) = peek_thread_scope(scope_id, owner).await? else {
            return Ok(Err(()));
        };
        fields.insert("scope".into(), json!(scope_id));
        scopes.push(ScopeBinding::new("last_scope", "Previous result", fields).with_record_version(version));
    }
    Ok(Ok(scopes))
}

enum QuestionPlanResult {
    Draft(IntentDraft),
    Stop(Value),
}

async fn plan_v2_question(
    owner: Owner,
    question: String,
    view: Option<ViewHint>,
    scope_id: Option<Uuid>,
    calendar: Calendar,
) -> laravel::Result<QuestionPlanResult> {
    if question.trim().is_empty() || question.chars().count() > 4000 {
        laravel::abort!(422, "Invalid question")
    }
    if !live_role_matches(owner).await? {
        return Ok(QuestionPlanResult::Stop(json!({"kind":"denied"})));
    }
    if is_turn_cancelled(owner).await? {
        return Ok(QuestionPlanResult::Stop(unavailable()));
    }
    let Ok(scopes) = build_question_scopes(owner, view, scope_id, calendar).await? else {
        return Ok(QuestionPlanResult::Stop(unavailable()));
    };
    let scope_choices: Vec<ScopeChoice> = scopes.iter().map(ScopeBinding::choice).collect();
    let local = pilot();
    let decision = route_books_turn(
        owner.role,
        local,
        &TurnInput {
            question: &question,
            scope_choices: &scope_choices,
            ..Default::default()
        },
    );
    match decision {
        RouteDecision::Denied => Ok(QuestionPlanResult::Stop(json!({"kind":"denied"}))),
        RouteDecision::Unavailable { reason } => Ok(QuestionPlanResult::Stop(unavailable_because(reason.code()))),
        RouteDecision::SeparateAttachments => Ok(QuestionPlanResult::Stop(unavailable())),
        RouteDecision::Ambiguous { candidates } | RouteDecision::MultiIntent { candidates } => {
            Ok(QuestionPlanResult::Stop(choose_operation(&candidates)))
        }
        RouteDecision::Direct { operation_id, .. } => {
            let Some(op) = books_registry()
                .get(&operation_id)
                .and_then(|op| eligible_operation(op, owner.role, local))
            else {
                return Ok(QuestionPlanResult::Stop(unavailable()));
            };
            let mut draft = IntentDraft::new(op.id, op.metric_version, Fields::new());
            let named_account = question.to_ascii_lowercase().contains("cash in bank");
            // Prefer the applied view; never splice a previous record into a partial view.
            for param in &op.parameters {
                if param.name == "account" && named_account {
                    continue;
                }
                if param.default.as_deref() == Some("@view") {
                    let chosen = if param.name == "scope" {
                        scopes.iter().find(|s| s.fields.contains_key("scope"))
                    } else {
                        scopes.first().filter(|s| s.fields.contains_key(&param.name))
                    };
                    if let Some(scope) = chosen
                        && let Some(value) = scope.fields.get(&param.name)
                    {
                        draft.fields.insert(param.name.clone(), value.clone());
                        if matches!(param.name.as_str(), "account" | "category") {
                            scope.bind_record(&mut draft, &param.name);
                        }
                    }
                }
            }
            if draft.operation == CODEMODE_QUERY {
                super::limit_inference(owner.workspace, owner.actor).await?;
            }
            add_query_plan(owner, &question, Instant::now() + TURN_TIME_LIMIT, draft).await
        }
        RouteDecision::NeedsPlan { operations, .. } => {
            let turn_deadline = Instant::now() + TURN_TIME_LIMIT;
            super::limit_inference(owner.workspace, owner.actor).await?;
            // Run model planning strictly outside any DB transaction.
            let outcome = match plan_question(
                owner.workspace,
                Some(owner.actor),
                owner.role,
                local,
                &question,
                &scope_choices,
            )
            .await?
            {
                Ok(outcome) => outcome,
                Err(error) => return Ok(QuestionPlanResult::Stop(unavailable_because(error.code()))),
            };
            let catalog = PlanningCatalog::for_role(owner.role, local);
            match validate_model_plan(&outcome.plan, &question, &catalog, &scopes, calendar) {
                Ok(ValidatedPlan::Draft(draft)) => add_query_plan(owner, &question, turn_deadline, draft).await,
                Ok(ValidatedPlan::Clarify) => Ok(QuestionPlanResult::Stop(choose_operation(&operations))),
                Ok(ValidatedPlan::NotCovered(words)) => Ok(QuestionPlanResult::Stop(not_covered(&words))),
                Ok(ValidatedPlan::Unsupported) => Ok(QuestionPlanResult::Stop(unavailable_because("not_supported"))),
                Err(_) => Ok(QuestionPlanResult::Stop(unavailable_because("not_understood"))),
            }
        }
    }
}

/// A ledger query runs on a typed plan of its own; every other draft stays as it is.
async fn add_query_plan(
    owner: Owner,
    question: &str,
    turn_deadline: Instant,
    mut draft: IntentDraft,
) -> laravel::Result<QuestionPlanResult> {
    if draft.operation != CODEMODE_QUERY || draft.fields.contains_key("plan") {
        return Ok(QuestionPlanResult::Draft(draft));
    }
    if let Some(op) = books_registry().get(CODEMODE_QUERY)
        && let Some(ranges) = draft
            .fields
            .get("period")
            .and_then(|period| period["ranges"].as_array())
    {
        check_range_count(ranges.len(), op)?;
    }
    match plan_codemode_query(owner.workspace, Some(owner.actor), question, turn_deadline).await? {
        Ok(query_plan) => {
            draft
                .fields
                .insert("plan".to_string(), serde_json::to_value(query_plan)?);
            Ok(QuestionPlanResult::Draft(draft))
        }
        Err(error) => Ok(QuestionPlanResult::Stop(unavailable_because(error.code()))),
    }
}

pub async fn dispatch(current: CurrentWorkspace, actor: i64, request: Request) -> laravel::Result<Value> {
    dispatch_using(books_registry(), current, actor, request).await
}

fn check_action_size(operation: &str, fields: &Fields) -> laravel::Result<()> {
    if operation.chars().count() > MAX_OPERATION_CHARS || json!(fields).to_string().len() > MAX_FIELDS_BYTES {
        laravel::abort!(422, "Activity request too large")
    }
    Ok(())
}

async fn dispatch_using(
    registry: &Registry,
    current: CurrentWorkspace,
    actor: i64,
    request: Request,
) -> laravel::Result<Value> {
    if request.version != 2 {
        laravel::abort!(422, "Unsupported message version")
    }
    match &request.message {
        Message::Operation(action) => check_action_size(&action.operation, &action.fields)?,
        Message::Batch { actions } => {
            for action in actions {
                check_action_size(&action.operation, &action.fields)?;
            }
        }
        Message::Workflow { steps } => {
            for step in steps {
                check_action_size(&step.operation, &step.fields)?;
            }
        }
        Message::Question {
            view: Some(ViewHint {
                version: Some(version), ..
            }),
            ..
        } if version.chars().count() > MAX_VERSION_CHARS => {
            laravel::abort!(422, "Activity request too large")
        }
        _ => {}
    }
    let owner = Owner {
        actor,
        workspace: current.workspace.id,
        role: current.role,
        thread: request.thread,
        turn: request.turn,
    };
    let start = Instant::now();
    let calendar = Calendar::for_workspace(&current.workspace);

    let turn_meta = match &request.message {
        Message::Question { question, .. } => Some((question.clone(), json!({"message_kind": "question"}))),
        Message::Operation(action) => Some((
            action.operation.clone(),
            json!({
                "message_kind": "operation",
                "operation": action.operation,
                "fields": action.fields,
            }),
        )),
        Message::Batch { actions } => Some((
            actions
                .iter()
                .map(|a| a.operation.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            json!({
                "message_kind": "batch",
                "count": actions.len(),
                "actions": actions
                    .iter()
                    .map(|a| json!({"operation": a.operation, "fields": a.fields}))
                    .collect::<Vec<_>>(),
            }),
        )),
        Message::Workflow { steps } => Some((
            format!("Workflow ({} steps)", steps.len()),
            json!({
                "message_kind": "workflow",
                "steps": steps
                    .iter()
                    .map(|s| json!({"operation": s.operation, "fields": s.fields}))
                    .collect::<Vec<_>>(),
            }),
        )),
        Message::FollowUp { scope } => Some((
            "Follow-up".to_string(),
            json!({"message_kind": "follow_up", "from_scope": scope}),
        )),
        Message::Resume { .. } => Some(("Resumed clarification".to_string(), json!({"message_kind": "resume"}))),
        Message::Approve { .. } => Some(("Approved action".to_string(), json!({"message_kind": "approve"}))),
        Message::Revoke { .. } | Message::Dismiss { .. } | Message::Cancel => None,
    };

    if !matches!(request.message, Message::Approve { .. } | Message::Revoke { .. })
        && registry.all().iter().any(|op| reviewable(op, owner.role))
        && let Some(id) = owner.gate(registry, Uuid::nil()).invalidate_turn().await?
    {
        take_review(id, owner).await?;
    }
    let answer: laravel::Result<Value> = async {
        Ok(match request.message {
            Message::Approve { action_id, nonce } => {
                Box::pin(approve(
                    owner,
                    registry,
                    action_id,
                    &nonce,
                    calendar,
                    &current.workspace.functional_currency,
                ))
                .await?
            }
            Message::Revoke { action_id, nonce } => {
                if owner.gate(registry, action_id).revoke(&nonce).await? {
                    take_review(action_id, owner).await?;
                    json!({"kind":"revoked"})
                } else {
                    unavailable()
                }
            }
            Message::Dismiss { draft } => {
                if !live_role_matches(owner).await? {
                    json!({"kind":"denied"})
                } else if dismiss(draft, owner).await? {
                    json!({"kind":"dismissed"})
                } else {
                    unavailable()
                }
            }
            Message::Cancel => {
                if !live_role_matches(owner).await? {
                    json!({"kind":"denied"})
                } else {
                    mark_turn_cancelled(owner).await?;
                    json!({"kind":"cancelled"})
                }
            }
            Message::Question { question, view, scope } => {
                match Box::pin(plan_v2_question(owner, question, view, scope, calendar)).await? {
                    QuestionPlanResult::Stop(stop) => stop,
                    QuestionPlanResult::Draft(draft) => {
                        Box::pin(execute_drafts(
                            registry,
                            owner,
                            &current.workspace.slug,
                            &current.workspace.functional_currency,
                            calendar,
                            vec![Some(draft)],
                        ))
                        .await?
                    }
                }
            }
            Message::Operation(action) => {
                Box::pin(execute_drafts(
                    registry,
                    owner,
                    &current.workspace.slug,
                    &current.workspace.functional_currency,
                    calendar,
                    vec![IntentDraft::from_action(action)],
                ))
                .await?
            }
            Message::Batch { actions } => {
                if !(2..=MAX_ACTIONS).contains(&actions.len()) {
                    laravel::abort!(422, "Choose two to four actions")
                }
                let drafts = actions.into_iter().map(IntentDraft::from_action).collect();
                Box::pin(execute_drafts(
                    registry,
                    owner,
                    &current.workspace.slug,
                    &current.workspace.functional_currency,
                    calendar,
                    drafts,
                ))
                .await?
            }
            Message::Workflow { steps } => {
                Box::pin(execute_workflow(
                    registry,
                    owner,
                    &current.workspace.functional_currency,
                    calendar,
                    steps,
                    WORKFLOW_LATENCY_CAP_MS,
                ))
                .await?
            }
            Message::Resume { draft, fields } => {
                let resumed = if is_turn_cancelled(owner).await? {
                    None
                } else {
                    consume(draft, owner, Some(fields)).await?
                };
                Box::pin(execute_drafts(
                    registry,
                    owner,
                    &current.workspace.slug,
                    &current.workspace.functional_currency,
                    calendar,
                    vec![resumed],
                ))
                .await?
            }
            Message::FollowUp { scope } => {
                let resumed = if is_turn_cancelled(owner).await? {
                    None
                } else {
                    consume(scope, owner, None).await?
                };
                Box::pin(execute_drafts(
                    registry,
                    owner,
                    &current.workspace.slug,
                    &current.workspace.functional_currency,
                    calendar,
                    vec![resumed],
                ))
                .await?
            }
        })
    }
    .await;
    let result = match answer {
        Err(error) if super::took_too_long(&error) => {
            tracing::warn!(%error, "an assistant read was stopped at its limit");
            unavailable_because("too_slow")
        }
        answer => answer?,
    };

    let invocation = str::uuid();
    let elapsed_ms = start.elapsed().as_millis();

    if let Some((question, tokens)) = turn_meta {
        let result_kind = result.get("kind").and_then(Value::as_str).map(ToOwned::to_owned);
        if result_kind.as_deref() != Some("denied") {
            let operation = result
                .get("operation")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
                .or_else(|| (result_kind.as_deref() == Some("workflow")).then(|| "workflow".to_string()));
            let scope_ref = result
                .get("scope")
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<Uuid>().ok())
                .or_else(|| {
                    result.get("results").and_then(Value::as_array).and_then(|items| {
                        items.iter().rev().find_map(|item| {
                            item.get("scope")
                                .and_then(Value::as_str)
                                .and_then(|id| id.parse::<Uuid>().ok())
                        })
                    })
                })
                .or_else(|| {
                    result.get("steps").and_then(Value::as_array).and_then(|steps| {
                        steps
                            .iter()
                            .rev()
                            .filter(|s| s.get("status").and_then(Value::as_str) == Some("done"))
                            .find_map(|s| {
                                s.get("result")
                                    .and_then(|r| r.get("scope"))
                                    .and_then(Value::as_str)
                                    .and_then(|id| id.parse::<Uuid>().ok())
                            })
                    })
                });
            let tokens = enrich_non_financial_tokens(&result, tokens);
            let _ = super::threads::record_turn(
                owner.workspace,
                owner.actor,
                owner.role,
                super::threads::RecordTurn {
                    thread_id: owner.thread,
                    turn_id: owner.turn,
                    invocation_id: Some(invocation),
                    question,
                    operation,
                    result_kind,
                    tokens,
                    scope_ref,
                    scope_ttl_secs: scope_ref.map(|_| TTL),
                    elapsed_ms: i32::try_from(elapsed_ms).ok(),
                },
            )
            .await;
        }
    }

    Ok(
        json!({"version":2,"thread":owner.thread,"turn":owner.turn,"invocation":invocation,
        "elapsed_ms":elapsed_ms,"result":result}),
    )
}

async fn execute_codemode_query(
    registry: &Registry,
    owner: Owner,
    workspace_slug: &str,
    currency: &str,
    calendar: Calendar,
    draft: IntentDraft,
) -> laravel::Result<Value> {
    if !live_role_matches(owner).await? {
        return Ok(json!({"kind":"denied"}));
    }
    if is_turn_cancelled(owner).await? {
        return Ok(unavailable());
    }
    let Some(op) = registry
        .get(CODEMODE_QUERY)
        .and_then(|op| eligible_operation(op, owner.role, pilot()))
    else {
        return Ok(unavailable());
    };
    if op.metric_version != draft.metric_version {
        return Ok(unavailable());
    }
    if json!(draft.fields).to_string().len() > MAX_FIELDS_BYTES
        || draft
            .fields
            .iter()
            .any(|(k, v)| v.is_null() || !op.parameters.iter().any(|p| p.name == *k))
    {
        laravel::abort!(422, "Unexpected activity field")
    }
    let Some(period_val) = draft.fields.get("period") else {
        let missing = vec!["period".to_owned()];
        let Some(handle) = save(owner, draft, Purpose::Picker(missing.clone())).await? else {
            return Ok(unavailable());
        };
        return Ok(json!({"kind":"choose","operation":op.id,"missing":missing,"candidates":[],"draft":handle}));
    };
    let Ok(period) = serde_json::from_value::<Period>(period_val.clone()) else {
        laravel::abort!(422, "Invalid period")
    };
    let Some(ranges) = period.resolve(calendar) else {
        laravel::abort!(422, "Period exceeds 366-day limit or is invalid")
    };
    if ranges.len() != 1 {
        laravel::abort!(422, "Exploratory query requires a single date range")
    }
    let range = ranges[0];
    let Some(plan_val) = draft.fields.get("plan") else {
        let missing = vec!["plan".to_owned()];
        let Some(handle) = save(owner, draft, Purpose::Picker(missing.clone())).await? else {
            return Ok(unavailable());
        };
        return Ok(json!({"kind":"choose","operation":op.id,"missing":missing,"candidates":[],"draft":handle}));
    };
    let parsed = match plan_val {
        Value::String(raw) => serde_json::from_str::<QueryPlan>(raw),
        other => serde_json::from_value(other.clone()),
    };
    let Ok(plan) = parsed else {
        laravel::abort!(422, "Invalid query plan")
    };
    plan.validate()?;

    let period_label = period_label(range.from, range.to, calendar.fiscal_start);
    let mut query_result = super::codemode_query::execute_query_plan(
        owner.workspace,
        workspace_slug,
        owner.actor,
        owner.role,
        currency,
        &plan,
        range,
        &period_label,
        super::codemode_query::DEFAULT_TIMEOUT_MS,
    )
    .await?;

    let total_lines = query_result["total_matching_lines"].as_i64().unwrap_or(0);
    if let Some(scope) = save(owner, draft, Purpose::Scope).await? {
        query_result["scope"] = json!(scope);
    }
    query_result["card"] = json!("query_result");
    query_result["kind"] = json!(if total_lines == 0 { "empty" } else { "result" });
    Ok(bounded(query_result, &op))
}

async fn execute_drafts(
    registry: &Registry,
    owner: Owner,
    workspace_slug: &str,
    currency: &str,
    calendar: Calendar,
    drafts: Vec<Option<IntentDraft>>,
) -> laravel::Result<Value> {
    if drafts.len() == 1
        && let Some(Some(draft)) = drafts.first()
        && draft.operation == CODEMODE_QUERY
    {
        return execute_codemode_query(registry, owner, workspace_slug, currency, calendar, draft.clone()).await;
    }
    if drafts.iter().flatten().any(|draft| draft.operation == CODEMODE_QUERY) {
        laravel::abort!(422, "Exploratory query cannot be combined inside a batch")
    }
    let currency = currency.to_owned();
    with_workspace_context(owner.workspace, Some(owner.actor), owner.role, async move |context| {
        let ws = owner.workspace;
        let actor = owner.actor;
        let role: Option<String> =
            db::query!("SELECT role FROM workspace_members WHERE workspace_id={ws} AND user_id={actor} FOR SHARE")
                .scalar()
                .await?;
        if role.as_deref() != Some(owner.role.as_str()) {
            return Ok(json!({"kind":"denied"}));
        }
        if is_turn_cancelled_in_context(owner).await? {
            return Ok(unavailable());
        }
        let batch = drafts.len() > 1;
        let mut ready = Vec::with_capacity(drafts.len());
        for draft in drafts {
            let Some(draft) = draft else { return Ok(unavailable()) };
            let Some(op) = registry.get(&draft.operation).and_then(|op| {
                eligible_operation(op, owner.role, pilot())
                    .or_else(|| (!batch && reviewable(op, owner.role)).then(|| op.clone()))
            }) else {
                return Ok(unavailable());
            };
            if op.metric_version != draft.metric_version {
                return Ok(unavailable());
            }
            match prepare(context.clone(), owner, registry, &op, draft, calendar, batch).await? {
                Preflight::Ready(read) => ready.push((op, read)),
                Preflight::Stop(result) => return Ok(bounded(result, &op)),
            }
        }
        let mut results = Vec::with_capacity(ready.len());
        for (op, read) in ready {
            if is_turn_cancelled_in_context(owner).await? {
                return Ok(unavailable());
            }
            if check_invocation_gate(&op, owner.role) == InvocationGate::ApprovalRequired {
                let Some(id) = save_in_context(owner, read.draft.clone(), Purpose::Review).await? else {
                    return Ok(unavailable());
                };
                let gate = owner.gate(registry, id);
                let review = gate.request_in_context(&read.draft).await?;
                if matches!(review, Review::Denied) {
                    take_review_in_context(id, owner).await?;
                    return Ok(json!(review));
                }
                let mut card = json!(review);
                card["effect"] = json!(op.effect);
                card["permission"] = json!(op.policy);
                if let Some(record) = &read.record {
                    card["record"] = json!({"id": record.value, "label": record.label, "detail": record.detail});
                }
                card["ranges"] = json!(read.ranges);
                card["filter"] = read.filter();
                return Ok(bounded(card, &op));
            }
            let result = run(owner, &op, read, &currency).await?;
            let result = bounded(result, &op);
            if !batch || result["kind"] == "unavailable" {
                return Ok(result);
            }
            results.push(result);
        }
        Ok(json!({"kind":"batch","results":results}))
    })
    .await
}

fn validate_workflow_steps(steps: &[WorkflowStep]) -> laravel::Result<()> {
    if !(2..=MAX_WORKFLOW_STEPS).contains(&steps.len()) {
        laravel::abort!(422, "Workflow requires two to four steps")
    }
    for (idx, step) in steps.iter().enumerate() {
        for (field, binding) in &step.bind {
            if binding.from_step >= idx {
                laravel::abort!(422, "Step binding must reference an earlier step")
            }
            if step.fields.contains_key(field) {
                laravel::abort!(422, "Conflicting step field and binding")
            }
            if binding.output == StepOutput::Scope && field != "scope" {
                laravel::abort!(422, "Scope output can only bind to a scope field")
            }
        }
    }
    Ok(())
}

async fn execute_workflow(
    registry: &Registry,
    owner: Owner,
    currency: &str,
    calendar: Calendar,
    steps: Vec<WorkflowStep>,
    latency_cap_ms: u128,
) -> laravel::Result<Value> {
    validate_workflow_steps(&steps)?;
    let currency = currency.to_owned();
    let ws = owner.workspace;
    let actor = owner.actor;
    let started = Instant::now();
    let cap = Duration::from_millis(latency_cap_ms.min(u64::MAX as u128) as u64);
    let total = steps.len();
    let mut step_scopes: Vec<Option<Uuid>> = vec![None; total];
    let mut steps_out = Vec::with_capacity(total);
    let mut workflow_status = "completed";

    for (idx, step) in steps.iter().enumerate() {
        if is_turn_cancelled(owner).await? {
            for (j, rem) in steps.iter().enumerate().skip(idx) {
                steps_out.push(json!({
                    "index": j,
                    "operation": rem.operation,
                    "status": "cancelled",
                }));
            }
            workflow_status = "cancelled";
            break;
        }
        let remaining = cap.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            steps_out.push(json!({
                "index": idx,
                "operation": step.operation,
                "status": "failed",
                "reason": "latency_cap",
                "result": unavailable(),
            }));
            for (j, rem) in steps.iter().enumerate().skip(idx + 1) {
                steps_out.push(json!({
                    "index": j,
                    "operation": rem.operation,
                    "status": "skipped",
                }));
            }
            workflow_status = "failed";
            break;
        }
        let Some(op) = registry
            .get(&step.operation)
            .and_then(|op| eligible_operation(op, owner.role, pilot()))
            .filter(|op| {
                op.metric_version == step.metric_version
                    && check_invocation_gate(op, owner.role) == InvocationGate::Allowed
            })
        else {
            steps_out.push(json!({
                "index": idx,
                "operation": step.operation,
                "status": "failed",
                "result": unavailable(),
            }));
            for (j, rem) in steps.iter().enumerate().skip(idx + 1) {
                steps_out.push(json!({
                    "index": j,
                    "operation": rem.operation,
                    "status": "skipped",
                }));
            }
            workflow_status = "failed";
            break;
        };

        let mut fields = step.fields.clone();
        let mut binding_ok = true;
        for (field, binding) in &step.bind {
            match binding.output {
                StepOutput::Scope => {
                    if let Some(scope_id) = step_scopes[binding.from_step] {
                        fields.insert(field.clone(), json!(scope_id));
                    } else {
                        binding_ok = false;
                        break;
                    }
                }
            }
        }
        if !binding_ok {
            steps_out.push(json!({
                "index": idx,
                "operation": op.id,
                "status": "failed",
                "result": unavailable(),
            }));
            for (j, rem) in steps.iter().enumerate().skip(idx + 1) {
                steps_out.push(json!({
                    "index": j,
                    "operation": rem.operation,
                    "status": "skipped",
                }));
            }
            workflow_status = "failed";
            break;
        }

        let step_start = Instant::now();
        let draft = IntentDraft {
            operation: op.id.clone(),
            metric_version: step.metric_version,
            fields,
            record_version: None,
        };
        let op_clone = op.clone();
        let currency_clone = currency.clone();
        enum StepOutcome {
            Done(Value),
            Failed(Value),
            Cancelled,
        }
        let step_fut = with_workspace_context(ws, Some(actor), owner.role, async move |context| {
            let role: Option<String> =
                db::query!("SELECT role FROM workspace_members WHERE workspace_id={ws} AND user_id={actor} FOR SHARE")
                    .scalar()
                    .await?;
            if role.as_deref() != Some(owner.role.as_str()) {
                return Ok(StepOutcome::Failed(json!({"kind": "denied"})));
            }
            let read = match prepare(context, owner, registry, &op_clone, draft, calendar, false).await? {
                Preflight::Ready(read) => read,
                Preflight::Stop(stop) => return Ok(StepOutcome::Failed(bounded(stop, &op_clone))),
            };
            if is_turn_cancelled_in_context(owner).await? {
                return Ok(StepOutcome::Cancelled);
            }
            let result = bounded(run(owner, &op_clone, read, &currency_clone).await?, &op_clone);
            if matches!(result["kind"].as_str(), Some("result" | "empty")) {
                Ok(StepOutcome::Done(result))
            } else {
                Ok(StepOutcome::Failed(result))
            }
        });

        let remaining = cap.saturating_sub(started.elapsed());
        let outcome = match tokio::time::timeout(remaining, step_fut).await {
            Err(_) => {
                steps_out.push(json!({
                    "index": idx,
                    "operation": op.id,
                    "status": "failed",
                    "reason": "latency_cap",
                    "elapsed_ms": step_start.elapsed().as_millis(),
                    "result": unavailable(),
                }));
                for (j, rem) in steps.iter().enumerate().skip(idx + 1) {
                    steps_out.push(json!({
                        "index": j,
                        "operation": rem.operation,
                        "status": "skipped",
                    }));
                }
                workflow_status = "failed";
                break;
            }
            Ok(res) => res?,
        };

        if started.elapsed() >= cap {
            steps_out.push(json!({
                "index": idx,
                "operation": op.id,
                "status": "failed",
                "reason": "latency_cap",
                "elapsed_ms": step_start.elapsed().as_millis(),
                "result": unavailable(),
            }));
            for (j, rem) in steps.iter().enumerate().skip(idx + 1) {
                steps_out.push(json!({
                    "index": j,
                    "operation": rem.operation,
                    "status": "skipped",
                }));
            }
            workflow_status = "failed";
            break;
        }

        match outcome {
            StepOutcome::Done(result) => {
                step_scopes[idx] = result
                    .get("scope")
                    .and_then(Value::as_str)
                    .and_then(|s| Uuid::parse_str(s).ok());
                steps_out.push(json!({
                    "index": idx,
                    "operation": op.id,
                    "status": "done",
                    "elapsed_ms": step_start.elapsed().as_millis(),
                    "result": result,
                }));
            }
            StepOutcome::Failed(result) => {
                steps_out.push(json!({
                    "index": idx,
                    "operation": op.id,
                    "status": "failed",
                    "elapsed_ms": step_start.elapsed().as_millis(),
                    "result": result,
                }));
                for (j, rem) in steps.iter().enumerate().skip(idx + 1) {
                    steps_out.push(json!({
                        "index": j,
                        "operation": rem.operation,
                        "status": "skipped",
                    }));
                }
                workflow_status = "failed";
                break;
            }
            StepOutcome::Cancelled => {
                for (j, rem) in steps.iter().enumerate().skip(idx) {
                    steps_out.push(json!({
                        "index": j,
                        "operation": rem.operation,
                        "status": "cancelled",
                    }));
                }
                workflow_status = "cancelled";
                break;
            }
        }
    }

    Ok(json!({
        "kind": "workflow",
        "status": workflow_status,
        "steps": steps_out,
    }))
}

async fn take_review_in_context(id: Uuid, owner: Owner) -> laravel::Result<Option<IntentDraft>> {
    let ws = owner.workspace;
    let actor = owner.actor;
    let thread = owner.thread;
    let turn = owner.turn;
    let role = owner.role.as_str().to_owned();
    let now = laravel::now().timestamp();
    let draft: Option<DbJson<IntentDraft>> = db::query!(
        "DELETE FROM assistant_ephemeral_refs
         WHERE id = {id}
           AND workspace_id = {ws}
           AND actor_id = {actor}
           AND thread_id = {thread}
           AND turn_id = {turn}
           AND role = {role}
           AND purpose = 'review'
           AND expires_at > {now}
         RETURNING draft"
    )
    .scalar()
    .await?;
    Ok(draft.map(|d| d.0))
}

async fn take_review(id: Uuid, owner: Owner) -> laravel::Result<Option<IntentDraft>> {
    with_workspace_context(owner.workspace, Some(owner.actor), owner.role, async move |_| {
        take_review_in_context(id, owner).await
    })
    .await
}

async fn approve(
    owner: Owner,
    registry: &Registry,
    action_id: Uuid,
    nonce: &str,
    calendar: Calendar,
    currency: &str,
) -> laravel::Result<Value> {
    let result = owner
        .gate(registry, action_id)
        .approve_and_invoke(
            nonce,
            async |context, id| {
                let Some(draft) = take_review_in_context(id, owner).await? else {
                    return Ok(None);
                };
                let Some(op) = registry.get(&draft.operation).filter(|op| reviewable(op, owner.role)) else {
                    return Ok(None);
                };
                if is_turn_cancelled_in_context(owner).await? {
                    return Ok(None);
                }
                if let Some(field) = match op.id.as_str() {
                    ACCOUNT => Some("account"),
                    CATEGORY => Some("category"),
                    _ => None,
                } {
                    let Some(id) = draft
                        .fields
                        .get(field)
                        .and_then(|v| v["id"].as_str())
                        .and_then(|s| Uuid::parse_str(s).ok())
                    else {
                        return Ok(None);
                    };
                    let ws = owner.workspace;
                    if db::query!("SELECT id FROM accounts WHERE workspace_id={ws} AND id={id} FOR SHARE")
                        .scalar::<Uuid>()
                        .await?
                        .is_none()
                    {
                        return Ok(None);
                    }
                }
                match prepare(context, owner, registry, op, draft, calendar, false).await? {
                    Preflight::Ready(read) if !is_turn_cancelled_in_context(owner).await? => Ok(Some(read)),
                    _ => Ok(None),
                }
            },
            async |_, read| {
                let op = registry
                    .get(&read.draft.operation)
                    .ok_or_else(|| laravel::Error::msg("Missing activity operation"))?;
                Ok(bounded(run(owner, op, read, currency).await?, op))
            },
        )
        .await?;
    Ok(result.unwrap_or_else(unavailable))
}

fn bounded(result: Value, op: &Operation) -> Value {
    if result.to_string().len() > op.limits.max_bytes {
        unavailable()
    } else {
        result
    }
}

struct PreparedTarget {
    draft: IntentDraft,
    status: &'static str,
    children: bool,
}

struct PreparedRead {
    draft: IntentDraft,
    ranges: Vec<Range>,
    record: Option<Candidate>,
    status: &'static str,
    children: bool,
    target: Option<Box<PreparedTarget>>,
}

impl PreparedRead {
    fn filter(&self) -> Value {
        let (op_id, status, children) = if let Some(target) = &self.target {
            (target.draft.operation.as_str(), target.status, target.children)
        } else {
            (self.draft.operation.as_str(), self.status, self.children)
        };
        match op_id {
            ACCOUNT => json!({"status": status}),
            CATEGORY => json!({"include_children": children}),
            PROFIT_AND_LOSS | LARGEST_EXPENSE | LARGEST_JOURNAL => json!({"status": "posted"}),
            _ => json!({}),
        }
    }
}

fn parse_scope_uuid(value: &Value) -> Option<Uuid> {
    match value {
        Value::String(s) => Uuid::parse_str(s.trim()).ok(),
        Value::Object(map) if map.len() == 1 => map
            .get("id")
            .and_then(Value::as_str)
            .and_then(|s| Uuid::parse_str(s.trim()).ok()),
        _ => None,
    }
}

fn percent_change(delta: &laravel::numeric::Decimal, previous: &laravel::numeric::Decimal) -> Value {
    use laravel::numeric::Decimal;
    if *previous == Decimal::from(0) {
        return Value::Null;
    }
    let scaled = ((delta.clone() * Decimal::from(100)) / previous.abs()).round(2);
    json!(scaled.to_string())
}

impl AsRef<IntentDraft> for PreparedRead {
    fn as_ref(&self) -> &IntentDraft {
        &self.draft
    }
}

enum Preflight {
    Ready(PreparedRead),
    Stop(Value),
}

async fn prepare(
    context: WorkspaceContext,
    owner: Owner,
    registry: &Registry,
    op: &Operation,
    mut draft: IntentDraft,
    calendar: Calendar,
    batch: bool,
) -> laravel::Result<Preflight> {
    super::limit_reads_in_context().await?;
    let record_field = match op.id.as_str() {
        ACCOUNT => Some("account"),
        CATEGORY => Some("category"),
        _ => None,
    };
    if json!(draft.fields).to_string().len() > MAX_FIELDS_BYTES
        || draft
            .fields
            .iter()
            .any(|(k, v)| v.is_null() || !op.parameters.iter().any(|p| p.name == *k))
    {
        laravel::abort!(422, "Unexpected activity field")
    }
    if matches!(
        op.id.as_str(),
        EXC_STATEMENT_LINES | EXC_DUPLICATES | EXC_STAGED_MISSING | EXC_STALE_PROPOSALS
    ) {
        return Ok(Preflight::Ready(PreparedRead {
            draft,
            ranges: Vec::new(),
            record: None,
            status: "posted",
            children: true,
            target: None,
        }));
    }
    if matches!(op.id.as_str(), COMPARE | BREAKDOWN) {
        let Some(scope_value) = draft.fields.get("scope") else {
            if batch {
                laravel::abort!(422, "Resolve every action before running the message")
            }
            // Only an earlier result has a scope, so there is nothing to pick here.
            return Ok(Preflight::Stop(unavailable_because("needs_result")));
        };
        let Some(scope_id) = parse_scope_uuid(scope_value) else {
            laravel::abort!(422, "Invalid scope")
        };
        draft.fields.insert("scope".into(), json!(scope_id));
        let Some(target_draft) = peek_thread_scope_draft_in_context(scope_id, owner).await? else {
            return Ok(Preflight::Stop(unavailable()));
        };
        if !matches!(target_draft.operation.as_str(), ACCOUNT | CATEGORY | PROFIT_AND_LOSS) {
            return Ok(Preflight::Stop(unavailable()));
        }
        let Some(target_op) = registry
            .get(&target_draft.operation)
            .and_then(|o| eligible_operation(o, owner.role, pilot()))
        else {
            return Ok(Preflight::Stop(json!({"kind":"denied"})));
        };
        let prepared = Box::pin(prepare(
            context,
            owner,
            registry,
            &target_op,
            target_draft,
            calendar,
            true,
        ))
        .await?;
        let Preflight::Ready(target_read) = prepared else {
            return Ok(prepared);
        };
        if op.id == COMPARE && target_read.ranges.iter().any(|r| prior_range(*r).is_none()) {
            return Ok(Preflight::Stop(unavailable()));
        }
        return Ok(Preflight::Ready(PreparedRead {
            draft,
            ranges: target_read.ranges,
            record: target_read.record,
            status: target_read.status,
            children: target_read.children,
            target: Some(Box::new(PreparedTarget {
                draft: target_read.draft,
                status: target_read.status,
                children: target_read.children,
            })),
        }));
    }
    let status = match draft.fields.get("status") {
        None => "posted",
        Some(v) => match v.as_str() {
            Some("posted") => "posted",
            Some("draft") => "draft",
            _ => laravel::abort!(422, "Invalid status"),
        },
    };
    let children = match draft.fields.get("include_children") {
        None => true,
        Some(Value::Bool(b)) => *b,
        _ => laravel::abort!(422, "Invalid category filter"),
    };
    let mut missing = Vec::new();
    let mut candidates = Vec::new();
    let ranges = if let Some(value) = draft.fields.get("period") {
        let Some(ranges) = serde_json::from_value::<Period>(value.clone())
            .ok()
            .and_then(|period| period.resolve(calendar))
        else {
            laravel::abort!(422, "Invalid period")
        };
        check_range_count(ranges.len(), op)?;
        draft
            .fields
            .insert("period".into(), json!({"mode":"ranges","ranges":ranges}));
        ranges
    } else {
        missing.push("period".to_owned());
        Vec::new()
    };
    let mut record = None;
    if let Some(field) = record_field {
        if let Some(value) = draft.fields.remove(field) {
            let Ok(lookup) = serde_json::from_value::<Lookup>(value) else {
                laravel::abort!(422, "Invalid record")
            };
            let resolver = Resolver {
                context,
                calendar,
                registry,
                binding: Some(Binding {
                    operation: op.id.clone(),
                    field: field.into(),
                }),
            };
            let token = if op.id == ACCOUNT {
                Token::Account(lookup)
            } else {
                Token::Category(lookup)
            };
            match resolver.resolve(token).await? {
                Resolution::Resolved { data, .. } => {
                    let candidate: Candidate = serde_json::from_value(data)?;
                    if draft.record_version.as_ref().is_some_and(|v| *v != candidate.version) {
                        return Ok(Preflight::Stop(unavailable()));
                    }
                    draft.record_version = Some(candidate.version.clone());
                    draft.fields.insert(field.into(), json!({"id":candidate.value}));
                    record = Some(candidate);
                }
                Resolution::Ambiguous { candidates: choices } => candidates = choices,
                Resolution::NotMapped => {}
                _ => return Ok(Preflight::Stop(json!({"kind":"denied"}))),
            }
        }
        if record.is_none() {
            missing.push(field.into());
        }
    }
    if !missing.is_empty() {
        if batch {
            laravel::abort!(422, "Resolve every action before running the message")
        }
        let Some(handle) = save_in_context(owner, draft, Purpose::Picker(missing.clone())).await? else {
            return Ok(Preflight::Stop(unavailable()));
        };
        return Ok(Preflight::Stop(
            json!({"kind":"choose","operation":op.id,"missing":missing,"candidates":candidates,"draft":handle}),
        ));
    }
    if record_field.is_some() && record.is_none() {
        return Ok(Preflight::Stop(unavailable()));
    }
    Ok(Preflight::Ready(PreparedRead {
        draft,
        ranges,
        record,
        status,
        children,
        target: None,
    }))
}

async fn run(owner: Owner, op: &Operation, read: PreparedRead, currency: &str) -> laravel::Result<Value> {
    let filter = read.filter();
    let PreparedRead {
        draft,
        ranges,
        record,
        status,
        children,
        target,
    } = read;
    let target_operation = target.as_ref().map(|t| t.draft.operation.clone());
    let save_draft = target.as_ref().map_or_else(|| draft.clone(), |t| t.draft.clone());
    let record_id = record
        .as_ref()
        .map(|r| Uuid::parse_str(&r.value).map_err(|_| laravel::Error::msg("Invalid resolved record")))
        .transpose()?;
    let as_of = laravel::now().timestamp().to_string();
    if let Some(report) = Box::pin(crate::assistant::exceptions::run_operation_in_context(
        &op.id,
        owner.workspace,
    ))
    .await?
    {
        if report.total_count == 0 {
            return Ok(json!({
                "kind": "empty",
                "operation": report.operation,
                "title": report.title,
                "total_count": 0,
                "as_of": as_of,
            }));
        }
        return Ok(json!({
            "kind": "result",
            "card": "exceptions",
            "operation": report.operation,
            "title": report.title,
            "total_count": report.total_count,
            "truncated": report.truncated,
            "groups": report.groups,
            "as_of": as_of,
        }));
    }
    let mut remaining = op.limits.max_refs;
    let mut metrics = Vec::new();
    let mut total_count = 0;
    for Range { from, to } in ranges {
        let (mut metric, count, mut journals) = match op.id.as_str() {
            ACCOUNT => {
                let id = record_id.ok_or_else(|| laravel::Error::msg("Missing resolved account"))?;
                let a = LedgerReadService::activity(owner.workspace, id, from, to, status, remaining).await?;
                (
                    json!({"debit":a.debit.to_string(),"credit":a.credit.to_string(),"opening":a.opening.to_string(),
                    "closing":a.closing.to_string(),"net":a.net.to_string()}),
                    a.count,
                    a.journals,
                )
            }
            CATEGORY => {
                let id = record_id.ok_or_else(|| laravel::Error::msg("Missing resolved category"))?;
                let (summary, refs) = CategoryActivityService::summary_with_refs(
                    owner.workspace,
                    id,
                    from,
                    to,
                    children,
                    remaining as usize,
                )
                .await?;
                (
                    json!({"net":summary.total_amount}),
                    summary.buckets.iter().map(|b| b.transaction_count).sum(),
                    refs,
                )
            }
            PROFIT_AND_LOSS => {
                let (report, count, refs) =
                    ReportService::profit_and_loss_with_refs(owner.workspace, from, to, remaining).await?;
                (
                    json!({
                        "revenue": report.total_revenue.to_string(),
                        "cost_of_revenue": report.total_cost_of_revenue.to_string(),
                        "gross_profit": report.gross_profit.to_string(),
                        "expenses": report.total_expenses.to_string(),
                        "operating_income": report.operating_income.to_string(),
                        "other_income": report.total_other_income.to_string(),
                        "other_expenses": report.total_other_expenses.to_string(),
                        "net_other_income": report.net_other_income.to_string(),
                        "net": report.net_income.to_string(),
                    }),
                    count,
                    refs,
                )
            }
            LARGEST_EXPENSE | LARGEST_JOURNAL => {
                let largest = if op.id == LARGEST_EXPENSE {
                    LedgerReadService::largest_expense(owner.workspace, from, to, remaining).await?
                } else {
                    LedgerReadService::largest_journal(owner.workspace, from, to, remaining).await?
                };
                let entries: Vec<Value> = largest
                    .entries
                    .into_iter()
                    .map(|e| {
                        json!({
                            "id": e.id,
                            "number": e.number,
                            "date": e.date,
                            "transaction_type": e.transaction_type,
                            "description": e.description,
                            "account_types": e.account_types,
                            "amount": e.amount.to_string(),
                        })
                    })
                    .collect();
                (
                    json!({
                        "amount": largest.amount.to_string(),
                        "tied": largest.count > 1,
                        "entries": entries,
                    }),
                    largest.count,
                    largest.journals,
                )
            }
            COMPARE => {
                use std::collections::HashSet;

                let Some(prev) = prior_range(Range { from, to }) else {
                    return Ok(unavailable());
                };
                let target_op = target_operation.as_deref().unwrap_or("");
                let cur_cap = remaining.div_ceil(2);
                let prev_cap = remaining.saturating_sub(cur_cap);
                let (mut cmp_metric, cur_count, prev_count, cur_refs, prev_refs) = match target_op {
                    ACCOUNT => {
                        let id = record_id.ok_or_else(|| laravel::Error::msg("Missing resolved account"))?;
                        let (cur_a, prev_a) = LedgerReadService::compare_account(
                            owner.workspace,
                            id,
                            from,
                            to,
                            prev.from,
                            prev.to,
                            status,
                            cur_cap,
                            prev_cap,
                        )
                        .await?;
                        let delta = cur_a.net.clone() - prev_a.net.clone();
                        let debit_delta = cur_a.debit.clone() - prev_a.debit.clone();
                        let credit_delta = cur_a.credit.clone() - prev_a.credit.clone();
                        let pct = percent_change(&delta, &prev_a.net);
                        (
                            json!({
                                "prior_from": prev.from,
                                "prior_to": prev.to,
                                "current": {
                                    "from": from,
                                    "to": to,
                                    "net": cur_a.net.to_string(),
                                    "debit": cur_a.debit.to_string(),
                                    "credit": cur_a.credit.to_string(),
                                    "opening": cur_a.opening.to_string(),
                                    "closing": cur_a.closing.to_string(),
                                    "count": cur_a.count,
                                },
                                "previous": {
                                    "from": prev.from,
                                    "to": prev.to,
                                    "net": prev_a.net.to_string(),
                                    "debit": prev_a.debit.to_string(),
                                    "credit": prev_a.credit.to_string(),
                                    "opening": prev_a.opening.to_string(),
                                    "closing": prev_a.closing.to_string(),
                                    "count": prev_a.count,
                                },
                                "delta": delta.to_string(),
                                "debit_delta": debit_delta.to_string(),
                                "credit_delta": credit_delta.to_string(),
                                "percent": pct,
                            }),
                            cur_a.count,
                            prev_a.count,
                            cur_a.journals,
                            prev_a.journals,
                        )
                    }
                    CATEGORY => {
                        let id = record_id.ok_or_else(|| laravel::Error::msg("Missing resolved category"))?;
                        let ((cur_net, cur_count, cur_refs), (prev_net, prev_count, prev_refs)) =
                            LedgerReadService::compare_category(
                                owner.workspace,
                                id,
                                from,
                                to,
                                prev.from,
                                prev.to,
                                children,
                                cur_cap as usize,
                                prev_cap as usize,
                            )
                            .await?;
                        let delta = cur_net.clone() - prev_net.clone();
                        let pct = percent_change(&delta, &prev_net);
                        (
                            json!({
                                "prior_from": prev.from,
                                "prior_to": prev.to,
                                "current": {
                                    "from": from,
                                    "to": to,
                                    "net": cur_net.to_string(),
                                    "count": cur_count,
                                },
                                "previous": {
                                    "from": prev.from,
                                    "to": prev.to,
                                    "net": prev_net.to_string(),
                                    "count": prev_count,
                                },
                                "delta": delta.to_string(),
                                "percent": pct,
                            }),
                            cur_count,
                            prev_count,
                            cur_refs,
                            prev_refs,
                        )
                    }
                    PROFIT_AND_LOSS => {
                        let ((cur_r, cur_count, cur_refs), (prev_r, prev_count, prev_refs)) =
                            LedgerReadService::compare_profit_and_loss(
                                owner.workspace,
                                from,
                                to,
                                prev.from,
                                prev.to,
                                cur_cap as usize,
                                prev_cap as usize,
                            )
                            .await?;
                        let delta = cur_r.net_income.clone() - prev_r.net_income.clone();
                        let rev_delta = cur_r.revenue.clone() - prev_r.revenue.clone();
                        let cost_delta = cur_r.cost_of_revenue.clone() - prev_r.cost_of_revenue.clone();
                        let exp_delta = cur_r.expenses.clone() - prev_r.expenses.clone();
                        let other_delta = (cur_r.other_income.clone() - cur_r.other_expenses.clone())
                            - (prev_r.other_income.clone() - prev_r.other_expenses.clone());
                        let pct = percent_change(&delta, &prev_r.net_income);
                        (
                            json!({
                                "prior_from": prev.from,
                                "prior_to": prev.to,
                                "current": {
                                    "from": from,
                                    "to": to,
                                    "revenue": cur_r.revenue.to_string(),
                                    "expenses": cur_r.expenses.to_string(),
                                    "net": cur_r.net_income.to_string(),
                                    "count": cur_count,
                                },
                                "previous": {
                                    "from": prev.from,
                                    "to": prev.to,
                                    "revenue": prev_r.revenue.to_string(),
                                    "expenses": prev_r.expenses.to_string(),
                                    "net": prev_r.net_income.to_string(),
                                    "count": prev_count,
                                },
                                "delta": delta.to_string(),
                                "revenue_delta": rev_delta.to_string(),
                                "cost_of_revenue_delta": cost_delta.to_string(),
                                "expenses_delta": exp_delta.to_string(),
                                "net_other_income_delta": other_delta.to_string(),
                                "percent": pct,
                            }),
                            cur_count,
                            prev_count,
                            cur_refs,
                            prev_refs,
                        )
                    }
                    _ => return Ok(unavailable()),
                };
                let mut seen = HashSet::new();
                let mut combined = Vec::new();
                for j in cur_refs.into_iter().chain(prev_refs) {
                    if seen.insert(j.id) {
                        combined.push(j);
                    }
                }
                cmp_metric["current_count"] = json!(cur_count);
                cmp_metric["previous_count"] = json!(prev_count);
                (cmp_metric, cur_count + prev_count, combined)
            }
            BREAKDOWN => {
                let target_op = target_operation.as_deref().unwrap_or("");
                let breakdown = match target_op {
                    ACCOUNT => {
                        let id = record_id.ok_or_else(|| laravel::Error::msg("Missing resolved account"))?;
                        LedgerReadService::breakdown_account(
                            owner.workspace,
                            id,
                            from,
                            to,
                            status,
                            BREAKDOWN_TOP_N,
                            remaining,
                        )
                        .await?
                    }
                    CATEGORY => {
                        let id = record_id.ok_or_else(|| laravel::Error::msg("Missing resolved category"))?;
                        LedgerReadService::breakdown_category(
                            owner.workspace,
                            id,
                            from,
                            to,
                            children,
                            BREAKDOWN_TOP_N,
                            remaining,
                        )
                        .await?
                    }
                    PROFIT_AND_LOSS => {
                        LedgerReadService::breakdown_profit_and_loss(
                            owner.workspace,
                            from,
                            to,
                            BREAKDOWN_TOP_N,
                            remaining,
                        )
                        .await?
                    }
                    _ => return Ok(unavailable()),
                };
                let contributors: Vec<Value> = breakdown
                    .contributors
                    .into_iter()
                    .map(|c| {
                        json!({
                            "id": c.id,
                            "label": c.label,
                            "detail": c.detail,
                            "amount": c.amount.to_string(),
                            "count": c.count,
                        })
                    })
                    .collect();
                (
                    json!({
                        "total": breakdown.total.to_string(),
                        "contributors": contributors,
                        "remainder": breakdown.remainder.to_string(),
                        "remainder_count": breakdown.remainder_count,
                    }),
                    breakdown.count,
                    breakdown.journals,
                )
            }
            _ => return Ok(unavailable()),
        };
        journals.truncate(remaining as usize);
        remaining -= journals.len() as u32;
        total_count += count;
        metric["from"] = json!(from);
        metric["to"] = json!(to);
        metric["count"] = json!(count);
        metric["omitted"] = json!(count - journals.len());
        metric["journals"] = json!(journals);
        metrics.push(metric);
    }
    let Some(scope) = save_in_context(owner, save_draft, Purpose::Scope).await? else {
        return Ok(unavailable());
    };
    let mut result = json!({"kind":if total_count==0 {"empty"} else {"result"},"operation":op.id,
        "metric_version":op.metric_version,"scope":scope,"as_of":as_of,"currency":currency,
        "filter":filter,"metrics":metrics});
    if let Some(target_op) = target_operation {
        result["target_operation"] = json!(target_op);
    }
    if let (Some(id), Some(record)) = (record_id, record) {
        result["record"] = json!({"id":id,"label":record.label,"detail":record.detail});
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[laravel::test(app = crate::testing::create)]
    async fn restricted_fixture_requires_one_explicit_decision_before_the_same_f3_read() -> laravel::Result<()> {
        use crate::models::{Workspace, WorkspaceMember};

        crate::seeders::seed_demo_workspaces().await?;
        let workspace: Workspace = db::query!("SELECT * FROM workspaces WHERE slug='manila-trading'")
            .select_one_as()
            .await?
            .unwrap();
        let ws = workspace.id;
        let member: WorkspaceMember =
            db::query!("SELECT * FROM workspace_members WHERE workspace_id={ws} AND role='owner' LIMIT 1")
                .select_one_as()
                .await?
                .unwrap();
        let actor = member.user_id;
        let role = WorkspaceRole::Owner;
        let current = CurrentWorkspace {
            workspace,
            member,
            role,
        };
        let mut op = eligible_operation(books_registry().get(ACCOUNT).unwrap(), role, true).unwrap();
        op.risk = Risk::High;
        op.approval = Approval::Required;
        assert!(!reviewable(&op, role));
        op.evidence.push(EvidenceKind::HumanReview);
        assert!(eligible_operation(&op, role, true).is_none());
        let registry = Registry::new(vec![op]).unwrap();
        let thread = str::uuid();
        let turn = str::uuid();
        let send = async |message: Value| -> laravel::Result<Value> {
            let req = serde_json::from_value(json!({"version":2, "thread":thread, "turn":turn, "message":message}))?;
            Ok(Box::pin(dispatch_using(&registry, current.clone(), actor, req)).await?["result"].clone())
        };
        let action = json!({"operation":ACCOUNT, "metric_version":1, "fields":{"account":"10200","period":{"mode":"month","year":2026,"month":12}}});
        assert_eq!(
            send(json!({"kind":"batch","actions":[action,action]})).await?,
            unavailable()
        );
        let mut request = action;
        request["kind"] = json!("operation");
        let review = async || -> laravel::Result<Value> {
            let card = send(request.clone()).await?;
            assert_eq!(card["kind"], "approval_required");
            assert_eq!(card["operation"], ACCOUNT);
            assert_eq!(card["effect"], "read_only");
            assert_eq!(card["permission"], "draft_journals");
            assert_eq!(card["filter"], json!({"status":"posted"}));
            assert_eq!(card["ranges"], json!([{"from":"2026-12-01","to":"2026-12-31"}]));
            assert!(card["record"]["label"].as_str().is_some_and(|s| !s.is_empty()));
            assert!(card["expires_at"].as_str().is_some_and(|s| s.ends_with('Z')));
            assert_eq!(card["nonce"].as_str().unwrap().len(), 48);
            assert!(card.get("metrics").is_none());
            Ok(json!({"kind":"approve", "action_id":card["action_id"], "nonce":card["nonce"]}))
        };
        let first = review().await?;
        let mut edit = request.clone();
        edit["fields"] = json!({"account":"10200"});
        assert_eq!(send(edit).await?["kind"], "choose");
        assert_eq!(send(first).await?, unavailable());
        let second = review().await?;
        let mut revoke = second.clone();
        revoke["kind"] = json!("revoke");
        assert_eq!(send(revoke).await?["kind"], "revoked");
        assert_eq!(send(second).await?, unavailable());
        let stale = review().await?;
        db::query!("UPDATE accounts SET updated_at=updated_at + interval '1 second' WHERE workspace_id={ws} AND account_number='10200'")
            .update().await?;
        assert_eq!(send(stale).await?, unavailable());
        let decision = review().await?;
        let card = send(decision.clone()).await?;
        assert_eq!(card["kind"], "result");
        assert_eq!(card["metrics"][0]["count"], 5);
        assert_eq!(send(decision).await?, unavailable());
        let cancelled = review().await?;
        assert_eq!(send(json!({"kind":"cancel"})).await?["kind"], "cancelled");
        assert_eq!(send(cancelled).await?, unavailable());
        Ok(())
    }

    #[laravel::test(app = crate::testing::create)]
    async fn released_reads_resolve_their_records_and_run() -> laravel::Result<()> {
        use crate::models::{Workspace, WorkspaceMember};

        crate::seeders::seed_demo_workspaces().await?;
        let workspace: Workspace = db::query!("SELECT * FROM workspaces WHERE slug='manila-trading'")
            .select_one_as()
            .await?
            .unwrap();
        let ws = workspace.id;
        let member: WorkspaceMember =
            db::query!("SELECT * FROM workspace_members WHERE workspace_id={ws} AND role='owner' LIMIT 1")
                .select_one_as()
                .await?
                .unwrap();
        let actor = member.user_id;
        let role = WorkspaceRole::Owner;
        let calendar = Calendar::for_workspace(&workspace);
        let current = CurrentWorkspace {
            workspace,
            member,
            role,
        };
        let release = |id: &str| Operation {
            preview_only: false,
            verified: true,
            enabled: true,
            evidence: vec![EvidenceKind::ParityTest, EvidenceKind::HumanReview],
            ..books_registry().get(id).unwrap().clone()
        };
        let mut one_range = release(PROFIT_AND_LOSS);
        one_range.limits.max_ranges = 1;
        let registry = Registry::new(vec![release(ACCOUNT), release(COMPARE), one_range]).unwrap();
        for op in registry.all() {
            assert!(eligible_operation(op, role, false).is_some(), "{}", op.id);
        }

        let token = with_workspace_context(ws, Some(actor), role, async |context| {
            Resolver {
                context,
                calendar,
                registry: &registry,
                binding: Some(Binding {
                    operation: ACCOUNT.into(),
                    field: "account".into(),
                }),
            }
            .resolve(Token::Account(Lookup::Text("10200".into())))
            .await
        })
        .await?;
        assert!(matches!(token, Resolution::Resolved { .. }));

        let thread = str::uuid();
        let run = async |operation: &str, fields: Value| -> laravel::Result<Value> {
            let request = serde_json::from_value(json!({"version":2, "thread":thread, "turn":str::uuid(),
                "message":{"kind":"operation", "operation":operation, "metric_version":1, "fields":fields}}))?;
            Ok(Box::pin(dispatch_using(&registry, current.clone(), actor, request)).await?["result"].clone())
        };
        let december = json!({"mode":"month", "year":2026, "month":12});
        let activity = run(ACCOUNT, json!({"account":"10200", "period":december})).await?;
        assert_eq!(activity["kind"], "result");
        let compared = run(COMPARE, json!({"scope":activity["scope"]})).await?;
        assert_eq!(compared["kind"], "result");
        assert_eq!(compared["target_operation"], ACCOUNT);

        let days = [
            json!({"from":"2026-12-01", "to":"2026-12-01"}),
            json!({"from":"2026-12-02", "to":"2026-12-02"}),
        ];
        let one = json!({"period":{"mode":"ranges", "ranges":days[..1]}});
        assert_eq!(run(PROFIT_AND_LOSS, one).await?["kind"], "result");
        let two = json!({"period":{"mode":"ranges", "ranges":days}});
        assert_eq!(
            run(PROFIT_AND_LOSS, two).await.unwrap_err().to_string(),
            "Too many date ranges: this field accepts at most 1"
        );
        Ok(())
    }

    #[test]
    fn production_needs_both_reviews_and_a_registered_safe_read() {
        let role = WorkspaceRole::Owner;
        for op in books_registry().all() {
            assert!(eligible_operation(op, role, false).is_none());
            assert!(eligible_operation(op, WorkspaceRole::Viewer, true).is_none());
            assert_eq!(
                eligible_operation(op, role, true).is_some(),
                matches!(
                    op.id.as_str(),
                    ACCOUNT
                        | CATEGORY
                        | PROFIT_AND_LOSS
                        | LARGEST_EXPENSE
                        | LARGEST_JOURNAL
                        | COMPARE
                        | BREAKDOWN
                        | EXC_STATEMENT_LINES
                        | EXC_DUPLICATES
                        | EXC_STAGED_MISSING
                        | EXC_STALE_PROPOSALS
                        | CODEMODE_QUERY
                )
            );
        }
        let mut op = eligible_operation(books_registry().get(ACCOUNT).unwrap(), role, true).unwrap();
        assert!(eligible_operation(&op, role, false).is_none());
        op.evidence.push(EvidenceKind::HumanReview);
        assert!(eligible_operation(&op, role, false).is_some());
        assert!(eligible_operation(&op, WorkspaceRole::Viewer, false).is_none());

        let changed = |change: fn(&mut Operation)| {
            let mut op = op.clone();
            change(&mut op);
            op
        };
        for (name, refused) in [
            ("unknown", changed(|op| op.id = "sql.drop_everything".into())),
            ("draft", changed(|op| op.verified = false)),
            ("disabled", changed(|op| op.enabled = false)),
            ("write", changed(|op| op.effect = Effect::DraftWrite)),
            ("high risk", changed(|op| op.risk = Risk::High)),
            ("needs approval", changed(|op| op.approval = Approval::Required)),
        ] {
            for local in [true, false] {
                assert!(eligible_operation(&refused, role, local).is_none(), "{name}");
            }
        }
    }

    #[laravel::test(app = crate::testing::create)]
    async fn workflow_enforces_latency_cap_and_per_step_gate() -> laravel::Result<()> {
        use crate::models::{Workspace, WorkspaceMember};

        crate::seeders::seed_demo_workspaces().await?;
        let workspace: Workspace = db::query!("SELECT * FROM workspaces WHERE slug='manila-trading'")
            .select_one_as()
            .await?
            .unwrap();
        let ws = workspace.id;
        let member: WorkspaceMember =
            db::query!("SELECT * FROM workspace_members WHERE workspace_id={ws} AND role='owner' LIMIT 1")
                .select_one_as()
                .await?
                .unwrap();
        let owner = Owner {
            actor: member.user_id,
            workspace: ws,
            role: WorkspaceRole::Owner,
            thread: str::uuid(),
            turn: str::uuid(),
        };
        let calendar = Calendar::for_workspace(&workspace);
        let period = json!({"mode":"ranges","ranges":[{"from":"2026-12-01","to":"2026-12-14"}]});
        let step0: WorkflowStep = serde_json::from_value(json!({
            "operation": ACCOUNT,
            "metric_version": 1,
            "fields": {"account": "10200", "period": period}
        }))?;
        let step1: WorkflowStep = serde_json::from_value(json!({
            "operation": COMPARE,
            "metric_version": 1,
            "bind": {"scope": {"from_step": 0, "output": "scope"}}
        }))?;

        // Zero-millisecond latency cap stops before step 0 and skips remaining steps.
        let capped = execute_workflow(
            books_registry(),
            owner,
            &workspace.functional_currency,
            calendar,
            vec![step0, step1],
            0,
        )
        .await?;
        assert_eq!(capped["kind"], "workflow");
        assert_eq!(capped["status"], "failed");
        assert_eq!(capped["steps"][0]["status"], "failed");
        assert_eq!(capped["steps"][0]["reason"], "latency_cap");
        assert_eq!(capped["steps"][1]["status"], "skipped");

        // Restricted (approval-required) operation fails its per-step gate and skips later steps.
        let mut restricted = eligible_operation(books_registry().get(COMPARE).unwrap(), owner.role, true).unwrap();
        restricted.risk = Risk::High;
        restricted.approval = Approval::Required;
        restricted.evidence.push(EvidenceKind::HumanReview);
        let allowed_acct = eligible_operation(books_registry().get(ACCOUNT).unwrap(), owner.role, true).unwrap();
        let allowed_bd = eligible_operation(books_registry().get(BREAKDOWN).unwrap(), owner.role, true).unwrap();
        let custom_registry = Registry::new(vec![allowed_acct, restricted, allowed_bd]).unwrap();
        let gated = execute_workflow(
            &custom_registry,
            owner,
            &workspace.functional_currency,
            calendar,
            vec![
                serde_json::from_value(json!({
                    "operation": ACCOUNT,
                    "metric_version": 1,
                    "fields": {"account": "10200", "period": period}
                }))?,
                serde_json::from_value(json!({
                    "operation": COMPARE,
                    "metric_version": 1,
                    "bind": {"scope": {"from_step": 0, "output": "scope"}}
                }))?,
                serde_json::from_value(json!({
                    "operation": BREAKDOWN,
                    "metric_version": 1,
                    "bind": {"scope": {"from_step": 0, "output": "scope"}}
                }))?,
            ],
            WORKFLOW_LATENCY_CAP_MS,
        )
        .await?;
        assert_eq!(gated["status"], "failed");
        assert_eq!(gated["steps"][0]["status"], "done");
        assert_eq!(gated["steps"][1]["status"], "failed");
        assert_eq!(gated["steps"][1]["result"]["kind"], "unavailable");
        assert_eq!(gated["steps"][2]["status"], "skipped");
        Ok(())
    }
}
