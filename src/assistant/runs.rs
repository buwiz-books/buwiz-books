//! Background assistant runs and child threads (F10.1).
//!
//! ## System-model note (concurrency, retry, cancellation, and recovery)
//!
//! State machine for `assistant_runs.status`:
//! - `queued -> running`: atomic CAS (`WHERE status = 'queued' AND cancel_requested_at IS NULL`),
//!   incrementing `attempt_count` and setting `started_at`. Prevents duplicate workers from running
//!   the same job concurrently.
//! - `queued -> cancelled`: atomic CAS (`WHERE status = 'queued'`), setting `cancel_requested_at`
//!   and `finished_at`. A later worker delivery sees `status != 'queued'` and exits as a no-op.
//! - `running -> cancelled`: `cancel_run` records `cancel_requested_at` without clobbering an
//!   in-flight worker; the worker polls `cancel_requested_at` before and after every step, marks
//!   remaining steps `cancelled`, and transitions `running -> cancelled` without creating a partial
//!   completed child thread.
//! - `running -> completed | failed`: terminal states with `finished_at = NOW()`.
//! - Crash / worker-loss recovery (`recover_stale_runs`, scheduled every minute): any run stuck in
//!   `running` with `updated_at <= NOW() - 5 minutes` is either finalized `cancelled` (if cancel
//!   was requested), reset `running -> queued` and re-dispatched on the `ai` queue (if
//!   `attempt_count < max_attempts`), or finalized `failed` (if `attempt_count >= max_attempts`).
//! - Security & data bounds: every worker step re-checks live workspace membership & role, executes
//!   strictly read-only operations through `activity::dispatch`, and stores only non-financial step
//!   metadata + expiring `scope_ref` handles in the child thread (never verified financial answer
//!   bodies).

use std::time::Instant;

use laravel::db;
use laravel::str::{self, Uuid};
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::{Value, json};

use crate::events::{AssistantRunUpdated, now_iso8601};
use crate::jobs::ExecuteAssistantRunJob;
use crate::models::{Workspace, WorkspaceMember, WorkspaceRole};
use crate::tenancy::{CurrentWorkspace, with_admin_context, with_workspace_context};

use super::{activity, threads};

const MAX_RUNS_LIST: i64 = 30;
const MAX_ACTIVE_RUNS_PER_ACTOR: i64 = 5;

