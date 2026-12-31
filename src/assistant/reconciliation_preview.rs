use std::collections::HashSet;
use std::time::Duration;

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::accounting::card_matching::left_out_lines;
use crate::accounting::reconciliation::{ReconciliationService, round_to_minor_units};
use crate::assistant::codemode_query::assert_no_sensitive_keys;
use crate::assistant::draft_preview::{
    DraftReversibilityDto, DraftWriteReviewDto, assistant_draft_writes_enabled, audit_write,
    decimal_string as format_money, fetch_member_for_share, fetch_workspace_fresh, sha256_hex,
};
use crate::models::{Reconciliation, ReconciliationMatch, StatementLine, Workspace, WorkspaceMember, WorkspaceRole};
use crate::tenancy::with_workspace_context;

pub const CONFIRM_MATCH_OP: &str = "reconciliation.confirm_match";
pub const UNMATCH_OP: &str = "reconciliation.unmatch";
pub const MAX_SPLIT_JOURNAL_LINES: usize = 25;
const REVIEW_TTL: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReconciliationMatchPreviewRequest {
    pub reconciliation_id: Uuid,
    pub statement_line_id: Uuid,
    pub journal_line_ids: Vec<Uuid>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReconciliationStatementLinePreviewDto {
    pub statement_line_id: Uuid,
    pub transaction_date: Date,
    pub description: String,
    pub reference: Option<String>,
    pub amount: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReconciliationJournalLinePreviewDto {
    pub journal_line_id: Uuid,
    pub journal_header_id: Uuid,
    pub entry_number: String,
    pub entry_date: Date,
    pub description: String,
    pub memo: Option<String>,
    pub signed_impact: String,
    pub matched_amount: String,
    pub href: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReconciliationMatchPreviewDto {
    pub kind: &'static str,
    pub operation: &'static str,
    pub mode: &'static str,
    pub writes_enabled: bool,
    pub execution_status: &'static str,
    pub reconciliation_id: Uuid,
    pub statement_end_date: Date,
    pub currency: String,
    pub statement_line: ReconciliationStatementLinePreviewDto,
    pub journal_lines: Vec<ReconciliationJournalLinePreviewDto>,
    pub matched_total: String,
    pub cleared_balance_before: String,
    pub cleared_balance_after: String,
    pub difference_before: String,
    pub difference_after: String,
    pub reconciliation_href: String,
    pub reversibility: DraftReversibilityDto,
    pub binding_hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<DraftWriteReviewDto>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReconciliationMatchReceiptDto {
    pub kind: &'static str,
    pub operation: String,
    pub status: String,
    pub receipt_id: Uuid,
    pub review_id: Uuid,
    pub reconciliation_id: Uuid,
    pub statement_line_id: Uuid,
    pub journal_line_ids: Vec<Uuid>,
    pub match_ids: Vec<Uuid>,
    pub currency: String,
    pub difference_before: String,
    pub difference_after: String,
    pub replayed: bool,
    pub can_unmatch: bool,
    pub href: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReconciliationUnmatchPreviewDto {
    pub kind: &'static str,
    pub operation: &'static str,
    pub execution_status: &'static str,
    pub original_receipt_id: Uuid,
    pub reconciliation_id: Uuid,
    pub statement_line_id: Uuid,
    pub journal_line_ids: Vec<Uuid>,
    pub match_ids: Vec<Uuid>,
    pub currency: String,
    pub difference_before: String,
    pub difference_after: String,
    pub binding_hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<DraftWriteReviewDto>,
    pub href: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct StoredConfirmMatchPayload {
    reconciliation_id: Uuid,
    statement_line_id: Uuid,
    journal_line_ids: Vec<Uuid>,
    difference_before: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct StoredUnmatchPayload {
    original_receipt_id: Uuid,
    reconciliation_id: Uuid,
    statement_line_id: Uuid,
    journal_line_ids: Vec<Uuid>,
    match_ids: Vec<Uuid>,
    snapshot_hash: String,
    difference_before: String,
    difference_after: String,
}

#[derive(Debug, laravel::db::FromRow)]
struct PendingWriteReviewRow {
    review_id: Uuid,
    operation: String,
    binding_hash: String,
    payload: Value,
    expires_at: Timestamp,
}

#[derive(Debug, laravel::db::FromRow)]
struct ReconciliationReceiptRow {
    receipt_id: Uuid,
    review_id: Uuid,
    operation: String,
    reconciliation_id: Uuid,
    statement_line_id: Uuid,
    journal_line_ids: Value,
    match_ids: Value,
    status: String,
    snapshot_hash: String,
    reconciliation_difference_before: String,
    reconciliation_difference_after: String,
}

#[derive(Debug, laravel::db::FromRow)]
struct FinancialAccountInfo {
    account_id: Uuid,
    currency_code: String,
}

#[derive(Debug, laravel::db::FromRow)]
struct LinkedAccountInfo {
    normal_balance: String,
}

#[derive(Debug, laravel::db::FromRow)]
struct PostedClearedLineRow {
    statement_line_id: Uuid,
    debit: Decimal,
    credit: Decimal,
    foreign_debit: Decimal,
    foreign_credit: Decimal,
}

#[derive(Debug, laravel::db::FromRow)]
struct CandidateJournalLineDetail {
    id: Uuid,
    journal_header_id: Uuid,
    entry_number: Option<String>,
    header_description: String,
    line_description: Option<String>,
    account_id: Uuid,
    currency_code: String,
    debit: Decimal,
    credit: Decimal,
    foreign_debit: Decimal,
    foreign_credit: Decimal,
    entry_date: Date,
    status: String,
    is_replaced: bool,
}

struct ResolvedMatchCandidate {
    reconciliation: Reconciliation,
    currency: String,
    statement_line: StatementLine,
    journal_lines: Vec<ReconciliationJournalLinePreviewDto>,
    matched_signed_sum: Decimal,
    cleared_balance_before: Decimal,
    cleared_balance_after: Decimal,
    difference_before: Decimal,
    difference_after: Decimal,
}

fn signed_impact(normal_balance: &str, debit: Decimal, credit: Decimal) -> Decimal {
    if normal_balance == "credit" {
        credit - debit
    } else {
        debit - credit
    }
}

fn new_nonce() -> String {
    format!("{}{}", str::uuid().simple(), str::uuid().simple())
}

fn compute_match_binding_hash(
    workspace_id: Uuid,
    actor_id: i64,
    member: &WorkspaceMember,
    rec: &Reconciliation,
    stmt_line: &StatementLine,
    journal_line_ids: &[Uuid],
    difference_before: &str,
) -> laravel::Result<String> {
    let mut sorted_ids = journal_line_ids.to_vec();
    sorted_ids.sort();
    let canonical = json!({
        "operation": CONFIRM_MATCH_OP,
        "workspace_id": workspace_id,
        "actor_id": actor_id,
        "member_id": member.id,
        "role": member.role,
        "member_updated_at": member.updated_at,
        "reconciliation_id": rec.id,
        "reconciliation_status": rec.status,
        "statement_end_date": rec.statement_end_date,
        "statement_ending_balance": format_money(&rec.statement_ending_balance),
        "statement_line_id": stmt_line.id,
        "statement_line_amount": format_money(&stmt_line.amount),
        "statement_line_is_ignored": stmt_line.is_ignored,
        "journal_line_ids": sorted_ids,
        "difference_before": difference_before,
    });
    Ok(sha256_hex(serde_json::to_string(&canonical)?.as_bytes()))
}

fn compute_unmatch_binding_hash(
    workspace_id: Uuid,
    actor_id: i64,
    member: &WorkspaceMember,
    rec: &Reconciliation,
    payload: &StoredUnmatchPayload,
) -> laravel::Result<String> {
    let canonical = json!({
        "operation": UNMATCH_OP,
        "workspace_id": workspace_id,
        "actor_id": actor_id,
        "member_id": member.id,
        "role": member.role,
        "member_updated_at": member.updated_at,
        "original_receipt_id": payload.original_receipt_id,
        "reconciliation_id": rec.id,
        "reconciliation_status": rec.status,
        "statement_line_id": payload.statement_line_id,
        "journal_line_ids": payload.journal_line_ids,
        "match_ids": payload.match_ids,
        "snapshot_hash": payload.snapshot_hash,
        "difference_before": payload.difference_before,
        "difference_after": payload.difference_after,
    });
    Ok(sha256_hex(serde_json::to_string(&canonical)?.as_bytes()))
}

fn compute_matches_snapshot_hash(
    reconciliation_id: Uuid,
    statement_line_id: Uuid,
    matches: &[ReconciliationMatch],
) -> laravel::Result<String> {
    let mut rows: Vec<(Uuid, Uuid, String)> = matches
        .iter()
        .map(|m| (m.id, m.journal_line_id, format_money(&m.matched_amount)))
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let canonical = json!({
        "reconciliation_id": reconciliation_id,
        "statement_line_id": statement_line_id,
        "matches": rows,
    });
    Ok(sha256_hex(serde_json::to_string(&canonical)?.as_bytes()))
}

async fn fetch_reconciliation_for_check(
    workspace_id: Uuid,
    reconciliation_id: Uuid,
    for_update: bool,
) -> laravel::Result<Option<Reconciliation>> {
    if for_update {
        db::query!(
            "SELECT * FROM reconciliations
             WHERE id = {reconciliation_id} AND workspace_id = {workspace_id}
             FOR UPDATE"
        )
        .select_one_as()
        .await
    } else {
        db::query!(
            "SELECT * FROM reconciliations
             WHERE id = {reconciliation_id} AND workspace_id = {workspace_id}"
        )
        .select_one_as()
        .await
    }
}

async fn fetch_statement_line_matches(
    workspace_id: Uuid,
    reconciliation_id: Uuid,
    statement_line_id: Uuid,
) -> laravel::Result<Vec<ReconciliationMatch>> {
    db::query!(
        "SELECT id, workspace_id, reconciliation_id, statement_line_id, journal_line_id,
                matched_amount, matched_by, match_source, created_at
         FROM reconciliation_matches
         WHERE workspace_id = {workspace_id}
           AND reconciliation_id = {reconciliation_id}
           AND statement_line_id = {statement_line_id}
         ORDER BY id ASC"
    )
    .select_as()
    .await
}

/// Computes `(currency, difference_before, difference_after)` from a single atomic snapshot of
/// currently posted, non-ignored matches so unmatching succeeds even after a matched journal is
/// voided, binds both before/after projections, and never attributes concurrent unrelated voids.
async fn compute_posted_unmatch_differences(
    workspace_id: Uuid,
    rec: &Reconciliation,
    ws_currency: &str,
    target_statement_line_id: Uuid,
) -> laravel::Result<(String, Decimal, Decimal)> {
    let fa_id = rec.financial_account_id;
    let fa: Option<FinancialAccountInfo> = db::query!(
        "SELECT account_id, currency_code
         FROM financial_accounts
         WHERE id = {fa_id} AND workspace_id = {workspace_id}"
    )
    .select_one_as()
    .await?;
    let Some(fa) = fa else {
        return Err(laravel::Error::msg("Financial account not found in workspace"));
    };
    let linked_acct_id = fa.account_id;
    let acct: Option<LinkedAccountInfo> = db::query!(
        "SELECT normal_balance
         FROM accounts
         WHERE id = {linked_acct_id} AND workspace_id = {workspace_id}"
    )
    .select_one_as()
    .await?;
    let Some(acct) = acct else {
        return Err(laravel::Error::msg("Linked ledger account not found in workspace"));
    };

    let rec_id = rec.id;
    let rows: Vec<PostedClearedLineRow> = db::query!(
        "SELECT rm.statement_line_id, jl.debit, jl.credit, jl.foreign_debit, jl.foreign_credit
         FROM reconciliation_matches rm
         INNER JOIN statement_lines sl ON sl.id = rm.statement_line_id
         INNER JOIN journal_lines jl ON jl.id = rm.journal_line_id
         INNER JOIN journal_headers jh ON jh.id = jl.journal_header_id
         WHERE rm.workspace_id = {workspace_id}
           AND rm.reconciliation_id = {rec_id}
           AND sl.is_ignored = FALSE
           AND jh.status = 'posted'
           AND jl.account_id = {linked_acct_id}"
    )
    .select_as()
    .await?;

    let use_foreign = fa.currency_code != ws_currency;
    let mut cleared_before = Decimal::from(0);
    let mut cleared_after = Decimal::from(0);
    for row in rows {
        let impact = if use_foreign {
            signed_impact(&acct.normal_balance, row.foreign_debit, row.foreign_credit)
        } else {
            signed_impact(&acct.normal_balance, row.debit, row.credit)
        };
        let impact = round_to_minor_units(&impact, &fa.currency_code);
        cleared_before += impact.clone();
        if row.statement_line_id != target_statement_line_id {
            cleared_after += impact;
        }
    }

    let difference = |cleared: Decimal| {
        round_to_minor_units(&rec.statement_ending_balance, &fa.currency_code)
            - round_to_minor_units(&(rec.beginning_balance.clone() + cleared), &fa.currency_code)
    };
    let (diff_before, diff_after) = (difference(cleared_before), difference(cleared_after));
    Ok((fa.currency_code, diff_before, diff_after))
}

async fn resolve_match_candidate(
    workspace_id: Uuid,
    workspace_slug: &str,
    ws_currency: &str,
    reconciliation_id: Uuid,
    statement_line_id: Uuid,
    journal_line_ids: &[Uuid],
    for_update: bool,
) -> laravel::Result<Result<ResolvedMatchCandidate, (u16, String)>> {
    if journal_line_ids.is_empty() {
        return Ok(Err((422, "At least one journal_line_id is required to match".into())));
    }
    if journal_line_ids.len() > MAX_SPLIT_JOURNAL_LINES {
        return Ok(Err((
            422,
            format!("Split match cannot exceed {MAX_SPLIT_JOURNAL_LINES} journal lines"),
        )));
    }
    let unique_ids: HashSet<Uuid> = journal_line_ids.iter().copied().collect();
    if unique_ids.len() != journal_line_ids.len() {
        return Ok(Err((422, "Duplicate journal_line_id in split match".into())));
    }

    let Some(rec) = fetch_reconciliation_for_check(workspace_id, reconciliation_id, for_update).await? else {
        return Ok(Err((404, "Reconciliation not found in workspace".into())));
    };
    if rec.status != "in_progress" {
        return Ok(Err((409, "Only in-progress reconciliations can be matched".into())));
    }

    let fa_id = rec.financial_account_id;
    let fa: Option<FinancialAccountInfo> = db::query!(
        "SELECT account_id, currency_code
         FROM financial_accounts
         WHERE id = {fa_id} AND workspace_id = {workspace_id}"
    )
    .select_one_as()
    .await?;
    let Some(fa) = fa else {
        return Ok(Err((404, "Financial account not found in workspace".into())));
    };

    let linked_acct_id = fa.account_id;
    let acct: Option<LinkedAccountInfo> = db::query!(
        "SELECT normal_balance
         FROM accounts
         WHERE id = {linked_acct_id} AND workspace_id = {workspace_id}"
    )
    .select_one_as()
    .await?;
    let Some(acct) = acct else {
        return Ok(Err((404, "Linked ledger account not found in workspace".into())));
    };

    let stmt_line: Option<StatementLine> = if for_update {
        db::query!(
            "SELECT id, workspace_id, reconciliation_id, transaction_date, description,
                    reference, amount, external_id, is_ignored, bbox, page, created_at, updated_at
             FROM statement_lines
             WHERE id = {statement_line_id}
               AND reconciliation_id = {reconciliation_id}
               AND workspace_id = {workspace_id}
             FOR UPDATE"
        )
        .select_one_as()
        .await?
    } else {
        db::query!(
            "SELECT id, workspace_id, reconciliation_id, transaction_date, description,
                    reference, amount, external_id, is_ignored, bbox, page, created_at, updated_at
             FROM statement_lines
             WHERE id = {statement_line_id}
               AND reconciliation_id = {reconciliation_id}
               AND workspace_id = {workspace_id}"
        )
        .select_one_as()
        .await?
    };

    let Some(stmt_line) = stmt_line else {
        return Ok(Err((404, "Statement line not found in reconciliation".into())));
    };
    if stmt_line.is_ignored {
        return Ok(Err((
            422,
            "Cannot match an ignored statement line; unignore it first".into(),
        )));
    }

    let existing_matches = fetch_statement_line_matches(workspace_id, reconciliation_id, statement_line_id).await?;
    if !existing_matches.is_empty() {
        return Ok(Err((
            409,
            "Statement line is already matched; unmatch it before confirming a new match".into(),
        )));
    }

    let use_foreign = fa.currency_code != ws_currency;
    let statement_amount = round_to_minor_units(&stmt_line.amount, &fa.currency_code);
    let expected_positive = statement_amount > Decimal::from(0);
    let mut matched_signed_sum = Decimal::from(0);
    let mut resolved_lines = Vec::with_capacity(journal_line_ids.len());
    let left_out = left_out_lines(workspace_id, fa_id).await?;

    for &jl_id in journal_line_ids {
        let jl: Option<CandidateJournalLineDetail> = db::query!(
            "SELECT jl.id,
                    jl.journal_header_id,
                    jh.entry_number,
                    jh.description AS header_description,
                    jl.description AS line_description,
                    jl.account_id,
                    jl.currency_code,
                    jl.debit,
                    jl.credit,
                    jl.foreign_debit,
                    jl.foreign_credit,
                    jh.entry_date,
                    jh.status,
                    EXISTS (
                        SELECT 1 FROM journal_headers successor
                        WHERE successor.workspace_id = jh.workspace_id
                          AND successor.replaces_journal_id IN (jh.id, jh.reverses_journal_id)
                          AND successor.source <> 'system'
                    ) AS is_replaced
             FROM journal_lines jl
             INNER JOIN journal_headers jh ON jh.id = jl.journal_header_id
             WHERE jl.id = {jl_id} AND jl.workspace_id = {workspace_id}"
        )
        .select_one_as()
        .await?;

        let Some(jl) = jl else {
            return Ok(Err((422, format!("Journal line {jl_id} not found in workspace"))));
        };
        let (Some(entry_number), "posted") = (jl.entry_number, jl.status.as_str()) else {
            return Ok(Err((422, "Only posted journal lines can be reconciled".into())));
        };
        if jl.is_replaced || left_out.contains(&jl.id) {
            return Ok(Err((
                422,
                "This entry was corrected. Match the entry that replaced it.".into(),
            )));
        }
        if jl.entry_date > rec.statement_end_date {
            return Ok(Err((
                422,
                format!(
                    "Journal line entry date ({}) is after the reconciliation statement end date ({})",
                    jl.entry_date, rec.statement_end_date
                ),
            )));
        }
        if jl.account_id != fa.account_id {
            return Ok(Err((
                422,
                "Journal line account does not match the financial account's linked ledger account".into(),
            )));
        }
        if use_foreign && jl.currency_code != fa.currency_code {
            return Ok(Err((
                422,
                format!(
                    "Journal line currency ({}) does not match foreign financial account currency ({})",
                    jl.currency_code, fa.currency_code
                ),
            )));
        }

        let already_claimed: bool = db::query!(
            "SELECT EXISTS (
                SELECT 1 FROM reconciliation_matches
                WHERE journal_line_id = {jl_id}
            )"
        )
        .scalar()
        .await?
        .unwrap_or(false);
        if already_claimed {
            return Ok(Err((
                409,
                "This entry is already matched to another statement line".into(),
            )));
        }

        let ledger_amount = if use_foreign {
            signed_impact(&acct.normal_balance, jl.foreign_debit, jl.foreign_credit)
        } else {
            signed_impact(&acct.normal_balance, jl.debit, jl.credit)
        };
        let impact = round_to_minor_units(&ledger_amount, &fa.currency_code);
        if impact == Decimal::from(0) {
            return Ok(Err((422, "Journal line has zero net impact".into())));
        }
        if (impact > Decimal::from(0)) != expected_positive {
            return Ok(Err((
                422,
                "Mixed-sign split or opposite-direction match rejected: every matched journal line must share the statement line's sign".into(),
            )));
        }

        matched_signed_sum += impact.clone();
        resolved_lines.push(ReconciliationJournalLinePreviewDto {
            journal_line_id: jl.id,
            journal_header_id: jl.journal_header_id,
            entry_number,
            entry_date: jl.entry_date,
            description: jl.header_description,
            memo: jl.line_description,
            signed_impact: format_money(&impact),
            matched_amount: format_money(&impact.abs()),
            href: format!("/w/{workspace_slug}/transactions/{}", jl.journal_header_id),
        });
    }

    if matched_signed_sum != statement_amount {
        return Ok(Err((
            422,
            format!(
                "Matched journal lines total ({matched_signed_sum}) does not equal statement line amount ({statement_amount})"
            ),
        )));
    }

    let detail = Box::pin(ReconciliationService::get_detail(workspace_id, reconciliation_id)).await?;
    let cleared_balance_before = detail.cleared_balance;
    let cleared_balance_after = cleared_balance_before.clone() + matched_signed_sum.clone();
    let difference_before = detail.difference;
    let difference_after = round_to_minor_units(&rec.statement_ending_balance, &fa.currency_code)
        - round_to_minor_units(&cleared_balance_after, &fa.currency_code);

    Ok(Ok(ResolvedMatchCandidate {
        reconciliation: rec,
        currency: fa.currency_code,
        statement_line: stmt_line,
        journal_lines: resolved_lines,
        matched_signed_sum,
        cleared_balance_before,
        cleared_balance_after,
        difference_before,
        difference_after,
    }))
}

async fn invalidate_pending_review_if_disabled(
    workspace_id: Uuid,
    actor_id: i64,
    role: WorkspaceRole,
    review_id: Uuid,
) -> laravel::Result<()> {
    with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
        let deleted: Option<PendingWriteReviewRow> = db::query!(
            "DELETE FROM assistant_write_reviews
             WHERE review_id = {review_id} AND workspace_id = {workspace_id} AND actor_id = {actor_id}
             RETURNING review_id, operation, binding_hash, payload, expires_at"
        )
        .delete_returning_as()
        .await?;
        if let Some(row) = deleted {
            audit_write(
                workspace_id,
                actor_id,
                row.review_id,
                &row.operation,
                "invalidated_writes_disabled",
                json!({ "review_id": row.review_id }),
            )
            .await?;
        }
        Ok(())
    })
    .await
}

/// Validates and builds an impact preview for `reconciliation.confirm_match`.
/// Performs zero database writes when `BOOKS_ASSISTANT_DRAFT_WRITES=false`.
pub async fn preview_reconciliation_match(
    workspace: &Workspace,
    actor_id: i64,
    role: WorkspaceRole,
    input: &ReconciliationMatchPreviewRequest,
) -> laravel::Result<ReconciliationMatchPreviewDto> {
    if !role.can_reconcile() {
        laravel::abort!(403, "Role is not permitted to reconcile bank statements");
    }

    let workspace_id = workspace.id;
    let workspace_slug = workspace.slug.clone();
    let writes_enabled = assistant_draft_writes_enabled();
    let reconciliation_id = input.reconciliation_id;
    let statement_line_id = input.statement_line_id;
    let journal_line_ids = input.journal_line_ids.clone();

    let outcome: Result<ReconciliationMatchPreviewDto, (u16, String)> =
        with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
            let Some(member) = fetch_member_for_share(workspace_id, actor_id).await? else {
                return Ok(Err((403, "Workspace membership not found".into())));
            };
            if member.role != role.as_str() {
                return Ok(Err((403, "Workspace role changed; refresh and retry".into())));
            }
            let ws_fresh = fetch_workspace_fresh(workspace_id).await?;

            let resolved = match Box::pin(resolve_match_candidate(
                workspace_id,
                &workspace_slug,
                &ws_fresh.functional_currency,
                reconciliation_id,
                statement_line_id,
                &journal_line_ids,
                false,
            ))
            .await?
            {
                Ok(c) => c,
                Err(err) => return Ok(Err(err)),
            };

            let difference_before_str = format_money(&resolved.difference_before);
            let difference_after_str = format_money(&resolved.difference_after);
            let binding_hash = compute_match_binding_hash(
                workspace_id,
                actor_id,
                &member,
                &resolved.reconciliation,
                &resolved.statement_line,
                &journal_line_ids,
                &difference_before_str,
            )?;

            let review = if writes_enabled {
                let review_id = str::uuid();
                let nonce = new_nonce();
                let nonce_hash = sha256_hex(nonce.as_bytes());
                let expires_at = laravel::now().timestamp() + REVIEW_TTL;
                let stored_payload = serde_json::to_value(StoredConfirmMatchPayload {
                    reconciliation_id,
                    statement_line_id,
                    journal_line_ids: journal_line_ids.clone(),
                    difference_before: difference_before_str.clone(),
                })?;

                db::query!(
                    "INSERT INTO assistant_write_reviews
                     (review_id, workspace_id, actor_id, operation, target_journal_id, nonce_hash, binding_hash, payload, expires_at)
                     VALUES ({review_id}, {workspace_id}, {actor_id}, {CONFIRM_MATCH_OP}, NULL, {nonce_hash}, {binding_hash}, {stored_payload}, {expires_at})"
                )
                .insert()
                .await?;

                Some(DraftWriteReviewDto {
                    review_id,
                    nonce,
                    expires_at,
                })
            } else {
                None
            };

            Ok(Ok(ReconciliationMatchPreviewDto {
                kind: "reconciliation_match_preview",
                operation: CONFIRM_MATCH_OP,
                mode: if writes_enabled {
                    "approval_ready"
                } else {
                    "preview_only"
                },
                writes_enabled,
                execution_status: if writes_enabled {
                    "awaiting_approval"
                } else {
                    "preview_only"
                },
                reconciliation_id,
                statement_end_date: resolved.reconciliation.statement_end_date,
                currency: resolved.currency,
                statement_line: ReconciliationStatementLinePreviewDto {
                    statement_line_id: resolved.statement_line.id,
                    transaction_date: resolved.statement_line.transaction_date,
                    description: resolved.statement_line.description,
                    reference: resolved.statement_line.reference,
                    amount: format_money(&resolved.statement_line.amount),
                },
                journal_lines: resolved.journal_lines,
                matched_total: format_money(&resolved.matched_signed_sum),
                cleared_balance_before: format_money(&resolved.cleared_balance_before),
                cleared_balance_after: format_money(&resolved.cleared_balance_after),
                difference_before: difference_before_str,
                difference_after: difference_after_str,
                reconciliation_href: format!("/w/{workspace_slug}/reconciliations/{reconciliation_id}"),
                reversibility: DraftReversibilityDto {
                    kind: "reversible_unmatch",
                    requires_fresh_approval: true,
                    summary: "Reversible while the reconciliation remains in progress via fresh-approval unmatch.",
                },
                binding_hash,
                review,
            }))
        })
        .await?;

    let mut preview = match outcome {
        Ok(dto) => dto,
        Err((403, msg)) => laravel::abort!(403, msg),
        Err((404, msg)) => laravel::abort!(404, msg),
        Err((409, msg)) => laravel::abort!(409, msg),
        Err((_, msg)) => laravel::abort!(422, msg),
    };

    let review = preview.review.take();
    assert_no_sensitive_keys(&serde_json::to_value(&preview)?)?;
    preview.review = review;
    Ok(preview)
}

/// Executes a previously previewed `reconciliation.confirm_match` review after explicit human approval.
pub async fn approve_reconciliation_match(
    workspace: &Workspace,
    actor_id: i64,
    role: WorkspaceRole,
    review_id: Uuid,
    nonce: &str,
) -> laravel::Result<ReconciliationMatchReceiptDto> {
    if !role.can_reconcile() {
        laravel::abort!(403, "Role is not permitted to reconcile bank statements");
    }

    let workspace_id = workspace.id;
    let workspace_slug = workspace.slug.clone();
    let nonce_hash = sha256_hex(nonce.as_bytes());

    if !assistant_draft_writes_enabled() {
        invalidate_pending_review_if_disabled(workspace_id, actor_id, role, review_id).await?;
        laravel::abort!(403, "Assistant writes are disabled");
    }

    let outcome: Result<ReconciliationMatchReceiptDto, (u16, String)> =
        with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
            let Some(member) = fetch_member_for_share(workspace_id, actor_id).await? else {
                laravel::abort!(403, "Workspace membership not found");
            };
            if member.role != role.as_str() {
                laravel::abort!(403, "Workspace role changed; request a fresh preview");
            }
            let ws_fresh = fetch_workspace_fresh(workspace_id).await?;

            let existing: Option<ReconciliationReceiptRow> = db::query!(
                "SELECT receipt_id, review_id, operation, reconciliation_id, statement_line_id,
                        journal_line_ids, match_ids, status, snapshot_hash,
                        reconciliation_difference_before, reconciliation_difference_after
                 FROM assistant_reconciliation_receipts
                 WHERE workspace_id = {workspace_id}
                   AND actor_id = {actor_id}
                   AND review_id = {review_id}
                   AND operation = 'reconciliation.confirm_match'
                   AND nonce_hash = {nonce_hash}"
            )
            .select_one_as()
            .await?;

            if let Some(existing) = existing {
                let journal_line_ids: Vec<Uuid> = serde_json::from_value(existing.journal_line_ids)?;
                let match_ids: Vec<Uuid> = serde_json::from_value(existing.match_ids)?;
                let rec = fetch_reconciliation_for_check(workspace_id, existing.reconciliation_id, false).await?;
                let live_matches = fetch_statement_line_matches(
                    workspace_id,
                    existing.reconciliation_id,
                    existing.statement_line_id,
                )
                .await?;
                let live_snapshot = compute_matches_snapshot_hash(
                    existing.reconciliation_id,
                    existing.statement_line_id,
                    &live_matches,
                )?;
                let can_unmatch = rec.as_ref().is_some_and(|r| r.status == "in_progress")
                    && !live_matches.is_empty()
                    && live_snapshot == existing.snapshot_hash;
                let currency = match rec {
                    Some(r) => {
                        let fa_id = r.financial_account_id;
                        db::query!(
                            "SELECT currency_code FROM financial_accounts
                             WHERE id = {fa_id} AND workspace_id = {workspace_id}"
                        )
                        .scalar::<String>()
                        .await?
                        .unwrap_or_else(|| ws_fresh.functional_currency.clone())
                    }
                    None => ws_fresh.functional_currency.clone(),
                };
                return Ok(Ok(ReconciliationMatchReceiptDto {
                    kind: "reconciliation_match_receipt",
                    operation: existing.operation,
                    status: existing.status,
                    receipt_id: existing.receipt_id,
                    review_id: existing.review_id,
                    reconciliation_id: existing.reconciliation_id,
                    statement_line_id: existing.statement_line_id,
                    journal_line_ids,
                    match_ids,
                    currency,
                    difference_before: existing.reconciliation_difference_before,
                    difference_after: existing.reconciliation_difference_after,
                    replayed: true,
                    can_unmatch,
                    href: format!("/w/{workspace_slug}/reconciliations/{}", existing.reconciliation_id),
                }));
            }

            let pending: Option<PendingWriteReviewRow> = db::query!(
                "DELETE FROM assistant_write_reviews
                 WHERE review_id = {review_id}
                   AND workspace_id = {workspace_id}
                   AND actor_id = {actor_id}
                   AND operation = 'reconciliation.confirm_match'
                   AND nonce_hash = {nonce_hash}
                 RETURNING review_id, operation, binding_hash, payload, expires_at"
            )
            .delete_returning_as()
            .await?;

            let Some(pending) = pending else {
                audit_write(
                    workspace_id,
                    actor_id,
                    review_id,
                    CONFIRM_MATCH_OP,
                    "rejected",
                    json!({ "review_id": review_id }),
                )
                .await?;
                laravel::abort!(
                    409,
                    "Approval review is invalid, already used, or belongs to another actor"
                );
            };

            let slug_for_tx = workspace_slug.clone();
            let tx_result: laravel::Result<Result<ReconciliationMatchReceiptDto, (&'static str, u16, String)>> =
                db::transaction(async move |_| {
                    if pending.expires_at <= laravel::now().timestamp() {
                        return Ok(Err((
                            "expired",
                            409,
                            "Approval review has expired; request a fresh preview".into(),
                        )));
                    }

                    let payload: StoredConfirmMatchPayload = serde_json::from_value(pending.payload)?;
                    let resolved = match Box::pin(resolve_match_candidate(
                        workspace_id,
                        &slug_for_tx,
                        &ws_fresh.functional_currency,
                        payload.reconciliation_id,
                        payload.statement_line_id,
                        &payload.journal_line_ids,
                        true,
                    ))
                    .await?
                    {
                        Ok(c) => c,
                        Err((_code, msg)) => {
                            return Ok(Err(("stale", 409, msg)));
                        }
                    };

                    let live_diff_before = format_money(&resolved.difference_before);
                    let recomputed = compute_match_binding_hash(
                        workspace_id,
                        actor_id,
                        &member,
                        &resolved.reconciliation,
                        &resolved.statement_line,
                        &payload.journal_line_ids,
                        &live_diff_before,
                    )?;
                    if recomputed != pending.binding_hash {
                        return Ok(Err((
                            "stale",
                            409,
                            "Preview is stale (reconciliation or membership state changed); request a fresh preview"
                                .into(),
                        )));
                    }

                    let created = Box::pin(ReconciliationService::match_statement_line(
                        workspace_id,
                        actor_id,
                        payload.reconciliation_id,
                        payload.statement_line_id,
                        payload.journal_line_ids.clone(),
                    ))
                    .await?;

                    let after_detail =
                        Box::pin(ReconciliationService::get_detail(workspace_id, payload.reconciliation_id)).await?;
                    let diff_after_str = format_money(&after_detail.difference);
                    let snapshot_hash = compute_matches_snapshot_hash(
                        payload.reconciliation_id,
                        payload.statement_line_id,
                        &created,
                    )?;
                    let match_ids: Vec<Uuid> = created.iter().map(|m| m.id).collect();
                    let journal_line_ids_json = serde_json::to_value(&payload.journal_line_ids)?;
                    let match_ids_json = serde_json::to_value(&match_ids)?;

                    let receipt_id = str::uuid();
                    let operation = CONFIRM_MATCH_OP;
                    let status = "matched";
                    let rec_id = payload.reconciliation_id;
                    let stmt_id = payload.statement_line_id;

                    db::query!(
                        "INSERT INTO assistant_reconciliation_receipts
                         (receipt_id, review_id, workspace_id, actor_id, operation, nonce_hash, binding_hash,
                          reconciliation_id, statement_line_id, journal_line_ids, match_ids, status,
                          snapshot_hash, reconciliation_difference_before, reconciliation_difference_after)
                         VALUES (
                          {receipt_id}, {review_id}, {workspace_id}, {actor_id}, {operation}, {nonce_hash}, {recomputed},
                          {rec_id}, {stmt_id}, {journal_line_ids_json}, {match_ids_json}, {status},
                          {snapshot_hash}, {live_diff_before}, {diff_after_str}
                         )"
                    )
                    .insert()
                    .await?;

                    Ok(Ok(ReconciliationMatchReceiptDto {
                        kind: "reconciliation_match_receipt",
                        operation: operation.to_string(),
                        status: status.to_string(),
                        receipt_id,
                        review_id,
                        reconciliation_id: rec_id,
                        statement_line_id: stmt_id,
                        journal_line_ids: payload.journal_line_ids,
                        match_ids,
                        currency: resolved.currency,
                        difference_before: live_diff_before,
                        difference_after: diff_after_str,
                        replayed: false,
                        can_unmatch: true,
                        href: format!("/w/{slug_for_tx}/reconciliations/{rec_id}"),
                    }))
                })
                .await;

            match tx_result {
                Ok(Ok(dto)) => {
                    audit_write(
                        workspace_id,
                        actor_id,
                        dto.review_id,
                        CONFIRM_MATCH_OP,
                        "invoked",
                        json!({
                            "receipt_id": dto.receipt_id,
                            "reconciliation_id": dto.reconciliation_id,
                            "statement_line_id": dto.statement_line_id,
                            "match_ids": dto.match_ids,
                        }),
                    )
                    .await?;
                    Ok(Ok(dto))
                }
                Ok(Err((outcome, code, msg))) => {
                    audit_write(
                        workspace_id,
                        actor_id,
                        pending.review_id,
                        CONFIRM_MATCH_OP,
                        outcome,
                        json!({ "review_id": pending.review_id }),
                    )
                    .await?;
                    Ok(Err((code, msg)))
                }
                Err(err) => {
                    audit_write(
                        workspace_id,
                        actor_id,
                        pending.review_id,
                        CONFIRM_MATCH_OP,
                        "failed",
                        json!({ "review_id": pending.review_id }),
                    )
                    .await?;
                    Err(err)
                }
            }
        })
        .await?;

    let receipt = match outcome {
        Ok(dto) => dto,
        Err((409, msg)) => laravel::abort!(409, msg),
        Err((_, msg)) => laravel::abort!(422, msg),
    };

    assert_no_sensitive_keys(&serde_json::to_value(&receipt)?)?;
    Ok(receipt)
}

/// Builds a fresh-approval preview for `reconciliation.unmatch` on a receipt created by
/// `reconciliation.confirm_match`. Refuses if the reconciliation is completed or the matches changed.
pub async fn preview_reconciliation_unmatch(
    workspace: &Workspace,
    actor_id: i64,
    role: WorkspaceRole,
    receipt_id: Uuid,
) -> laravel::Result<ReconciliationUnmatchPreviewDto> {
    if !role.can_reconcile() {
        laravel::abort!(403, "Role is not permitted to reconcile bank statements");
    }
    if !assistant_draft_writes_enabled() {
        laravel::abort!(403, "Assistant writes are disabled");
    }

    let workspace_id = workspace.id;
    let workspace_slug = workspace.slug.clone();

    let outcome: Result<ReconciliationUnmatchPreviewDto, (u16, String)> =
        with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
            let Some(member) = fetch_member_for_share(workspace_id, actor_id).await? else {
                return Ok(Err((403, "Workspace membership not found".into())));
            };
            if member.role != role.as_str() {
                return Ok(Err((403, "Workspace role changed; refresh and retry".into())));
            }
            let ws_fresh = fetch_workspace_fresh(workspace_id).await?;

            let original: Option<ReconciliationReceiptRow> = db::query!(
                "SELECT receipt_id, review_id, operation, reconciliation_id, statement_line_id,
                        journal_line_ids, match_ids, status, snapshot_hash,
                        reconciliation_difference_before, reconciliation_difference_after
                 FROM assistant_reconciliation_receipts
                 WHERE workspace_id = {workspace_id}
                   AND actor_id = {actor_id}
                   AND receipt_id = {receipt_id}
                   AND operation = 'reconciliation.confirm_match'"
            )
            .select_one_as()
            .await?;

            let Some(original) = original else {
                return Ok(Err((404, "Reconciliation match receipt not found".into())));
            };

            let Some(rec) = fetch_reconciliation_for_check(workspace_id, original.reconciliation_id, false).await?
            else {
                return Ok(Err((409, "Reconciliation no longer exists".into())));
            };
            if rec.status != "in_progress" {
                return Ok(Err((
                    409,
                    "Cannot unmatch: reconciliation is no longer in progress".into(),
                )));
            }

            let live_matches = fetch_statement_line_matches(
                workspace_id,
                original.reconciliation_id,
                original.statement_line_id,
            )
            .await?;
            if live_matches.is_empty() {
                return Ok(Err((409, "Cannot unmatch: statement line is already unmatched".into())));
            }

            let live_snapshot = compute_matches_snapshot_hash(
                original.reconciliation_id,
                original.statement_line_id,
                &live_matches,
            )?;
            if live_snapshot != original.snapshot_hash {
                return Ok(Err((
                    409,
                    "Cannot unmatch via assistant: reconciliation matches were modified outside this receipt".into(),
                )));
            }

            let stmt_line: Option<StatementLine> = db::query!(
                "SELECT id, workspace_id, reconciliation_id, transaction_date, description,
                        reference, amount, external_id, is_ignored, bbox, page, created_at, updated_at
                 FROM statement_lines
                 WHERE id = {original.statement_line_id}
                   AND reconciliation_id = {original.reconciliation_id}
                   AND workspace_id = {workspace_id}"
            )
            .select_one_as()
            .await?;
            let Some(stmt_line) = stmt_line else {
                return Ok(Err((409, "Statement line no longer exists".into())));
            };

            let (currency, diff_before, diff_after) = compute_posted_unmatch_differences(
                workspace_id,
                &rec,
                &ws_fresh.functional_currency,
                stmt_line.id,
            )
            .await?;
            let diff_before_str = format_money(&diff_before);
            let diff_after_str = format_money(&diff_after);

            let journal_line_ids: Vec<Uuid> = serde_json::from_value(original.journal_line_ids)?;
            let match_ids: Vec<Uuid> = serde_json::from_value(original.match_ids)?;

            let payload = StoredUnmatchPayload {
                original_receipt_id: original.receipt_id,
                reconciliation_id: original.reconciliation_id,
                statement_line_id: original.statement_line_id,
                journal_line_ids: journal_line_ids.clone(),
                match_ids: match_ids.clone(),
                snapshot_hash: original.snapshot_hash,
                difference_before: diff_before_str.clone(),
                difference_after: diff_after_str.clone(),
            };
            let binding_hash = compute_unmatch_binding_hash(workspace_id, actor_id, &member, &rec, &payload)?;

            let review_id = str::uuid();
            let nonce = new_nonce();
            let nonce_hash = sha256_hex(nonce.as_bytes());
            let expires_at = laravel::now().timestamp() + REVIEW_TTL;
            let payload_json = serde_json::to_value(&payload)?;

            db::query!(
                "INSERT INTO assistant_write_reviews
                 (review_id, workspace_id, actor_id, operation, target_journal_id, nonce_hash, binding_hash, payload, expires_at)
                 VALUES ({review_id}, {workspace_id}, {actor_id}, {UNMATCH_OP}, NULL, {nonce_hash}, {binding_hash}, {payload_json}, {expires_at})"
            )
            .insert()
            .await?;

            Ok(Ok(ReconciliationUnmatchPreviewDto {
                kind: "reconciliation_unmatch_preview",
                operation: UNMATCH_OP,
                execution_status: "awaiting_approval",
                original_receipt_id: original.receipt_id,
                reconciliation_id: original.reconciliation_id,
                statement_line_id: original.statement_line_id,
                journal_line_ids,
                match_ids,
                currency,
                difference_before: diff_before_str,
                difference_after: diff_after_str,
                binding_hash,
                review: Some(DraftWriteReviewDto {
                    review_id,
                    nonce,
                    expires_at,
                }),
                href: format!("/w/{workspace_slug}/reconciliations/{}", original.reconciliation_id),
            }))
        })
        .await?;

    let mut preview = match outcome {
        Ok(dto) => dto,
        Err((403, msg)) => laravel::abort!(403, msg),
        Err((404, msg)) => laravel::abort!(404, msg),
        Err((_, msg)) => laravel::abort!(409, msg),
    };

    let review = preview.review.take();
    assert_no_sensitive_keys(&serde_json::to_value(&preview)?)?;
    preview.review = review;
    Ok(preview)
}

