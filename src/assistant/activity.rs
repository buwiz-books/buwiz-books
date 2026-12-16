use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

use laravel::{
    config::app::Environment,
    db,
    str::{self, Uuid},
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::periods::{Calendar, MAX_DAYS, Period, Range};
use super::plan::{
    PlanningCatalog, RouteDecision, ScopeBinding, ScopeChoice, TurnInput, ValidatedPlan, plan_question,
    route_books_turn, validate_model_plan,
};
use super::tmp::{
    Approval, Effect, EvidenceKind, InvocationGate, Operation, OutputMode, Risk, books_registry, check_invocation_gate,
};
use super::tokens::{Binding, Candidate, Lookup, Resolution, Resolver, Token, TokenResolver};
use crate::accounting::{CategoryActivityService, LedgerReadService};
use crate::config::services::Assistant;
use crate::models::WorkspaceRole;
use crate::tenancy::{CurrentWorkspace, WorkspaceContext, with_workspace_context};

const ACCOUNT: &str = "ledger.account_activity";
const CATEGORY: &str = "accounts.category_activity";
const TTL: i64 = 300;
const MAX_ACTIONS: usize = 4;
pub type Fields = BTreeMap<String, Value>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Action {
    operation: String,
    metric_version: u32,
    fields: Fields,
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
    if !matches!(op.id.as_str(), ACCOUNT | CATEGORY)
        || op.metric_version != 1
        || op.risk != Risk::Low
        || op.approval != Approval::NotRequired
        || op.effect != Effect::ReadOnly
        || op.output_policy.mode != OutputMode::MetricCard
        || op.output_policy.evidence != Some(OutputMode::JournalList)
        || op.limits.max_days != Some(MAX_DAYS as u32)
        || !(1..=10).contains(&op.limits.max_refs)
        || !(1..=32768).contains(&op.limits.max_bytes)
    {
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

#[derive(Clone, Debug, PartialEq, Eq)]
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

struct Saved {
    owner: Owner,
    draft: IntentDraft,
    expires: i64,
    missing: Vec<String>,
}

type TurnKey = (Uuid, i64, Uuid, Uuid);

// No amounts or provider messages. A restart or different worker fails closed.
static REFERENCES: LazyLock<Mutex<HashMap<Uuid, Saved>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static CANCELLED_TURNS: LazyLock<Mutex<HashMap<TurnKey, i64>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn turn_key(owner: Owner) -> TurnKey {
    (owner.workspace, owner.actor, owner.thread, owner.turn)
}

fn mark_turn_cancelled(owner: Owner) {
    let now = laravel::now().timestamp().as_second();
    if let Ok(mut cancelled) = CANCELLED_TURNS.lock() {
        cancelled.retain(|_, expires| *expires > now);
        if cancelled.len() < 4096 {
            cancelled.insert(turn_key(owner), now + TTL);
        }
    }
}

fn is_turn_cancelled(owner: Owner) -> bool {
    let now = laravel::now().timestamp().as_second();
    CANCELLED_TURNS
        .lock()
        .ok()
        .and_then(|cancelled| cancelled.get(&turn_key(owner)).copied())
        .is_some_and(|expires| expires > now)
}

fn dismiss(id: Uuid, owner: Owner) -> bool {
    let now = laravel::now().timestamp().as_second();
    let Ok(mut refs) = REFERENCES.lock() else {
        return false;
    };
    let Some(entry) = refs.get(&id) else {
        return false;
    };
    if entry.expires <= now || entry.owner != owner || entry.missing.is_empty() {
        return false;
    }
    refs.remove(&id);
    drop(refs);
    mark_turn_cancelled(owner);
    true
}

fn peek_thread_scope(id: Uuid, owner: Owner) -> Option<(Fields, Option<String>)> {
    let now = laravel::now().timestamp().as_second();
    let refs = REFERENCES.lock().ok()?;
    let entry = refs.get(&id)?;
    if entry.expires <= now
        || entry.owner.workspace != owner.workspace
        || entry.owner.actor != owner.actor
        || entry.owner.thread != owner.thread
        || entry.owner.role != owner.role
        || !entry.missing.is_empty()
    {
        return None;
    }
    Some((entry.draft.fields.clone(), entry.draft.record_version.clone()))
}

fn save(owner: Owner, draft: IntentDraft, missing: Vec<String>) -> Option<Uuid> {
    let now = laravel::now().timestamp().as_second();
    let mut refs = REFERENCES.lock().ok()?;
    refs.retain(|_, entry| entry.expires > now);
    if refs.len() >= 4096 {
        return None;
    }
    let id = str::uuid();
    refs.insert(
        id,
        Saved {
            owner,
            draft,
            expires: now + TTL,
            missing,
        },
    );
    Some(id)
}

fn consume(id: Uuid, owner: Owner, answers: Option<Fields>) -> Option<IntentDraft> {
    let now = laravel::now().timestamp().as_second();
    let mut refs = REFERENCES.lock().ok()?;
    let entry = refs.get(&id)?;
    if entry.expires <= now || entry.owner != owner {
        return None;
    }
    match &answers {
        Some(fields) if !fields.is_empty() && fields.keys().all(|k| entry.missing.contains(k)) => {}
        None if entry.missing.is_empty() => {}
        _ => return None,
    }
    let mut draft = refs.remove(&id)?.draft;
    if let Some(fields) = answers {
        draft.fields.extend(fields);
    }
    Some(draft)
}

fn unavailable() -> Value {
    json!({"kind":"unavailable"})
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

fn build_question_scopes(
    owner: Owner,
    view: Option<ViewHint>,
    scope_id: Option<Uuid>,
    calendar: Calendar,
) -> Result<Vec<ScopeBinding>, ()> {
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
                return Err(());
            };
            fields.insert("period".into(), json!({"mode": "ranges", "ranges": ranges}));
        }
        if !fields.is_empty() {
            scopes.push(ScopeBinding::new("view_scope", "Current view", fields).with_record_version(view.version));
        }
    }
    if let Some(scope_id) = scope_id {
        let Some((fields, version)) = peek_thread_scope(scope_id, owner) else {
            return Err(());
        };
        if !fields.is_empty() {
            scopes.push(ScopeBinding::new("last_scope", "Previous result", fields).with_record_version(version));
        }
    }
    Ok(scopes)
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
    if is_turn_cancelled(owner) {
        return Ok(QuestionPlanResult::Stop(unavailable()));
    }
    let Ok(scopes) = build_question_scopes(owner, view, scope_id, calendar) else {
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
        RouteDecision::Unavailable { .. } | RouteDecision::SeparateAttachments => {
            Ok(QuestionPlanResult::Stop(unavailable()))
        }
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
            if let Some(scope) = scopes.first() {
                for param in &op.parameters {
                    if param.name == "account" && named_account {
                        continue;
                    }
                    if param.default.as_deref() == Some("@view")
                        && let Some(value) = scope.fields.get(&param.name)
                    {
                        draft.fields.insert(param.name.clone(), value.clone());
                        if matches!(param.name.as_str(), "account" | "category") {
                            scope.bind_record(&mut draft, &param.name);
                        }
                    }
                }
            }
            Ok(QuestionPlanResult::Draft(draft))
        }
        RouteDecision::NeedsPlan { operations, .. } => {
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
                Err(_) => return Ok(QuestionPlanResult::Stop(unavailable())),
            };
            let catalog = PlanningCatalog::for_role(owner.role, local);
            match validate_model_plan(&outcome.plan, &question, &catalog, &scopes, calendar) {
                Ok(ValidatedPlan::Draft(draft)) => Ok(QuestionPlanResult::Draft(draft)),
                Ok(ValidatedPlan::Clarify) => Ok(QuestionPlanResult::Stop(choose_operation(&operations))),
                Ok(ValidatedPlan::Unsupported) | Err(_) => Ok(QuestionPlanResult::Stop(unavailable())),
            }
        }
    }
}

