//! Read-only Books exception queries with exact full server counts and source_id grouping (F11.1).
//!
//! Each query runs in a single atomic SQL CTE snapshot inside `with_workspace_context` so
//! `total_count` (exact full server count across the workspace) and the bounded item list
//! (`MAX_EXCEPTION_ITEMS`) can never skew across concurrent commits.

use std::collections::BTreeMap;

use laravel::db;
use laravel::str::Uuid;
use serde::Serialize;

use crate::models::WorkspaceRole;
use crate::tenancy::with_workspace_context;

pub const MAX_EXCEPTION_ITEMS: i64 = 25;

#[derive(Debug, Clone, Serialize)]
pub struct ExceptionItem {
    pub id: Uuid,
    pub source_id: Uuid,
    pub label: String,
    pub detail: String,
    pub date: Option<String>,
    pub amount: Option<String>,
    pub review_path: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExceptionGroup {
    pub source_id: Uuid,
    pub review_path: String,
    pub item_count: usize,
    pub items: Vec<ExceptionItem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExceptionReport {
    pub operation: &'static str,
    pub title: &'static str,
    pub total_count: i64,
    pub truncated: bool,
    pub groups: Vec<ExceptionGroup>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExceptionsOverview {
    pub total_count: i64,
    pub reports: Vec<ExceptionReport>,
}

fn group_items(
    operation: &'static str,
    title: &'static str,
    total_count: i64,
    items: Vec<ExceptionItem>,
) -> ExceptionReport {
    let truncated = total_count > items.len() as i64;
    let mut by_source: BTreeMap<Uuid, ExceptionGroup> = BTreeMap::new();
    for item in items {
        let entry = by_source.entry(item.source_id).or_insert_with(|| ExceptionGroup {
            source_id: item.source_id,
            review_path: item.review_path.clone(),
            item_count: 0,
            items: Vec::new(),
        });
        entry.item_count += 1;
        entry.items.push(item);
    }
    ExceptionReport {
        operation,
        title,
        total_count,
        truncated,
        groups: by_source.into_values().collect(),
    }
}

/// `exceptions.statement_lines`: unmatched statement lines on open reconciliations.
pub async fn unmatched_statement_lines(
    workspace: Uuid,
    actor: i64,
    role: WorkspaceRole,
) -> laravel::Result<ExceptionReport> {
    #[derive(db::FromRow)]
    struct Row {
        total_count: i64,
        id: Uuid,
        source_id: Uuid,
        description: String,
        reference: Option<String>,
        tx_date: String,
        amount: String,
    }

    let rows: Vec<Row> = with_workspace_context(workspace, Some(actor), role, async move |_| {
        db::query!(
            "WITH matched_rows AS (
                SELECT sl.id,
                       sl.reconciliation_id AS source_id,
                       sl.description,
                       sl.reference,
                       sl.transaction_date::text AS tx_date,
                       ROUND(sl.amount, 2)::text AS amount
                FROM statement_lines sl
                JOIN reconciliations r
                  ON r.id = sl.reconciliation_id
                 AND r.workspace_id = sl.workspace_id
                WHERE sl.workspace_id = {workspace}
                  AND r.status = 'in_progress'
                  AND NOT sl.is_ignored
                  AND NOT EXISTS (
                      SELECT 1
                      FROM reconciliation_matches rm
                      WHERE rm.workspace_id = sl.workspace_id
                        AND rm.statement_line_id = sl.id
                  )
            ),
            counted AS (
                SELECT COUNT(*)::bigint AS total_count FROM matched_rows
            )
            SELECT c.total_count, m.id, m.source_id, m.description, m.reference, m.tx_date, m.amount
            FROM counted c
            JOIN matched_rows m ON TRUE
            ORDER BY m.tx_date DESC, m.id
            LIMIT {MAX_EXCEPTION_ITEMS}"
        )
        .select_as()
        .await
    })
    .await?;

    let total_count = rows.first().map(|r| r.total_count).unwrap_or(0);
    let items = rows
        .into_iter()
        .map(|r| {
            let detail = match r.reference.filter(|s| !s.trim().is_empty()) {
                Some(ref_str) => format!("Unmatched statement line · ref {ref_str}"),
                None => "Unmatched statement line on open reconciliation".to_string(),
            };
            ExceptionItem {
                id: r.id,
                source_id: r.source_id,
                label: r.description,
                detail,
                date: Some(r.tx_date),
                amount: Some(r.amount),
                review_path: format!("/reconciliations/{}", r.source_id),
            }
        })
        .collect();

    Ok(group_items(
        "exceptions.statement_lines",
        "Unmatched statement lines",
        total_count,
        items,
    ))
}

/// `exceptions.duplicates`: active staged ingestion items with duplicate hashes or duplicate metadata.
pub async fn duplicate_ingestion_items(
    workspace: Uuid,
    actor: i64,
    role: WorkspaceRole,
) -> laravel::Result<ExceptionReport> {
    #[derive(db::FromRow)]
    struct Row {
        total_count: i64,
        id: Uuid,
        source_id: Uuid,
        description: String,
        tx_date: String,
        amount: String,
        ingestion_state: String,
    }

    let rows: Vec<Row> = with_workspace_context(workspace, Some(actor), role, async move |_| {
        db::query!(
            "WITH active AS (
                SELECT id, envelope_id, description, transaction_date, amount,
                       dedupe_hash, duplicate_metadata, ingestion_state
                FROM ingestion_items
                WHERE workspace_id = {workspace}
                  AND ingestion_state IN ('normalized', 'quarantined')
            ),
            dup_hashes AS (
                SELECT dedupe_hash
                FROM active
                GROUP BY dedupe_hash
                HAVING COUNT(*) > 1
            ),
            matched_rows AS (
                SELECT a.id,
                       a.envelope_id AS source_id,
                       a.description,
                       a.transaction_date::text AS tx_date,
                       ROUND(a.amount, 2)::text AS amount,
                       a.ingestion_state
                FROM active a
                WHERE COALESCE((a.duplicate_metadata->>'duplicate_detected')::boolean, false) = true
                   OR a.dedupe_hash IN (SELECT dedupe_hash FROM dup_hashes)
            ),
            counted AS (
                SELECT COUNT(*)::bigint AS total_count FROM matched_rows
            )
            SELECT c.total_count, m.id, m.source_id, m.description, m.tx_date, m.amount, m.ingestion_state
            FROM counted c
            JOIN matched_rows m ON TRUE
            ORDER BY m.tx_date DESC, m.id
            LIMIT {MAX_EXCEPTION_ITEMS}"
        )
        .select_as()
        .await
    })
    .await?;

    let total_count = rows.first().map(|r| r.total_count).unwrap_or(0);
    let items = rows
        .into_iter()
        .map(|r| ExceptionItem {
            id: r.id,
            source_id: r.source_id,
            label: r.description,
            detail: format!("Potential duplicate staged row ({})", r.ingestion_state),
            date: Some(r.tx_date),
            amount: Some(r.amount),
            review_path: format!("/ingestion/{}", r.source_id),
        })
        .collect();

    Ok(group_items(
        "exceptions.duplicates",
        "Duplicate staged items",
        total_count,
        items,
    ))
}

/// `exceptions.staged_missing`: staged ingestion items missing an assigned account or needing review.
pub async fn staged_missing_assignments(
    workspace: Uuid,
    actor: i64,
    role: WorkspaceRole,
) -> laravel::Result<ExceptionReport> {
    #[derive(db::FromRow)]
    struct Row {
        total_count: i64,
        id: Uuid,
        source_id: Uuid,
        description: String,
        tx_date: String,
        amount: String,
        review_state: String,
        missing_account: bool,
    }

    let rows: Vec<Row> = with_workspace_context(workspace, Some(actor), role, async move |_| {
        db::query!(
            "WITH matched_rows AS (
                SELECT ii.id,
                       ii.envelope_id AS source_id,
                       ii.description,
                       ii.transaction_date::text AS tx_date,
                       ROUND(ii.amount, 2)::text AS amount,
                       ii.review_state,
                       (a.assigned_account_id IS NULL) AS missing_account
                FROM ingestion_items ii
                LEFT JOIN ingestion_item_staging_assignments a
                  ON a.workspace_id = ii.workspace_id
                 AND a.item_id = ii.id
                WHERE ii.workspace_id = {workspace}
                  AND ii.ingestion_state = 'normalized'
                  AND ii.commit_state IN ('not_ready', 'ready_to_commit', 'commit_failed')
                  AND (a.assigned_account_id IS NULL OR ii.review_state IN ('unreviewed', 'needs_review'))
            ),
            counted AS (
                SELECT COUNT(*)::bigint AS total_count FROM matched_rows
            )
            SELECT c.total_count, m.id, m.source_id, m.description, m.tx_date, m.amount,
                   m.review_state, m.missing_account
            FROM counted c
            JOIN matched_rows m ON TRUE
            ORDER BY m.tx_date DESC, m.id
            LIMIT {MAX_EXCEPTION_ITEMS}"
        )
        .select_as()
        .await
    })
    .await?;