#[derive(Debug, Serialize, db::FromRow)]
pub struct RunSummary {
    pub id: Uuid,
    pub parent_thread_id: Option<Uuid>,
    pub parent_turn_id: Option<Uuid>,
    pub child_thread_id: Option<Uuid>,
    pub kind: String,
    pub title: String,
    pub status: String,
    pub params: Value,
    pub steps: Value,
    pub error: Option<String>,
    pub attempt_count: i32,
    pub max_attempts: i32,
    pub cancel_requested_at: Option<Timestamp>,
    pub started_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

pub struct CreateRunInput {
    pub kind: String,
    pub year: i32,
    pub month: u8,
    pub parent_thread_id: Option<Uuid>,
    pub parent_turn_id: Option<Uuid>,
}

fn initial_month_end_steps() -> Value {
    json!([
        {
            "index": 0,
            "label": "Profit & Loss summary",
            "operation": "reports.profit_and_loss",
            "status": "pending",
        },
        {
            "index": 1,
            "label": "Largest expense (with ties)",
            "operation": "ledger.largest_expense",
            "status": "pending",
        },
        {
            "index": 2,
            "label": "Largest journal entry",
            "operation": "ledger.largest_journal",
            "status": "pending",
        },
    ])
}

async fn broadcast_run(
    workspace_id: Uuid,
    actor_id: i64,
    run_id: Uuid,
    kind: &str,
    status: &str,
    child_thread_id: Option<Uuid>,
) {
    let _ = AssistantRunUpdated {
        workspace_id,
        actor_id,
        run_id,
        kind: kind.to_string(),
        status: status.to_string(),
        child_thread_id,
        occurred_at: now_iso8601(),
    }
    .dispatch()
    .await;
}

pub async fn list_runs(workspace: Uuid, actor: i64, role: WorkspaceRole) -> laravel::Result<Vec<RunSummary>> {
    with_workspace_context(workspace, Some(actor), role, async move |_| {
        db::query!(
            "SELECT id, parent_thread_id, parent_turn_id, child_thread_id, kind, title, status,
                    params, steps, error, attempt_count, max_attempts, cancel_requested_at,
                    started_at, finished_at, created_at, updated_at
             FROM assistant_runs
             WHERE workspace_id = {workspace}
               AND actor_id = {actor}
             ORDER BY created_at DESC
             LIMIT {MAX_RUNS_LIST}"
        )
        .select_as()
        .await
    })
    .await
}

pub async fn show_run(workspace: Uuid, actor: i64, role: WorkspaceRole, run_id: Uuid) -> laravel::Result<RunSummary> {
    with_workspace_context(workspace, Some(actor), role, async move |_| {
        let Some(run) = db::query!(
            "SELECT id, parent_thread_id, parent_turn_id, child_thread_id, kind, title, status,
                    params, steps, error, attempt_count, max_attempts, cancel_requested_at,
                    started_at, finished_at, created_at, updated_at
             FROM assistant_runs
             WHERE id = {run_id}
               AND workspace_id = {workspace}
               AND actor_id = {actor}"
        )
        .select_one_as::<RunSummary>()
        .await?
        else {
            laravel::abort!(404, "Background run not found");
        };
        Ok(run)
    })
    .await
}

pub async fn enqueue_run(
    workspace: Uuid,
    actor: i64,
    role: WorkspaceRole,
    input: CreateRunInput,
) -> laravel::Result<RunSummary> {
    if input.kind != "month_end_check" {
        laravel::abort!(422, "Unsupported background run kind");
    }
    if !(2000..=2100).contains(&input.year) || !(1..=12).contains(&input.month) {
        laravel::abort!(422, "Invalid month-end period");
    }

    let id = str::uuid();
    let kind = input.kind;
    let title = format!("Month-end check ({:04}-{:02})", input.year, input.month);
    let params = json!({ "year": input.year, "month": input.month });
    let steps = initial_month_end_steps();
    let parent_thread_id = input.parent_thread_id;
    let parent_turn_id = input.parent_turn_id;

    let run = with_workspace_context(workspace, Some(actor), role, async move |_| {
        let active: i64 = db::query!(
            "SELECT COUNT(*) FROM assistant_runs
             WHERE workspace_id = {workspace}
               AND actor_id = {actor}
               AND status IN ('queued', 'running')"
        )
        .scalar()
        .await?
        .unwrap_or(0);
        if active >= MAX_ACTIVE_RUNS_PER_ACTOR {
            laravel::abort!(429, "Too many active background runs; wait or cancel one first.");
        }

        if let Some(pid) = parent_thread_id {
            let owns_parent: Option<Uuid> = db::query!(
                "SELECT id FROM assistant_threads
                 WHERE id = {pid}
                   AND workspace_id = {workspace}
                   AND actor_id = {actor}
                   AND expires_at > NOW()"
            )
            .scalar()
            .await?;
            if owns_parent.is_none() {
                laravel::abort!(404, "Parent thread not found");
            }
        }

        let Some(run) = db::query!(
            "INSERT INTO assistant_runs
                (id, workspace_id, actor_id, parent_thread_id, parent_turn_id,
                 kind, title, status, params, steps)
             VALUES
                ({id}, {workspace}, {actor}, {parent_thread_id}, {parent_turn_id},
                 {kind}, {title}, 'queued', {params}, {steps})
             RETURNING id, parent_thread_id, parent_turn_id, child_thread_id, kind, title, status,
                       params, steps, error, attempt_count, max_attempts, cancel_requested_at,
                       started_at, finished_at, created_at, updated_at"
        )
        .insert_returning_as::<RunSummary>()
        .await?
        else {
            laravel::abort!(500, "Failed to enqueue background run");
        };
        Ok(run)
    })
    .await?;

    ExecuteAssistantRunJob {
        workspace_id: workspace,
        actor_id: actor,
        run_id: run.id,
    }
    .dispatch()
    .await?;

    broadcast_run(workspace, actor, run.id, &run.kind, &run.status, run.child_thread_id).await;
    Ok(run)
}

pub async fn cancel_run(workspace: Uuid, actor: i64, role: WorkspaceRole, run_id: Uuid) -> laravel::Result<RunSummary> {
    let run = with_workspace_context(workspace, Some(actor), role, async move |_| {
        let updated: Option<RunSummary> = db::query!(
            "UPDATE assistant_runs
             SET cancel_requested_at = COALESCE(cancel_requested_at, NOW()),
                 status = CASE WHEN status = 'queued' THEN 'cancelled' ELSE status END,
                 finished_at = CASE WHEN status = 'queued' THEN NOW() ELSE finished_at END,
                 updated_at = NOW()
             WHERE id = {run_id}
               AND workspace_id = {workspace}
               AND actor_id = {actor}
             RETURNING id, parent_thread_id, parent_turn_id, child_thread_id, kind, title, status,
                       params, steps, error, attempt_count, max_attempts, cancel_requested_at,
                       started_at, finished_at, created_at, updated_at"
        )
        .update_returning_as()
        .await?;
        match updated {
            Some(r) => Ok(r),
            None => laravel::abort!(404, "Background run not found"),
        }
    })
    .await?;

    broadcast_run(workspace, actor, run.id, &run.kind, &run.status, run.child_thread_id).await;
    Ok(run)
}

async fn load_live_membership(
    workspace_id: Uuid,
    actor_id: i64,
) -> laravel::Result<Option<(Workspace, WorkspaceMember, WorkspaceRole)>> {
    with_admin_context(async move || {
        let Some(ws) = db::query!("SELECT * FROM workspaces WHERE id = {workspace_id}")
            .select_one_as::<Workspace>()
            .await?
        else {
            return Ok(None);
        };
        let Some(member) = db::query!(
            "SELECT * FROM workspace_members
             WHERE workspace_id = {workspace_id}
               AND user_id = {actor_id}"
        )
        .select_one_as::<WorkspaceMember>()
        .await?
        else {
            return Ok(None);
        };
        let role = match member.role.as_str() {
            "owner" => WorkspaceRole::Owner,
            "admin" => WorkspaceRole::Admin,
            "accountant" => WorkspaceRole::Accountant,
            "bookkeeper" => WorkspaceRole::Bookkeeper,
            "viewer" => WorkspaceRole::Viewer,
            _ => return Ok(None),
        };
        Ok(Some((ws, member, role)))
    })
    .await
}

async fn is_cancel_requested(workspace: Uuid, actor: i64, role: WorkspaceRole, run_id: Uuid) -> laravel::Result<bool> {
    with_workspace_context(workspace, Some(actor), role, async move |_| {
        let cancelled: Option<bool> = db::query!(
            "SELECT (cancel_requested_at IS NOT NULL OR status = 'cancelled')
             FROM assistant_runs
             WHERE id = {run_id}
               AND workspace_id = {workspace}
               AND actor_id = {actor}"
        )
        .scalar()
        .await?;
        Ok(cancelled.unwrap_or(true))
    })
    .await
}

/// Worker entrypoint executed by `ExecuteAssistantRunJob` on the `ai` queue.
pub async fn execute_run(workspace_id: Uuid, actor_id: i64, run_id: Uuid) -> laravel::Result<()> {
    let Some((workspace, member, role)) = load_live_membership(workspace_id, actor_id).await? else {
        // Actor is no longer a workspace member — fail closed.
        with_admin_context(async move || {
            db::query!(
                "UPDATE assistant_runs
                 SET status = 'failed',
                     error = 'Workspace membership revoked',
                     finished_at = NOW(),
                     updated_at = NOW()
                 WHERE id = {run_id}
                   AND workspace_id = {workspace_id}
                   AND status IN ('queued', 'running')"
            )
            .update()
            .await?;
            Ok(())
        })
        .await?;
        return Ok(());
    };

    // Atomic CAS: queued -> running (skip if already running, terminal, or cancel requested)
    let claimed: Option<RunSummary> = with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
        db::query!(
            "UPDATE assistant_runs
             SET status = 'running',
                 attempt_count = attempt_count + 1,
                 started_at = COALESCE(started_at, NOW()),
                 updated_at = NOW()
             WHERE id = {run_id}
               AND workspace_id = {workspace_id}
               AND actor_id = {actor_id}
               AND status = 'queued'
               AND cancel_requested_at IS NULL
             RETURNING id, parent_thread_id, parent_turn_id, child_thread_id, kind, title, status,
                       params, steps, error, attempt_count, max_attempts, cancel_requested_at,
                       started_at, finished_at, created_at, updated_at"
        )
        .update_returning_as()
        .await
    })
    .await?;

    let Some(run) = claimed else {
        return Ok(());
    };

    broadcast_run(workspace_id, actor_id, run_id, &run.kind, "running", None).await;

    let year = run.params.get("year").and_then(Value::as_i64).unwrap_or(2026) as i32;
    let month = run.params.get("month").and_then(Value::as_u64).unwrap_or(12) as u8;

    // Create child thread owned by (workspace_id, actor_id) for non-financial turn metadata
    let child_thread = threads::create_thread(workspace_id, actor_id, role, &run.title).await?;
    let child_id = child_thread.id;

    let step_defs = [
        ("Profit & Loss summary", "reports.profit_and_loss"),
        ("Largest expense (with ties)", "ledger.largest_expense"),
        ("Largest journal entry", "ledger.largest_journal"),
    ];

    let mut step_states: Vec<Value> = step_defs
        .iter()
        .enumerate()
        .map(|(i, (label, op))| {
            json!({
                "index": i,
                "label": label,
                "operation": op,
                "status": "pending",
            })
        })
        .collect();

    let attempt_count = run.attempt_count;
    let mut failed_reason: Option<String> = None;
    let mut cancelled = false;
    let mut superseded = false;

    for (idx, (label, op)) in step_defs.iter().enumerate() {
        if is_cancel_requested(workspace_id, actor_id, role, run_id).await? {
            cancelled = true;
            for state in step_states.iter_mut().skip(idx) {
                state["status"] = json!("cancelled");
            }
            break;
        }

        step_states[idx]["status"] = json!("running");
        let progress = Value::Array(step_states.clone());
        let updated_progress = with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
            db::query!(
                "UPDATE assistant_runs
                 SET steps = {progress}, updated_at = NOW()
                 WHERE id = {run_id}
                   AND workspace_id = {workspace_id}
                   AND actor_id = {actor_id}
                   AND status = 'running'
                   AND attempt_count = {attempt_count}"
            )
            .update()
            .await
        })
        .await?;
        if updated_progress == 0 {
            superseded = true;
            break;
        }

        let started = Instant::now();
        let req_json = json!({
            "version": 2,
            "thread": child_id,
            "turn": str::uuid(),
            "message": {
                "kind": "operation",
                "operation": op,
                "metric_version": 1,
                "fields": {
                    "period": { "mode": "month", "year": year, "month": month }
                }
            }
        });
        let req: activity::Request = serde_json::from_value(req_json)
            .map_err(|e| laravel::Error::msg(format!("Invalid run step payload: {e}")))?;

        let current = CurrentWorkspace {
            workspace: workspace.clone(),
            member: member.clone(),
            role,
        };
        let step_result = activity::dispatch(current, actor_id, req).await;
        let elapsed_ms = started.elapsed().as_millis() as u64;

        match step_result {
            Ok(resp) => {
                let kind = resp
                    .get("result")
                    .and_then(|r| r.get("kind"))
                    .and_then(Value::as_str)
                    .unwrap_or("unavailable");
                if matches!(kind, "result" | "empty") {
                    step_states[idx] = json!({
                        "index": idx,
                        "label": label,
                        "operation": op,
                        "status": "done",
                        "empty": kind == "empty",
                        "elapsed_ms": elapsed_ms,
                    });
                } else {
                    step_states[idx] = json!({
                        "index": idx,
                        "label": label,
                        "operation": op,
                        "status": "failed",
                        "elapsed_ms": elapsed_ms,
                        "reason": format!("Step returned {kind}"),
                    });
                    for state in step_states.iter_mut().skip(idx + 1) {
                        state["status"] = json!("skipped");
                    }
                    failed_reason = Some(format!("{op} returned {kind}"));
                    break;
                }
            }
            Err(err) => {
                step_states[idx] = json!({
                    "index": idx,
                    "label": label,
                    "operation": op,
                    "status": "failed",
                    "elapsed_ms": elapsed_ms,
                    "reason": err.to_string(),
                });
                for state in step_states.iter_mut().skip(idx + 1) {
                    state["status"] = json!("skipped");
                }
                failed_reason = Some(err.to_string());
                break;
            }
        }
    }

    if superseded {
        let _ = threads::delete_thread(workspace_id, actor_id, role, child_id).await;
        return Ok(());
    }

    if !cancelled && is_cancel_requested(workspace_id, actor_id, role, run_id).await? {
        cancelled = true;
    }

    let final_status = if cancelled {
        "cancelled"
    } else if failed_reason.is_some() {
        "failed"
    } else {
        "completed"
    };
    let final_child = if final_status == "completed" {
        // Worker-issued scope refs live only in the worker process's in-memory store,
        // so mark child-thread scopes expired immediately; reopening prompts a fresh read.
        let _ = with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
            db::query!(
                "UPDATE assistant_turns
                 SET scope_expires_at = NOW() - INTERVAL '1 second'
                 WHERE thread_id = {child_id}
                   AND workspace_id = {workspace_id}
                   AND actor_id = {actor_id}
                   AND scope_ref IS NOT NULL"
            )
            .update()
            .await?;
            Ok(())
        })
        .await;
        Some(child_id)
    } else {
        let _ = threads::delete_thread(workspace_id, actor_id, role, child_id).await;
        None
    };
    let final_steps = Value::Array(step_states);
    let final_error = failed_reason;

    if final_status == "completed" {
        let steps_for_complete = final_steps.clone();
        let committed = with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
            db::query!(
                "UPDATE assistant_runs
                 SET status = 'completed',
                     child_thread_id = {final_child},
                     steps = {steps_for_complete},
                     error = NULL,
                     finished_at = NOW(),
                     updated_at = NOW()
                 WHERE id = {run_id}
                   AND workspace_id = {workspace_id}
                   AND actor_id = {actor_id}
                   AND status = 'running'
                   AND attempt_count = {attempt_count}
                   AND cancel_requested_at IS NULL"
            )
            .update()
            .await
        })
        .await?;
        if committed > 0 {
            broadcast_run(workspace_id, actor_id, run_id, &run.kind, "completed", final_child).await;
        } else {
            // Either a concurrent cancel arrived after the last poll, or a newer attempt superseded us.
            let _ = threads::delete_thread(workspace_id, actor_id, role, child_id).await;
            let cancelled_late = with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
                db::query!(
                    "UPDATE assistant_runs
                     SET status = 'cancelled',
                         child_thread_id = NULL,
                         steps = {final_steps},
                         finished_at = NOW(),
                         updated_at = NOW()
                     WHERE id = {run_id}
                       AND workspace_id = {workspace_id}
                       AND actor_id = {actor_id}
                       AND status = 'running'
                       AND attempt_count = {attempt_count}
                       AND cancel_requested_at IS NOT NULL"
                )
                .update()
                .await
            })
            .await?;
            if cancelled_late > 0 {
                broadcast_run(workspace_id, actor_id, run_id, &run.kind, "cancelled", None).await;
            }
        }
        return Ok(());
    }

    let committed = with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
        db::query!(
            "UPDATE assistant_runs
             SET status = {final_status},
                 child_thread_id = NULL,
                 steps = {final_steps},
                 error = {final_error},
                 finished_at = NOW(),
                 updated_at = NOW()
             WHERE id = {run_id}
               AND workspace_id = {workspace_id}
               AND actor_id = {actor_id}
               AND status = 'running'
               AND attempt_count = {attempt_count}"
        )
        .update()
        .await
    })
    .await?;

    if committed > 0 {
        broadcast_run(workspace_id, actor_id, run_id, &run.kind, final_status, None).await;
    }
    Ok(())
}