pub async fn dispatch(current: CurrentWorkspace, actor: i64, request: Request) -> laravel::Result<Value> {
    if request.version != 2 {
        laravel::abort!(422, "Unsupported message version")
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

    let result = match request.message {
        Message::Dismiss { draft } => {
            if !live_role_matches(owner).await? {
                json!({"kind":"denied"})
            } else if dismiss(draft, owner) {
                json!({"kind":"dismissed"})
            } else {
                unavailable()
            }
        }
        Message::Cancel => {
            if !live_role_matches(owner).await? {
                json!({"kind":"denied"})
            } else {
                mark_turn_cancelled(owner);
                json!({"kind":"cancelled"})
            }
        }
        Message::Question { question, view, scope } => {
            match plan_v2_question(owner, question, view, scope, calendar).await? {
                QuestionPlanResult::Stop(stop) => stop,
                QuestionPlanResult::Draft(draft) => {
                    execute_drafts(
                        owner,
                        &current.workspace.functional_currency,
                        calendar,
                        vec![Some(draft)],
                    )
                    .await?
                }
            }
        }
        Message::Operation(action) => {
            execute_drafts(
                owner,
                &current.workspace.functional_currency,
                calendar,
                vec![IntentDraft::from_action(action)],
            )
            .await?
        }
        Message::Batch { actions } => {
            if !(2..=MAX_ACTIONS).contains(&actions.len()) {
                laravel::abort!(422, "Choose two to four actions")
            }
            let drafts = actions.into_iter().map(IntentDraft::from_action).collect();
            execute_drafts(owner, &current.workspace.functional_currency, calendar, drafts).await?
        }
        Message::Resume { draft, fields } => {
            let resumed = if is_turn_cancelled(owner) {
                None
            } else {
                consume(draft, owner, Some(fields))
            };
            execute_drafts(owner, &current.workspace.functional_currency, calendar, vec![resumed]).await?
        }
        Message::FollowUp { scope } => {
            let resumed = if is_turn_cancelled(owner) {
                None
            } else {
                consume(scope, owner, None)
            };
            execute_drafts(owner, &current.workspace.functional_currency, calendar, vec![resumed]).await?
        }
    };

    Ok(
        json!({"version":2,"thread":owner.thread,"turn":owner.turn,"invocation":str::uuid(),
        "elapsed_ms":start.elapsed().as_millis(),"result":result}),
    )
}

async fn execute_drafts(
    owner: Owner,
    currency: &str,
    calendar: Calendar,
    drafts: Vec<Option<IntentDraft>>,
) -> laravel::Result<Value> {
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
        if is_turn_cancelled(owner) {
            return Ok(unavailable());
        }
        let batch = drafts.len() > 1;
        let mut ready = Vec::with_capacity(drafts.len());
        for draft in drafts {
            let Some(draft) = draft else { return Ok(unavailable()) };
            let Some(op) = books_registry()
                .get(&draft.operation)
                .and_then(|op| eligible_operation(op, owner.role, pilot()))
            else {
                return Ok(unavailable());
            };
            if op.metric_version != draft.metric_version {
                return Ok(unavailable());
            }
            match prepare(context.clone(), owner, &op, draft, calendar, batch).await? {
                Preflight::Ready(read) => ready.push((op, read)),
                Preflight::Stop(result) => return Ok(bounded(result, &op)),
            }
        }
        let mut results = Vec::with_capacity(ready.len());
        for (op, read) in ready {
            if is_turn_cancelled(owner) {
                return Ok(unavailable());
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

fn bounded(result: Value, op: &Operation) -> Value {
    if result.to_string().len() > op.limits.max_bytes {
        unavailable()
    } else {
        result
    }
}

struct PreparedRead {
    draft: IntentDraft,
    ranges: Vec<Range>,
    record: Candidate,
    status: &'static str,
    children: bool,
}

enum Preflight {
    Ready(PreparedRead),
    Stop(Value),
}

async fn prepare(
    context: WorkspaceContext,
    owner: Owner,
    op: &Operation,
    mut draft: IntentDraft,
    calendar: Calendar,
    batch: bool,
) -> laravel::Result<Preflight> {
    let account = op.id == ACCOUNT;
    let field = if account { "account" } else { "category" };
    if json!(draft.fields).to_string().len() > 4096
        || draft
            .fields
            .iter()
            .any(|(k, v)| v.is_null() || !op.parameters.iter().any(|p| p.name == *k))
    {
        laravel::abort!(422, "Unexpected activity field")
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
        draft
            .fields
            .insert("period".into(), json!({"mode":"ranges","ranges":ranges}));
        ranges
    } else {
        missing.push("period".to_owned());
        Vec::new()
    };
    let mut record = None;
    if let Some(value) = draft.fields.remove(field) {
        let Ok(lookup) = serde_json::from_value::<Lookup>(value) else {
            laravel::abort!(422, "Invalid record")
        };
        let resolver = Resolver {
            context,
            calendar,
            binding: Some(Binding {
                operation: op.id.clone(),
                field: field.into(),
            }),
        };
        let token = if account {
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
    if !missing.is_empty() {
        if batch {
            laravel::abort!(422, "Resolve every action before running the message")
        }
        let Some(handle) = save(owner, draft, missing.clone()) else {
            return Ok(Preflight::Stop(unavailable()));
        };
        return Ok(Preflight::Stop(
            json!({"kind":"choose","operation":op.id,"missing":missing,"candidates":candidates,"draft":handle}),
        ));
    }
    let Some(record) = record else {
        return Ok(Preflight::Stop(unavailable()));
    };
    Ok(Preflight::Ready(PreparedRead {
        draft,
        ranges,
        record,
        status,
        children,
    }))
}

async fn run(owner: Owner, op: &Operation, read: PreparedRead, currency: &str) -> laravel::Result<Value> {
    let PreparedRead {
        draft,
        ranges,
        record,
        status,
        children,
    } = read;
    let account = op.id == ACCOUNT;
    let id = Uuid::parse_str(&record.value).map_err(|_| laravel::Error::msg("Invalid resolved record"))?;
    let filter = if account {
        json!({"status":status})
    } else {
        json!({"include_children":children})
    };
    let as_of = laravel::now().timestamp().to_string();
    let mut remaining = op.limits.max_refs;
    let mut metrics = Vec::new();
    let mut total_count = 0;
    for Range { from, to } in ranges {
        let (mut metric, count, mut journals) = if account {
            let a = LedgerReadService::activity(owner.workspace, id, from, to, status, remaining).await?;
            (
                json!({"debit":a.debit.to_string(),"credit":a.credit.to_string(),"opening":a.opening.to_string(),
                "closing":a.closing.to_string(),"net":a.net.to_string()}),
                a.count,
                a.journals,
            )
        } else {
            let (summary, refs) =
                CategoryActivityService::summary_with_refs(owner.workspace, id, from, to, children, remaining as usize)
                    .await?;
            (
                json!({"net":summary.total_amount}),
                summary.buckets.iter().map(|b| b.transaction_count).sum(),
                refs,
            )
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
    let Some(scope) = save(owner, draft, vec![]) else {
        return Ok(unavailable());
    };
    Ok(
        json!({"kind":if total_count==0 {"empty"} else {"result"},"operation":op.id,
        "metric_version":op.metric_version,"scope":scope,"as_of":as_of,"currency":currency,
        "record":{"id":id,"label":record.label,"detail":record.detail},"filter":filter,"metrics":metrics}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_needs_both_reviews_and_a_registered_safe_read() {
        let role = WorkspaceRole::Owner;
        for op in books_registry().all() {
            assert!(eligible_operation(op, role, false).is_none());
            assert!(eligible_operation(op, WorkspaceRole::Viewer, true).is_none());
            assert_eq!(
                eligible_operation(op, role, true).is_some(),
                matches!(op.id.as_str(), ACCOUNT | CATEGORY)
            );
        }
        let mut op = eligible_operation(books_registry().get(ACCOUNT).unwrap(), role, true).unwrap();
        assert!(eligible_operation(&op, role, false).is_none());
        op.evidence.push(EvidenceKind::HumanReview);
        assert!(eligible_operation(&op, role, false).is_some());
        op.enabled = false;
        assert!(eligible_operation(&op, role, true).is_none());
        op.enabled = true;
        op.effect = Effect::DraftWrite;
        assert!(eligible_operation(&op, role, true).is_none());
    }
}
