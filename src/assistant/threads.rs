//! Saved assistant threads and turns (F9.1–F9.2).
//!
//! Stores only questions, resolved non-financial tokens, and run envelope
//! references (never verified financial answer bodies). Protected by RLS and
//! actor ownership with a 30-day retention window.

use laravel::db;
use laravel::str::{self, Uuid};
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::models::WorkspaceRole;
use crate::tenancy::{with_admin_context, with_workspace_context};

const MAX_THREADS: i64 = 50;
const MAX_TURNS: i64 = 200;
const MAX_TITLE_CHARS: usize = 120;
const MAX_QUESTION_CHARS: usize = 4000;

#[derive(Debug, Serialize, db::FromRow)]
pub struct ThreadSummary {
    pub id: Uuid,
    pub title: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub expires_at: Timestamp,
}

#[derive(Debug, db::FromRow)]
struct TurnRow {
    id: Uuid,
    invocation_id: Option<Uuid>,
    question: String,
    operation: Option<String>,
    result_kind: Option<String>,
    tokens: Value,
    scope_ref: Option<Uuid>,
    scope_expires_at: Option<Timestamp>,
    elapsed_ms: Option<i32>,
    created_at: Timestamp,
}

#[derive(Debug, Serialize)]
pub struct TurnSummary {
    pub id: Uuid,
    pub invocation_id: Option<Uuid>,
    pub question: String,
    pub operation: Option<String>,
    pub result_kind: Option<String>,
    pub tokens: Value,
    pub scope_ref: Option<Uuid>,
    pub scope_expires_at: Option<Timestamp>,
    pub scope_expired: bool,
    pub elapsed_ms: Option<i32>,
    pub created_at: Timestamp,
}

#[derive(Debug, Serialize)]
pub struct ThreadDetail {
    pub thread: ThreadSummary,
    pub turns: Vec<TurnSummary>,
}

pub struct RecordTurn {
    pub thread_id: Uuid,
    pub turn_id: Uuid,
    pub invocation_id: Option<Uuid>,
    pub question: String,
    pub operation: Option<String>,
    pub result_kind: Option<String>,
    pub tokens: Value,
    pub scope_ref: Option<Uuid>,
    pub scope_ttl_secs: Option<i64>,
    pub elapsed_ms: Option<i32>,
}

fn normalize_title(raw: &str) -> laravel::Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_TITLE_CHARS {
        laravel::abort!(422, "Thread title must be between 1 and 120 characters");
    }
    Ok(trimmed.to_string())
}

fn default_title(question: &str) -> String {
    let trimmed = question.trim();
    if trimmed.is_empty() {
        return "New thread".to_string();
    }
    let truncated: String = trimmed.chars().take(80).collect();
    truncated
}

pub async fn list_threads(workspace: Uuid, actor: i64, role: WorkspaceRole) -> laravel::Result<Vec<ThreadSummary>> {
    with_workspace_context(workspace, Some(actor), role, async move |_| {
        db::query!(
            "SELECT id, title, created_at, updated_at, expires_at
             FROM assistant_threads
             WHERE workspace_id = {workspace}
               AND actor_id = {actor}
               AND expires_at > NOW()
             ORDER BY updated_at DESC
             LIMIT {MAX_THREADS}"
        )
        .select_as()
        .await
    })
    .await
}

pub async fn show_thread(
    workspace: Uuid,
    actor: i64,
    role: WorkspaceRole,
    thread_id: Uuid,
) -> laravel::Result<ThreadDetail> {
    with_workspace_context(workspace, Some(actor), role, async move |_| {
        let Some(thread) = db::query!(
            "SELECT id, title, created_at, updated_at, expires_at
             FROM assistant_threads
             WHERE id = {thread_id}
               AND workspace_id = {workspace}
               AND actor_id = {actor}
               AND expires_at > NOW()"
        )
        .select_one_as::<ThreadSummary>()
        .await?
        else {
            laravel::abort!(404, "Thread not found");
        };

        let rows = db::query!(
            "SELECT id, invocation_id, question, operation, result_kind, tokens,
                    scope_ref, scope_expires_at, elapsed_ms, created_at
             FROM assistant_turns
             WHERE thread_id = {thread_id}
               AND workspace_id = {workspace}
               AND actor_id = {actor}
             ORDER BY created_at DESC, id DESC
             LIMIT {MAX_TURNS}"
        )
        .select_as::<TurnRow>()
        .await?;

        let now = Timestamp::now();
        let turns = rows
            .into_iter()
            .rev()
            .map(|r| {
                let scope_expired = match (r.scope_ref, r.scope_expires_at) {
                    (Some(_), Some(exp)) => exp <= now,
                    (Some(_), None) => true,
                    (None, _) => false,
                };
                TurnSummary {
                    id: r.id,
                    invocation_id: r.invocation_id,
                    question: r.question,
                    operation: r.operation,
                    result_kind: r.result_kind,
                    tokens: r.tokens,
                    scope_ref: r.scope_ref,
                    scope_expires_at: r.scope_expires_at,
                    scope_expired,
                    elapsed_ms: r.elapsed_ms,
                    created_at: r.created_at,
                }
            })
            .collect();

        Ok(ThreadDetail { thread, turns })
    })
    .await
}