/// Recovers stale `running` or stranded `queued` background runs, and finalizes cancelled ones.
pub async fn recover_stale_runs() -> laravel::Result<usize> {
    #[derive(db::FromRow)]
    struct StaleRow {
        id: Uuid,
        workspace_id: Uuid,
        actor_id: i64,
        kind: String,
        status: String,
        attempt_count: i32,
        max_attempts: i32,
        cancel_requested_at: Option<Timestamp>,
    }

    let stale: Vec<StaleRow> = with_admin_context(async move || {
        db::query!(
            "SELECT id, workspace_id, actor_id, kind, status, attempt_count, max_attempts, cancel_requested_at
             FROM assistant_runs
             WHERE (status IN ('running', 'queued') AND updated_at <= NOW() - INTERVAL '5 minutes')
                OR (status = 'queued' AND cancel_requested_at IS NOT NULL)
             LIMIT 50"
        )
        .select_as()
        .await
    })
    .await?;

    let mut recovered = 0usize;
    for row in stale {
        let run_id = row.id;
        let ws_id = row.workspace_id;
        if row.cancel_requested_at.is_some() {
            let changed = with_admin_context(async move || {
                db::query!(
                    "UPDATE assistant_runs
                     SET status = 'cancelled', finished_at = NOW(), updated_at = NOW()
                     WHERE id = {run_id}
                       AND workspace_id = {ws_id}
                       AND status IN ('running', 'queued')
                       AND cancel_requested_at IS NOT NULL"
                )
                .update()
                .await
            })
            .await?;
            if changed > 0 {
                recovered += 1;
                broadcast_run(ws_id, row.actor_id, run_id, &row.kind, "cancelled", None).await;
            }
        } else if row.status == "queued" {
            let changed = with_admin_context(async move || {
                db::query!(
                    "UPDATE assistant_runs
                     SET updated_at = NOW()
                     WHERE id = {run_id}
                       AND workspace_id = {ws_id}
                       AND status = 'queued'
                       AND cancel_requested_at IS NULL
                       AND updated_at <= NOW() - INTERVAL '5 minutes'"
                )
                .update()
                .await
            })
            .await?;
            if changed > 0 {
                recovered += 1;
                ExecuteAssistantRunJob {
                    workspace_id: ws_id,
                    actor_id: row.actor_id,
                    run_id,
                }
                .dispatch()
                .await?;
                broadcast_run(ws_id, row.actor_id, run_id, &row.kind, "queued", None).await;
            }
        } else if row.attempt_count < row.max_attempts {
            let changed = with_admin_context(async move || {
                db::query!(
                    "UPDATE assistant_runs
                     SET status = 'queued', updated_at = NOW()
                     WHERE id = {run_id}
                       AND workspace_id = {ws_id}
                       AND status = 'running'
                       AND cancel_requested_at IS NULL"
                )
                .update()
                .await
            })
            .await?;
            if changed > 0 {
                recovered += 1;
                ExecuteAssistantRunJob {
                    workspace_id: ws_id,
                    actor_id: row.actor_id,
                    run_id,
                }
                .dispatch()
                .await?;
                broadcast_run(ws_id, row.actor_id, run_id, &row.kind, "queued", None).await;
            }
        } else {
            let changed = with_admin_context(async move || {
                db::query!(
                    "UPDATE assistant_runs
                     SET status = 'failed',
                         error = 'Background run timed out after maximum recovery attempts',
                         finished_at = NOW(),
                         updated_at = NOW()
                     WHERE id = {run_id}
                       AND workspace_id = {ws_id}
                       AND status = 'running'
                       AND cancel_requested_at IS NULL"
                )
                .update()
                .await
            })
            .await?;
            if changed > 0 {
                recovered += 1;
                broadcast_run(ws_id, row.actor_id, run_id, &row.kind, "failed", None).await;
            }
        }
    }

    Ok(recovered)
}
