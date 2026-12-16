//! One-use reviews for server-resolved restricted operations. No chat input
//! deserializes a resolved action, a gate, or a grant of permission.

use std::time::Duration;

use laravel::db;
use laravel::str::{self, Uuid};
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::activity::IntentDraft;
use super::tmp::{InvocationGate, Operation, Registry, check_invocation_gate};
use crate::models::{WorkspaceMember, WorkspaceRole};
use crate::tenancy::{WorkspaceContext, with_workspace_context};

const REVIEW_TTL: Duration = Duration::from_secs(300);

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Review {
    Denied,
    ApprovalRequired {
        action_id: Uuid,
        operation: String,
        version: u32,
        nonce: String,
        expires_at: Timestamp,
    },
}

#[derive(db::FromRow)]
struct Pending {
    action_id: Uuid,
    review_id: Uuid,
    operation: String,
    binding_hash: String,
    expires_at: Timestamp,
}

#[derive(Clone, Copy)]
pub struct ApprovalGate<'a> {
    pub registry: &'a Registry,
    pub workspace: Uuid,
    pub actor: i64,
    pub role: WorkspaceRole,
    pub thread: Uuid,
    pub turn: Uuid,
    pub action_id: Uuid,
}

impl<'a> ApprovalGate<'a> {
    /// Edits (even incomplete replacements), dismissals and Stop retire the old review.
    pub async fn invalidate_turn(self) -> laravel::Result<Option<Uuid>> {
        let Self {
            workspace,
            actor,
            thread,
            turn,
            role,
            ..
        } = self;
        with_workspace_context(workspace, Some(actor), role, async move |_| {
            let previous: Option<Pending> = db::query!(
                "DELETE FROM assistant_approvals
                 WHERE workspace_id={workspace} AND actor_id={actor} AND thread_id={thread} AND turn_id={turn}
                 RETURNING action_id, review_id, operation, binding_hash, expires_at"
            )
            .delete_returning_as()
            .await?;
            let Some(previous) = previous else { return Ok(None) };
            let action_id = previous.action_id;
            Self { action_id, ..self }
                .audit("revoked", Some((previous.review_id, &previous.operation)))
                .await?;
            Ok(Some(action_id))
        })
        .await
    }

    /// Called by F3 after resolving all inputs in the workspace transaction.
    pub async fn request_in_context(self, action: &IntentDraft) -> laravel::Result<Review> {
        let Self {
            workspace,
            actor,
            thread,
            turn,
            action_id,
            ..
        } = self;
        let member = self.member().await?;
        let now = laravel::now().timestamp();
        db::query!(
            "DELETE FROM assistant_approvals WHERE workspace_id={workspace} AND actor_id={actor}
                 AND (action_id={action_id} OR (thread_id={thread} AND turn_id={turn}) OR expires_at <= {now})"
        )
        .delete()
        .await?;
        let Some((op, member)) = self.eligible(&action.operation, member) else {
            self.audit("denied", None).await?;
            return Ok(Review::Denied);
        };
        if action.record_version.as_ref().is_none_or(|v| v.trim().is_empty())
            || action.metric_version != op.metric_version
            || action.fields.contains_key("user_approved")
        {
            self.audit("denied", None).await?;
            return Ok(Review::Denied);
        }
        let nonce = str::random(48);
        let review_id = str::uuid();
        let nonce_hash = hex::encode(Sha256::digest(&nonce));
        let binding_hash = binding(op, &member, action)?;
        let operation = &op.id;
        let expires_at = now + REVIEW_TTL;
        db::query!(
                "INSERT INTO assistant_approvals
                 (workspace_id, actor_id, thread_id, turn_id, action_id, review_id, operation, nonce_hash, binding_hash, expires_at)
                 VALUES ({workspace}, {actor}, {thread}, {turn}, {action_id}, {review_id}, {operation}, {nonce_hash}, {binding_hash}, {expires_at})
                 ON CONFLICT (workspace_id, actor_id, thread_id, turn_id) DO UPDATE SET
                 action_id=excluded.action_id, review_id=excluded.review_id, operation=excluded.operation, nonce_hash=excluded.nonce_hash,
                 binding_hash=excluded.binding_hash, expires_at=excluded.expires_at"
            )
            .insert()
            .await?;
        self.audit("requested", Some((review_id, operation))).await?;
        Ok(Review::ApprovalRequired {
            action_id,
            operation: op.id.clone(),
            version: op.metric_version,
            nonce,
            expires_at,
        })
    }