pub async fn create_thread(
    workspace: Uuid,
    actor: i64,
    role: WorkspaceRole,
    title: &str,
) -> laravel::Result<ThreadSummary> {
    let title = normalize_title(title)?;
    let id = str::uuid();
    with_workspace_context(workspace, Some(actor), role, async move |_| {
        let Some(thread) = db::query!(
            "INSERT INTO assistant_threads (id, workspace_id, actor_id, title)
             VALUES ({id}, {workspace}, {actor}, {title})
             RETURNING id, title, created_at, updated_at, expires_at"
        )
        .insert_returning_as::<ThreadSummary>()
        .await?
        else {
            laravel::abort!(500, "Failed to create thread");
        };
        Ok(thread)
    })
    .await
}

pub async fn rename_thread(
    workspace: Uuid,
    actor: i64,
    role: WorkspaceRole,
    thread_id: Uuid,
    title: &str,
) -> laravel::Result<ThreadSummary> {
    let title = normalize_title(title)?;
    with_workspace_context(workspace, Some(actor), role, async move |_| {
        let updated: Option<ThreadSummary> = db::query!(
            "UPDATE assistant_threads
             SET title = {title}, updated_at = NOW()
             WHERE id = {thread_id}
               AND workspace_id = {workspace}
               AND actor_id = {actor}
               AND expires_at > NOW()
             RETURNING id, title, created_at, updated_at, expires_at"
        )
        .update_returning_as()
        .await?;
        match updated {
            Some(thread) => Ok(thread),
            None => laravel::abort!(404, "Thread not found"),
        }
    })
    .await
}

pub async fn delete_thread(workspace: Uuid, actor: i64, role: WorkspaceRole, thread_id: Uuid) -> laravel::Result<()> {
    with_workspace_context(workspace, Some(actor), role, async move |_| {
        let deleted = db::query!(
            "DELETE FROM assistant_threads
             WHERE id = {thread_id}
               AND workspace_id = {workspace}
               AND actor_id = {actor}"
        )
        .delete()
        .await?;
        if deleted == 0 {
            laravel::abort!(404, "Thread not found");
        }
        Ok(())
    })
    .await
}

