//! Approval-gated assistant memories and `memory:preferences` resolver (F9.3).
//!
//! Memories are strictly user preferences and non-authoritative notes scoped to
//! `(workspace_id, actor_id)` with PostgreSQL RLS. New memories are NEVER learned
//! silently: creation requires an explicit two-step server-bound approval
//! (`propose_memory` -> `approve_memory` with a one-time nonce and TTL).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use laravel::db;
use laravel::str::{self, Uuid};
use laravel::time::Timestamp;
use serde::Serialize;

use crate::models::WorkspaceRole;
use crate::tenancy::with_workspace_context;

const MAX_MEMORIES: i64 = 50;
const MAX_RESOLVED_PREFERENCES: i64 = 20;
const MAX_KEY_CHARS: usize = 80;
const MAX_VALUE_CHARS: usize = 500;
const PROPOSAL_TTL_SECS: u64 = 300;
const MAX_PENDING_PER_ACTOR: usize = 16;
const MAX_PENDING_GLOBAL: usize = 4096;

#[derive(Debug, Serialize, db::FromRow)]
pub struct MemorySummary {
    pub id: Uuid,
    pub key: String,
    pub value: String,
    pub kind: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, Serialize)]
pub struct MemoryProposal {
    pub proposal_id: Uuid,
    pub nonce: String,
    pub key: String,
    pub value: String,
    pub kind: String,
    pub expires_in_secs: u64,
}

#[derive(Debug, Serialize)]
pub struct PreferenceEntry {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Serialize)]
pub struct MemoryPreferencesSnapshot {
    pub resolver: &'static str,
    pub authoritative: bool,
    pub preferences: Vec<PreferenceEntry>,
}

#[derive(Clone)]
struct PendingProposal {
    workspace: Uuid,
    actor: i64,
    nonce: String,
    key: String,
    value: String,
    kind: String,
    expires_at: Instant,
}

fn proposals() -> &'static Mutex<HashMap<Uuid, PendingProposal>> {
    static PROPOSALS: OnceLock<Mutex<HashMap<Uuid, PendingProposal>>> = OnceLock::new();
    PROPOSALS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn normalize_key(raw: &str) -> laravel::Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_KEY_CHARS {
        laravel::abort!(422, "Memory key must be between 1 and 80 characters");
    }
    Ok(trimmed.to_string())
}

fn normalize_value(raw: &str) -> laravel::Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_VALUE_CHARS {
        laravel::abort!(422, "Memory value must be between 1 and 500 characters");
    }
    Ok(trimmed.to_string())
}

fn normalize_kind(raw: Option<&str>) -> laravel::Result<String> {
    match raw.map(str::trim).unwrap_or("preference") {
        "preference" => Ok("preference".to_string()),
        "note" => Ok("note".to_string()),
        _ => laravel::abort!(422, "Memory kind must be 'preference' or 'note'"),
    }
}

/// Creates a short-lived pending memory proposal without writing to PostgreSQL.
///
/// The memory is persisted only when the same actor explicitly approves the
/// returned `(proposal_id, nonce)` before expiry.
pub fn propose_memory(
    workspace: Uuid,
    actor: i64,
    key: &str,
    value: &str,
    kind: Option<&str>,
) -> laravel::Result<MemoryProposal> {
    let key = normalize_key(key)?;
    let value = normalize_value(value)?;
    let kind = normalize_kind(kind)?;
    let proposal_id = str::uuid();
    let nonce = format!("{}{}", str::uuid().simple(), str::uuid().simple());
    let now = Instant::now();

    let mut guard = proposals().lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|_, p| p.expires_at > now);
    let actor_count = guard
        .values()
        .filter(|p| p.workspace == workspace && p.actor == actor)
        .count();
    if actor_count >= MAX_PENDING_PER_ACTOR
        && let Some(oldest) = guard
            .iter()
            .filter(|(_, p)| p.workspace == workspace && p.actor == actor)
            .min_by_key(|(_, p)| p.expires_at)
            .map(|(id, _)| *id)
    {
        guard.remove(&oldest);
    }
    if guard.len() >= MAX_PENDING_GLOBAL {
        laravel::abort!(429, "Too many pending memory proposals; try again shortly");
    }
    guard.insert(
        proposal_id,
        PendingProposal {
            workspace,
            actor,
            nonce: nonce.clone(),
            key: key.clone(),
            value: value.clone(),
            kind: kind.clone(),
            expires_at: now + Duration::from_secs(PROPOSAL_TTL_SECS),
        },
    );

    Ok(MemoryProposal {
        proposal_id,
        nonce,
        key,
        value,
        kind,
        expires_in_secs: PROPOSAL_TTL_SECS,
    })
}

/// Dismisses a pending proposal owned by `(workspace, actor)`. Saves nothing.
pub fn dismiss_memory_proposal(workspace: Uuid, actor: i64, proposal_id: Uuid) -> bool {
    let now = Instant::now();
    let mut guard = proposals().lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|_, p| p.expires_at > now);
    let owns = guard
        .get(&proposal_id)
        .is_some_and(|p| p.workspace == workspace && p.actor == actor);
    if owns {
        guard.remove(&proposal_id);
        true
    } else {
        false
    }
}