/// Executes a fresh-approval `reconciliation.unmatch` review after re-locking and re-verifying
/// that the reconciliation is still in progress and the exact matches from the receipt are intact.
pub async fn approve_reconciliation_unmatch(
    workspace: &Workspace,
    actor_id: i64,
    role: WorkspaceRole,
    review_id: Uuid,
    nonce: &str,
) -> laravel::Result<ReconciliationMatchReceiptDto> {
    if !role.can_reconcile() {
        laravel::abort!(403, "Role is not permitted to reconcile bank statements");
    }

    let workspace_id = workspace.id;
    let workspace_slug = workspace.slug.clone();
    let nonce_hash = sha256_hex(nonce.as_bytes());

    if !assistant_draft_writes_enabled() {
        invalidate_pending_review_if_disabled(workspace_id, actor_id, role, review_id).await?;
        laravel::abort!(403, "Assistant writes are disabled");
    }

    let outcome: Result<ReconciliationMatchReceiptDto, String> =
        with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
            let Some(member) = fetch_member_for_share(workspace_id, actor_id).await? else {
                laravel::abort!(403, "Workspace membership not found");
            };
            if member.role != role.as_str() {
                laravel::abort!(403, "Workspace role changed; request a fresh preview");
            }
            let ws_fresh = fetch_workspace_fresh(workspace_id).await?;

            let existing: Option<ReconciliationReceiptRow> = db::query!(
                "SELECT receipt_id, review_id, operation, reconciliation_id, statement_line_id,
                        journal_line_ids, match_ids, status, snapshot_hash,
                        reconciliation_difference_before, reconciliation_difference_after
                 FROM assistant_reconciliation_receipts
                 WHERE workspace_id = {workspace_id}
                   AND actor_id = {actor_id}
                   AND review_id = {review_id}
                   AND operation = 'reconciliation.unmatch'
                   AND nonce_hash = {nonce_hash}"
            )
            .select_one_as()
            .await?;

            if let Some(existing) = existing {
                let journal_line_ids: Vec<Uuid> = serde_json::from_value(existing.journal_line_ids)?;
                let match_ids: Vec<Uuid> = serde_json::from_value(existing.match_ids)?;
                let rec = fetch_reconciliation_for_check(workspace_id, existing.reconciliation_id, false).await?;
                let currency = match rec {
                    Some(r) => {
                        let fa_id = r.financial_account_id;
                        db::query!(
                            "SELECT currency_code FROM financial_accounts
                             WHERE id = {fa_id} AND workspace_id = {workspace_id}"
                        )
                        .scalar::<String>()
                        .await?
                        .unwrap_or_else(|| ws_fresh.functional_currency.clone())
                    }
                    None => ws_fresh.functional_currency.clone(),
                };
                return Ok(Ok(ReconciliationMatchReceiptDto {
                    kind: "reconciliation_match_receipt",
                    operation: existing.operation,
                    status: existing.status,
                    receipt_id: existing.receipt_id,
                    review_id: existing.review_id,
                    reconciliation_id: existing.reconciliation_id,
                    statement_line_id: existing.statement_line_id,
                    journal_line_ids,
                    match_ids,
                    currency,
                    difference_before: existing.reconciliation_difference_before,
                    difference_after: existing.reconciliation_difference_after,
                    replayed: true,
                    can_unmatch: false,
                    href: format!("/w/{workspace_slug}/reconciliations/{}", existing.reconciliation_id),
                }));
            }

            let pending: Option<PendingWriteReviewRow> = db::query!(
                "DELETE FROM assistant_write_reviews
                 WHERE review_id = {review_id}
                   AND workspace_id = {workspace_id}
                   AND actor_id = {actor_id}
                   AND operation = 'reconciliation.unmatch'
                   AND nonce_hash = {nonce_hash}
                 RETURNING review_id, operation, binding_hash, payload, expires_at"
            )
            .delete_returning_as()
            .await?;

            let Some(pending) = pending else {
                audit_write(
                    workspace_id,
                    actor_id,
                    review_id,
                    UNMATCH_OP,
                    "rejected",
                    json!({ "review_id": review_id }),
                )
                .await?;
                laravel::abort!(
                    409,
                    "Unmatch approval review is invalid, already used, or belongs to another actor"
                );
            };

            let slug_for_tx = workspace_slug.clone();
            let tx_result: laravel::Result<Result<ReconciliationMatchReceiptDto, (&'static str, String)>> =
                db::transaction(async move |_| {
                    if pending.expires_at <= laravel::now().timestamp() {
                        return Ok(Err((
                            "expired",
                            "Unmatch approval review has expired; request a fresh preview".into(),
                        )));
                    }

                    let payload: StoredUnmatchPayload = serde_json::from_value(pending.payload)?;
                    let Some(rec) =
                        fetch_reconciliation_for_check(workspace_id, payload.reconciliation_id, true).await?
                    else {
                        return Ok(Err(("not_found", "Reconciliation no longer exists".into())));
                    };
                    if rec.status != "in_progress" {
                        return Ok(Err((
                            "not_in_progress",
                            "Cannot unmatch: reconciliation is no longer in progress".into(),
                        )));
                    }

                    let live_matches = fetch_statement_line_matches(
                        workspace_id,
                        payload.reconciliation_id,
                        payload.statement_line_id,
                    )
                    .await?;
                    if live_matches.is_empty() {
                        return Ok(Err((
                            "already_unmatched",
                            "Cannot unmatch: statement line is already unmatched".into(),
                        )));
                    }

                    let live_snapshot = compute_matches_snapshot_hash(
                        payload.reconciliation_id,
                        payload.statement_line_id,
                        &live_matches,
                    )?;
                    if live_snapshot != payload.snapshot_hash {
                        return Ok(Err((
                            "modified",
                            "Cannot unmatch via assistant: reconciliation matches were modified after preview".into(),
                        )));
                    }

                    let (currency, diff_before, diff_after) = compute_posted_unmatch_differences(
                        workspace_id,
                        &rec,
                        &ws_fresh.functional_currency,
                        payload.statement_line_id,
                    )
                    .await?;
                    let live_diff_before = format_money(&diff_before);
                    let diff_after_str = format_money(&diff_after);
                    let mut live_payload = payload.clone();
                    live_payload.difference_before = live_diff_before.clone();
                    live_payload.difference_after = diff_after_str.clone();
                    let recomputed =
                        compute_unmatch_binding_hash(workspace_id, actor_id, &member, &rec, &live_payload)?;
                    if recomputed != pending.binding_hash {
                        return Ok(Err((
                            "stale",
                            "Unmatch preview is stale; request a fresh preview".into(),
                        )));
                    }

                    Box::pin(ReconciliationService::unmatch_statement_line(
                        workspace_id,
                        actor_id,
                        payload.reconciliation_id,
                        payload.statement_line_id,
                    ))
                    .await?;

                    let receipt_id = str::uuid();
                    let operation = UNMATCH_OP;
                    let status = "unmatched";
                    let rec_id = payload.reconciliation_id;
                    let stmt_id = payload.statement_line_id;
                    let journal_line_ids_json = serde_json::to_value(&payload.journal_line_ids)?;
                    let match_ids_json = serde_json::to_value(&payload.match_ids)?;

                    db::query!(
                        "INSERT INTO assistant_reconciliation_receipts
                         (receipt_id, review_id, workspace_id, actor_id, operation, nonce_hash, binding_hash,
                          reconciliation_id, statement_line_id, journal_line_ids, match_ids, status,
                          snapshot_hash, reconciliation_difference_before, reconciliation_difference_after)
                         VALUES (
                          {receipt_id}, {review_id}, {workspace_id}, {actor_id}, {operation}, {nonce_hash}, {recomputed},
                          {rec_id}, {stmt_id}, {journal_line_ids_json}, {match_ids_json}, {status},
                          {live_snapshot}, {live_diff_before}, {diff_after_str}
                         )"
                    )
                    .insert()
                    .await?;

                    Ok(Ok(ReconciliationMatchReceiptDto {
                        kind: "reconciliation_match_receipt",
                        operation: operation.to_string(),
                        status: status.to_string(),
                        receipt_id,
                        review_id,
                        reconciliation_id: rec_id,
                        statement_line_id: stmt_id,
                        journal_line_ids: payload.journal_line_ids,
                        match_ids: payload.match_ids,
                        currency,
                        difference_before: live_diff_before,
                        difference_after: diff_after_str,
                        replayed: false,
                        can_unmatch: false,
                        href: format!("/w/{slug_for_tx}/reconciliations/{rec_id}"),
                    }))
                })
                .await;

            match tx_result {
                Ok(Ok(dto)) => {
                    audit_write(
                        workspace_id,
                        actor_id,
                        dto.review_id,
                        UNMATCH_OP,
                        "invoked",
                        json!({
                            "receipt_id": dto.receipt_id,
                            "reconciliation_id": dto.reconciliation_id,
                            "statement_line_id": dto.statement_line_id,
                            "match_ids": dto.match_ids,
                        }),
                    )
                    .await?;
                    Ok(Ok(dto))
                }
                Ok(Err((outcome, msg))) => {
                    audit_write(
                        workspace_id,
                        actor_id,
                        pending.review_id,
                        UNMATCH_OP,
                        outcome,
                        json!({ "review_id": pending.review_id }),
                    )
                    .await?;
                    Ok(Err(msg))
                }
                Err(err) => {
                    audit_write(
                        workspace_id,
                        actor_id,
                        pending.review_id,
                        UNMATCH_OP,
                        "failed",
                        json!({ "review_id": pending.review_id }),
                    )
                    .await?;
                    Err(err)
                }
            }
        })
        .await?;

    let receipt = match outcome {
        Ok(dto) => dto,
        Err(msg) => laravel::abort!(409, msg),
    };

    assert_no_sensitive_keys(&serde_json::to_value(&receipt)?)?;
    Ok(receipt)
}