    let total_count = rows.first().map(|r| r.total_count).unwrap_or(0);
    let items = rows
        .into_iter()
        .map(|r| {
            let detail = if r.missing_account {
                format!("Missing account assignment · {}", r.review_state)
            } else {
                format!("Needs review · {}", r.review_state)
            };
            ExceptionItem {
                id: r.id,
                source_id: r.source_id,
                label: r.description,
                detail,
                date: Some(r.tx_date),
                amount: Some(r.amount),
                review_path: format!("/ingestion/{}", r.source_id),
            }
        })
        .collect();

    Ok(group_items(
        "exceptions.staged_missing",
        "Staged items missing details",
        total_count,
        items,
    ))
}

/// `exceptions.stale_proposals`: stale, expired, failed, or overdue pending-review proposals.
pub async fn stale_proposals(workspace: Uuid, actor: i64, role: WorkspaceRole) -> laravel::Result<ExceptionReport> {
    #[derive(db::FromRow)]
    struct Row {
        total_count: i64,
        id: Uuid,
        status: String,
        proposal_type: String,
        failure_reason: Option<String>,
        updated_date: String,
    }

    let rows: Vec<Row> = with_workspace_context(workspace, Some(actor), role, async move |_| {
        db::query!(
            "WITH matched_rows AS (
                SELECT p.id,
                       p.status,
                       p.proposal_type,
                       p.failure_reason,
                       p.updated_at::date::text AS updated_date
                FROM proposals p
                WHERE p.workspace_id = {workspace}
                  AND (
                      p.status IN ('stale', 'expired', 'failed')
                      OR (p.status = 'pending_review' AND p.expires_at IS NOT NULL AND p.expires_at <= NOW())
                  )
            ),
            counted AS (
                SELECT COUNT(*)::bigint AS total_count FROM matched_rows
            )
            SELECT c.total_count, m.id, m.status, m.proposal_type, m.failure_reason, m.updated_date
            FROM counted c
            JOIN matched_rows m ON TRUE
            ORDER BY m.updated_date DESC, m.id
            LIMIT {MAX_EXCEPTION_ITEMS}"
        )
        .select_as()
        .await
    })
    .await?;

    let total_count = rows.first().map(|r| r.total_count).unwrap_or(0);
    let items = rows
        .into_iter()
        .map(|r| {
            let detail = match r.failure_reason.filter(|s| !s.trim().is_empty()) {
                Some(reason) => format!("{} · {}", r.status, reason),
                None => format!("Proposal status: {}", r.status),
            };
            ExceptionItem {
                id: r.id,
                source_id: r.id,
                label: format!("{} ({})", r.proposal_type, r.status),
                detail,
                date: Some(r.updated_date),
                amount: None,
                review_path: "/approvals".to_string(),
            }
        })
        .collect();

    Ok(group_items(
        "exceptions.stale_proposals",
        "Stale or expired proposals",
        total_count,
        items,
    ))
}