pub async fn record_turn(workspace: Uuid, actor: i64, role: WorkspaceRole, turn: RecordTurn) -> laravel::Result<()> {
    let question: String = turn.question.trim().chars().take(MAX_QUESTION_CHARS).collect();
    let title = default_title(&question);
    let thread_id = turn.thread_id;
    let turn_id = turn.turn_id;
    let invocation_id = turn.invocation_id;
    let operation = turn.operation;
    let result_kind = turn.result_kind;
    let tokens = turn.tokens;
    let scope_ref = turn.scope_ref;
    let scope_ttl_secs = turn.scope_ttl_secs;
    let elapsed_ms = turn.elapsed_ms;

    with_workspace_context(workspace, Some(actor), role, async move |_| {
        db::query!(
            "DELETE FROM assistant_threads
             WHERE id = {thread_id}
               AND workspace_id = {workspace}
               AND actor_id = {actor}
               AND expires_at <= NOW()"
        )
        .delete()
        .await?;

        let existing: Option<Uuid> = db::query!(
            "SELECT id FROM assistant_threads
             WHERE id = {thread_id}
               AND workspace_id = {workspace}
               AND actor_id = {actor}"
        )
        .scalar()
        .await?;

        if existing.is_some() {
            db::query!(
                "UPDATE assistant_threads
                 SET updated_at = NOW(),
                     expires_at = GREATEST(expires_at, NOW() + INTERVAL '30 days')
                 WHERE id = {thread_id}
                   AND workspace_id = {workspace}
                   AND actor_id = {actor}"
            )
            .update()
            .await?;
        } else {
            let inserted: Option<Uuid> = db::query!(
                "INSERT INTO assistant_threads (id, workspace_id, actor_id, title)
                 VALUES ({thread_id}, {workspace}, {actor}, {title})
                 ON CONFLICT (id) DO NOTHING
                 RETURNING id"
            )
            .scalar()
            .await?;
            if inserted.is_none() {
                // Thread ID belongs to another actor/workspace — fail closed without writing.
                return Ok(());
            }
        }

        let scope_expires_at = match (scope_ref, scope_ttl_secs) {
            (Some(_), Some(secs)) if secs > 0 => Some(Timestamp::now() + std::time::Duration::from_secs(secs as u64)),
            _ => None,
        };

        db::query!(
            "INSERT INTO assistant_turns
                (id, thread_id, workspace_id, actor_id, invocation_id, question,
                 operation, result_kind, tokens, scope_ref, scope_expires_at, elapsed_ms)
             VALUES
                ({turn_id}, {thread_id}, {workspace}, {actor}, {invocation_id}, {question},
                 {operation}, {result_kind}, {tokens}, {scope_ref}, {scope_expires_at}, {elapsed_ms})
             ON CONFLICT (id) DO UPDATE SET
                invocation_id = EXCLUDED.invocation_id,
                operation = COALESCE(EXCLUDED.operation, assistant_turns.operation),
                result_kind = EXCLUDED.result_kind,
                tokens = EXCLUDED.tokens,
                scope_ref = EXCLUDED.scope_ref,
                scope_expires_at = EXCLUDED.scope_expires_at,
                elapsed_ms = EXCLUDED.elapsed_ms
             WHERE assistant_turns.thread_id = {thread_id}
               AND assistant_turns.workspace_id = {workspace}
               AND assistant_turns.actor_id = {actor}
               AND (
                   assistant_turns.result_kind NOT IN ('result', 'batch', 'workflow')
                   OR EXCLUDED.result_kind IN ('result', 'batch', 'workflow')
               )"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await
}

/// The title of every thread with the words of an evening. It never has a word of them.
const EVENING_TITLE: &str = "What you said about an evening";

/// Keeps the words of a person about one evening: one thread for an evening, and one turn for each time. It writes in the
/// caller's transaction. Like every thread, only its person can read it, and it goes 30 days after its last turn.
pub(crate) async fn keep_words_of_an_evening(
    workspace: Uuid,
    actor: i64,
    evening: (Uuid, Date),
    turn_id: Uuid,
    words: &str,
) -> laravel::Result<()> {
    let (shop_id, day) = evening;
    let thread_id = id_from(&format!("evening {workspace} {actor} {shop_id} {day}"));
    db::query!(
        "DELETE FROM assistant_threads
         WHERE id = {thread_id} AND workspace_id = {workspace} AND actor_id = {actor} AND expires_at <= NOW()"
    )
    .delete()
    .await?;
    db::query!(
        "INSERT INTO assistant_threads (id, workspace_id, actor_id, title)
         VALUES ({thread_id}, {workspace}, {actor}, {EVENING_TITLE})
         ON CONFLICT (id) DO UPDATE SET updated_at = NOW(), expires_at = NOW() + INTERVAL '30 days'"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO assistant_turns (id, thread_id, workspace_id, actor_id, question)
         VALUES ({turn_id}, {thread_id}, {workspace}, {actor}, {words})"
    )
    .insert()
    .await?;
    Ok(())
}

/// An ID that is always the same for the same text, so nothing has to remember it.
pub(crate) fn id_from(text: &str) -> Uuid {
    let digest = Sha256::digest(text);
    Uuid::from_slice(&digest[..16]).expect("a UUID has 16 bytes")
}

pub async fn sweep_all_expired_threads() -> laravel::Result<u64> {
    with_admin_context(async move || {
        db::query!("DELETE FROM assistant_threads WHERE expires_at <= NOW()")
            .delete()
            .await
    })
    .await
}

pub async fn sweep_all_expired_ephemeral() -> laravel::Result<u64> {
    let now = laravel::now().timestamp();
    with_admin_context(async move || {
        let refs = db::query!("DELETE FROM assistant_ephemeral_refs WHERE expires_at <= {now}")
            .delete()
            .await?;
        let cancelled = db::query!("DELETE FROM assistant_cancelled_turns WHERE expires_at <= {now}")
            .delete()
            .await?;
        let proposals = db::query!("DELETE FROM assistant_memory_proposals WHERE expires_at <= {now}")
            .delete()
            .await?;
        Ok(refs + cancelled + proposals)
    })
    .await
}

/// Deletes what the assistant kept for people who left the workspace. Nobody else can see or delete it.
async fn sweep_former_members() -> laravel::Result<()> {
    with_admin_context(async move || {
        db::query!(
            "DELETE FROM assistant_threads kept
             WHERE NOT EXISTS (SELECT 1 FROM workspace_members member
                               WHERE member.workspace_id = kept.workspace_id AND member.user_id = kept.actor_id)"
        )
        .delete()
        .await?;
        db::query!(
            "DELETE FROM assistant_memories kept
             WHERE NOT EXISTS (SELECT 1 FROM workspace_members member
                               WHERE member.workspace_id = kept.workspace_id AND member.user_id = kept.actor_id)"
        )
        .delete()
        .await?;
        db::query!(
            "DELETE FROM assistant_runs kept
             WHERE NOT EXISTS (SELECT 1 FROM workspace_members member
                               WHERE member.workspace_id = kept.workspace_id AND member.user_id = kept.actor_id)"
        )
        .delete()
        .await?;
        Ok(())
    })
    .await
}

pub async fn sweep_expired_threads_task() -> laravel::Result<()> {
    sweep_former_members().await?;
    let _ = sweep_all_expired_threads().await?;
    let _ = sweep_all_expired_ephemeral().await?;
    Ok(())
}