/// Consumes a one-time pending proposal bound to `(workspace, actor, nonce)`
/// and persists the memory under RLS.
pub async fn approve_memory(
    workspace: Uuid,
    actor: i64,
    role: WorkspaceRole,
    proposal_id: Uuid,
    nonce: &str,
) -> laravel::Result<MemorySummary> {
    let pending = {
        let now = Instant::now();
        let mut guard = proposals().lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, p| p.expires_at > now);
        let valid = guard
            .get(&proposal_id)
            .is_some_and(|p| p.workspace == workspace && p.actor == actor && constant_time_eq(&p.nonce, nonce));
        if !valid {
            laravel::abort!(403, "Memory approval is invalid or expired");
        }
        guard.remove(&proposal_id).unwrap()
    };

    let restore = pending.clone();
    let id = str::uuid();
    let key = pending.key;
    let value = pending.value;
    let kind = pending.kind;

    with_workspace_context(workspace, Some(actor), role, async move |_| {
        let existing: Option<Uuid> = db::query!(
            "SELECT id FROM assistant_memories
             WHERE workspace_id = {workspace}
               AND actor_id = {actor}
               AND kind = {kind}
               AND key = {key}"
        )
        .scalar()
        .await?;
        if existing.is_none() {
            let count: i64 = db::query!(
                "SELECT COUNT(*) FROM assistant_memories
                 WHERE workspace_id = {workspace}
                   AND actor_id = {actor}"
            )
            .scalar()
            .await?
            .unwrap_or(0);
            if count >= MAX_MEMORIES {
                if restore.expires_at > Instant::now() {
                    let mut guard = proposals().lock().unwrap_or_else(|e| e.into_inner());
                    guard.insert(proposal_id, restore);
                }
                laravel::abort!(
                    422,
                    "Memory limit reached (50). Delete an existing memory before saving a new one."
                );
            }
        }
        let Some(memory) = db::query!(
            "INSERT INTO assistant_memories (id, workspace_id, actor_id, key, value, kind)
             VALUES ({id}, {workspace}, {actor}, {key}, {value}, {kind})
             ON CONFLICT (workspace_id, actor_id, kind, key) DO UPDATE SET
                value = EXCLUDED.value,
                updated_at = NOW()
             RETURNING id, key, value, kind, created_at, updated_at"
        )
        .insert_returning_as::<MemorySummary>()
        .await?
        else {
            laravel::abort!(500, "Failed to persist memory");
        };
        Ok(memory)
    })
    .await
}

pub async fn list_memories(workspace: Uuid, actor: i64, role: WorkspaceRole) -> laravel::Result<Vec<MemorySummary>> {
    with_workspace_context(workspace, Some(actor), role, async move |_| {
        db::query!(
            "SELECT id, key, value, kind, created_at, updated_at
             FROM assistant_memories
             WHERE workspace_id = {workspace}
               AND actor_id = {actor}
             ORDER BY updated_at DESC
             LIMIT {MAX_MEMORIES}"
        )
        .select_as()
        .await
    })
    .await
}

pub async fn update_memory(
    workspace: Uuid,
    actor: i64,
    role: WorkspaceRole,
    memory_id: Uuid,
    value: &str,
) -> laravel::Result<MemorySummary> {
    let value = normalize_value(value)?;
    with_workspace_context(workspace, Some(actor), role, async move |_| {
        let updated: Option<MemorySummary> = db::query!(
            "UPDATE assistant_memories
             SET value = {value}, updated_at = NOW()
             WHERE id = {memory_id}
               AND workspace_id = {workspace}
               AND actor_id = {actor}
             RETURNING id, key, value, kind, created_at, updated_at"
        )
        .update_returning_as()
        .await?;
        match updated {
            Some(memory) => Ok(memory),
            None => laravel::abort!(404, "Memory not found"),
        }
    })
    .await
}

pub async fn delete_memory(workspace: Uuid, actor: i64, role: WorkspaceRole, memory_id: Uuid) -> laravel::Result<()> {
    with_workspace_context(workspace, Some(actor), role, async move |_| {
        let deleted = db::query!(
            "DELETE FROM assistant_memories
             WHERE id = {memory_id}
               AND workspace_id = {workspace}
               AND actor_id = {actor}"
        )
        .delete()
        .await?;
        if deleted == 0 {
            laravel::abort!(404, "Memory not found");
        }
        Ok(())
    })
    .await
}

#[derive(Debug, db::FromRow)]
struct PrefRow {
    key: String,
    value: String,
}

/// Resolves the `memory:preferences` context token for `(workspace, actor)`.
///
/// Explicitly marked `authoritative = false` so callers never confuse user
/// preferences with verified Books financial ground truth.
pub async fn resolve_preferences(
    workspace: Uuid,
    actor: i64,
    role: WorkspaceRole,
) -> laravel::Result<MemoryPreferencesSnapshot> {
    let rows: Vec<PrefRow> = with_workspace_context(workspace, Some(actor), role, async move |_| {
        db::query!(
            "SELECT key, value
             FROM assistant_memories
             WHERE workspace_id = {workspace}
               AND actor_id = {actor}
               AND kind = 'preference'
             ORDER BY updated_at DESC
             LIMIT {MAX_RESOLVED_PREFERENCES}"
        )
        .select_as()
        .await
    })
    .await?;

    Ok(MemoryPreferencesSnapshot {
        resolver: "memory:preferences",
        authoritative: false,
        preferences: rows
            .into_iter()
            .map(|r| PreferenceEntry {
                key: r.key,
                value: r.value,
            })
            .collect(),
    })
}
