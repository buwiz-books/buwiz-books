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
use super::tmp::{Approval, Effect, EvidenceKind, Operation, OutputMode, Risk, books_registry, check_invocation_gate};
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

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Message {
    Operation(Action),
    Batch { actions: Vec<Action> },
    Resume { draft: Uuid, fields: Fields },
    FollowUp { scope: Uuid },
    Question { question: String },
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
        || !op.policy.allows(role)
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
    (check_invocation_gate(&op, false).allowed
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

// No amounts or provider messages. A restart or different worker fails closed.
static REFERENCES: LazyLock<Mutex<HashMap<Uuid, Saved>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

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
    let result = with_workspace_context(owner.workspace, Some(actor), owner.role, async move |context| {
        let ws = owner.workspace;
        let role: Option<String> =
            db::query!("SELECT role FROM workspace_members WHERE workspace_id={ws} AND user_id={actor} FOR SHARE")
                .scalar()
                .await?;
        if role.as_deref() != Some(owner.role.as_str()) {
            return Ok(json!({"kind":"denied"}));
        }
        let drafts = match request.message {
            Message::Operation(action) => vec![IntentDraft::from_action(action)],
            Message::Batch { actions } => {
                if !(2..=MAX_ACTIONS).contains(&actions.len()) {
                    laravel::abort!(422, "Choose two to four actions")
                }
                actions.into_iter().map(IntentDraft::from_action).collect()
            }
            Message::Resume { draft, fields } => vec![consume(draft, owner, Some(fields))],
            Message::FollowUp { scope } => vec![consume(scope, owner, None)],
            Message::Question { question } => {
                if question.trim().is_empty() || question.len() > 4000 {
                    laravel::abort!(422, "Invalid question")
                }
                return Ok(unavailable());
            }
        };
        let calendar = Calendar::for_workspace(&current.workspace);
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
            let result = run(owner, &op, read, &current.workspace.functional_currency).await?;
            let result = bounded(result, &op);
            if !batch || result["kind"] == "unavailable" {
                return Ok(result);
            }
            results.push(result);
        }
        Ok(json!({"kind":"batch","results":results}))
    })
    .await?;
    Ok(
        json!({"version":2,"thread":owner.thread,"turn":owner.turn,"invocation":str::uuid(),
        "elapsed_ms":start.elapsed().as_millis(),"result":result}),
    )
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