pub async fn run_operation(
    operation: &str,
    workspace: Uuid,
    actor: i64,
    role: WorkspaceRole,
) -> laravel::Result<Option<ExceptionReport>> {
    match operation {
        "exceptions.statement_lines" => Ok(Some(unmatched_statement_lines(workspace, actor, role).await?)),
        "exceptions.duplicates" => Ok(Some(duplicate_ingestion_items(workspace, actor, role).await?)),
        "exceptions.staged_missing" => Ok(Some(staged_missing_assignments(workspace, actor, role).await?)),
        "exceptions.stale_proposals" => Ok(Some(stale_proposals(workspace, actor, role).await?)),
        _ => Ok(None),
    }
}

/// Full read-only overview of all 4 exception categories (zero model calls on load).
pub async fn overview(workspace: Uuid, actor: i64, role: WorkspaceRole) -> laravel::Result<ExceptionsOverview> {
    let r1 = unmatched_statement_lines(workspace, actor, role).await?;
    let r2 = duplicate_ingestion_items(workspace, actor, role).await?;
    let r3 = staged_missing_assignments(workspace, actor, role).await?;
    let r4 = stale_proposals(workspace, actor, role).await?;
    let total_count = r1.total_count + r2.total_count + r3.total_count + r4.total_count;
    Ok(ExceptionsOverview {
        total_count,
        reports: vec![r1, r2, r3, r4],
    })
}