    /// Denial or dismissal consumes the matching review without invoking anything.
    pub async fn revoke(self, nonce: &str) -> laravel::Result<bool> {
        with_workspace_context(self.workspace, Some(self.actor), self.role, async move |_| {
            let Some(pending) = self.take(nonce).await? else {
                self.audit("rejected", None).await?;
                return Ok(false);
            };
            self.audit("revoked", Some((pending.review_id, &pending.operation)))
                .await?;
            Ok(true)
        })
        .await
    }

    /// Only for an explicit human decision. Resolve and lock the live record here;
    /// pass that exact snapshot to the dispatcher, never a second client payload.
    pub async fn approve_and_invoke<T, R: AsRef<IntentDraft>>(
        self,
        nonce: &str,
        resolve: impl AsyncFnOnce(WorkspaceContext, Uuid) -> laravel::Result<Option<R>>,
        invoke: impl AsyncFnOnce(WorkspaceContext, R) -> laravel::Result<T>,
    ) -> laravel::Result<Option<T>> {
        with_workspace_context(self.workspace, Some(self.actor), self.role, async move |context| {
            let member = self.member().await?;
            let Some(pending) = self.take(nonce).await? else {
                self.audit("rejected", None).await?;
                return Ok(Ok(None));
            };
            let Some((op, member)) = self.eligible(&pending.operation, member) else {
                self.audit("denied", Some((pending.review_id, &pending.operation)))
                    .await?;
                return Ok(Ok(None));
            };
            // A handler error rolls back its own work, not consumption of the review.
            let result = db::transaction(async move |_| {
                if pending.expires_at <= laravel::now().timestamp() {
                    return Ok(("expired", None));
                }
                let Some(action) = resolve(context.clone(), self.action_id).await? else {
                    return Ok(("stale", None));
                };
                if action.as_ref().operation != op.id || binding(op, &member, action.as_ref())? != pending.binding_hash
                {
                    return Ok(("stale", None));
                }
                if pending.expires_at <= laravel::now().timestamp() {
                    return Ok(("expired", None));
                }
                Ok(("invoked", Some(invoke(context, action).await?)))
            })
            .await;
            let outcome = result.as_ref().map_or("failed", |(event, _)| event);
            self.audit(outcome, Some((pending.review_id, &pending.operation)))
                .await?;
            Ok(result.map(|(_, output)| output))
        })
        .await?
    }

    fn eligible(self, id: &str, member: Option<WorkspaceMember>) -> Option<(&'a Operation, WorkspaceMember)> {
        let member = member?;
        let op = self.registry.get(id)?;
        (member.role == self.role.as_str() && check_invocation_gate(op, self.role) == InvocationGate::ApprovalRequired)
            .then_some((op, member))
    }

    async fn member(self) -> laravel::Result<Option<WorkspaceMember>> {
        let Self { workspace, actor, .. } = self;
        db::query!("SELECT * FROM workspace_members WHERE workspace_id={workspace} AND user_id={actor} FOR SHARE")
            .select_one_as()
            .await
    }

    async fn take(self, nonce: &str) -> laravel::Result<Option<Pending>> {
        let Self {
            workspace,
            actor,
            thread,
            turn,
            action_id,
            ..
        } = self;
        let nonce_hash = hex::encode(Sha256::digest(nonce));
        db::query!(
            "DELETE FROM assistant_approvals
             WHERE workspace_id={workspace} AND actor_id={actor} AND action_id={action_id} AND nonce_hash={nonce_hash}
               AND thread_id={thread} AND turn_id={turn}
             RETURNING action_id, review_id, operation, binding_hash, expires_at"
        )
        .delete_returning_as()
        .await
    }

    async fn audit(self, outcome: &str, review: Option<(Uuid, &str)>) -> laravel::Result<()> {
        let Self {
            workspace,
            actor,
            action_id,
            ..
        } = self;
        let id = str::uuid();
        let meta = match review {
            Some((review_id, operation)) => json!({"outcome": outcome, "review_id": review_id, "operation": operation}),
            None => json!({"outcome": outcome}),
        };
        db::query!(
            "INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type, entity_id, metadata)
             VALUES ({id}, {workspace}, {actor}, 'assistant.approval', 'assistant_action', {action_id}, {meta})"
        )
        .insert()
        .await?;
        Ok(())
    }
}

fn binding(op: &Operation, member: &WorkspaceMember, action: &IntentDraft) -> laravel::Result<String> {
    let bytes = serde_json::to_vec(&(op, member.id, &member.role, member.updated_at, action))?;
    Ok(hex::encode(Sha256::digest(bytes)))
}

#[cfg(test)]
#[path = "approval_tests.rs"]
mod tests;
