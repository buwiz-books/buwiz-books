//! Approval-gated assistant memories and `memory:preferences` resolver (F9.3).
//!
//! Memories are strictly user preferences and non-authoritative notes scoped to
//! `(workspace_id, actor_id)` with PostgreSQL RLS. New memories are NEVER learned
//! silently: creation requires an explicit two-step server-bound approval
//! (`propose_memory` -> `approve_memory` with a one-time nonce and TTL).

use std::time::Duration;

use laravel::db;
use laravel::str::{self, Uuid};
use laravel::time::Timestamp;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::models::WorkspaceRole;
use crate::tenancy::with_workspace_context;

const MAX_MEMORIES: i64 = 50;
const MAX_RESOLVED_PREFERENCES: i64 = 20;
const MAX_KEY_CHARS: usize = 80;
const MAX_VALUE_CHARS: usize = 500;
const PROPOSAL_TTL_SECS: u64 = 300;
const MAX_PENDING_PER_ACTOR: i64 = 16;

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

#[derive(db::FromRow)]
struct ConsumedProposal {
    key: String,
    value: String,
    kind: String,
}

fn sha256_hex(input: &str) -> String {
    hex::encode(Sha256::digest(input.as_bytes()))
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

/// Creates a short-lived pending memory proposal in PostgreSQL under RLS without
/// writing to `assistant_memories`.
///
/// The memory is persisted only when the same actor explicitly approves the
/// returned `(proposal_id, nonce)` before expiry, even across worker processes.
pub async fn propose_memory(
    workspace: Uuid,
    actor: i64,
    role: WorkspaceRole,
    key: &str,
    value: &str,
    kind: Option<&str>,
) -> laravel::Result<MemoryProposal> {
    let key = normalize_key(key)?;
    let value = normalize_value(value)?;
    let kind = normalize_kind(kind)?;
    let proposal_id = str::uuid();
    let nonce = format!("{}{}", str::uuid().simple(), str::uuid().simple());
    let nonce_hash = sha256_hex(&nonce);
    let now = laravel::now().timestamp();
    let expires_at = now + Duration::from_secs(PROPOSAL_TTL_SECS);
    let keep = MAX_PENDING_PER_ACTOR - 1;

    let key_db = key.clone();
    let value_db = value.clone();
    let kind_db = kind.clone();
    with_workspace_context(workspace, Some(actor), role, async move |_| {
        db::query!(
            "DELETE FROM assistant_memory_proposals
             WHERE workspace_id = {workspace}
               AND actor_id = {actor}
               AND expires_at <= {now}"
        )
        .delete()
        .await?;
        db::query!(
            "DELETE FROM assistant_memory_proposals
             WHERE id IN (
                 SELECT id FROM assistant_memory_proposals
                 WHERE workspace_id = {workspace}
                   AND actor_id = {actor}
                 ORDER BY created_at DESC, id DESC
                 OFFSET {keep}
             )"
        )
        .delete()
        .await?;
        db::query!(
            "INSERT INTO assistant_memory_proposals
                (id, workspace_id, actor_id, nonce_hash, key, value, kind, expires_at)
             VALUES
                ({proposal_id}, {workspace}, {actor}, {nonce_hash}, {key_db}, {value_db}, {kind_db}, {expires_at})"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;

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
pub async fn dismiss_memory_proposal(
    workspace: Uuid,
    actor: i64,
    role: WorkspaceRole,
    proposal_id: Uuid,
) -> laravel::Result<bool> {
    let now = laravel::now().timestamp();
    with_workspace_context(workspace, Some(actor), role, async move |_| {
        let deleted = db::query!(
            "DELETE FROM assistant_memory_proposals
             WHERE id = {proposal_id}
               AND workspace_id = {workspace}
               AND actor_id = {actor}
               AND expires_at > {now}"
        )
        .delete()
        .await?;
        Ok(deleted > 0)
    })
    .await
}

/// Atomically consumes a one-time pending proposal bound to `(workspace, actor, nonce)`
/// and persists the memory under RLS inside the same transaction.
pub async fn approve_memory(
    workspace: Uuid,
    actor: i64,
    role: WorkspaceRole,
    proposal_id: Uuid,
    nonce: &str,
) -> laravel::Result<MemorySummary> {
    let nonce_hash = sha256_hex(nonce);
    let id = str::uuid();
    let now = laravel::now().timestamp();

    with_workspace_context(workspace, Some(actor), role, async move |_| {
        let Some(pending) = db::query!(
            "DELETE FROM assistant_memory_proposals
             WHERE id = {proposal_id}
               AND workspace_id = {workspace}
               AND actor_id = {actor}
               AND nonce_hash = {nonce_hash}
               AND expires_at > {now}
             RETURNING key, value, kind"
        )
        .select_one_as::<ConsumedProposal>()
        .await?
        else {
            laravel::abort!(403, "Memory approval is invalid or expired");
        };
        let key = pending.key;
        let value = pending.value;
        let kind = pending.kind;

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
