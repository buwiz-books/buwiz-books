use std::collections::HashMap;
use std::time::Duration;

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::accounting::journal::{CreateJournalInput, JournalLineInput, JournalService, TransactionKind};
use crate::assistant::codemode_query::assert_no_sensitive_keys;
use crate::config::services::Assistant;
use crate::models::{JournalHeader, JournalLine, Workspace, WorkspaceMember, WorkspaceRole};
use crate::tenancy::with_workspace_context;

pub const CREATE_DRAFT_OP: &str = "journals.create_draft";
pub const DISCARD_DRAFT_OP: &str = "journals.discard_draft";
pub const MAX_PREVIEW_LINES: usize = 50;
pub const MAX_DESCRIPTION_LEN: usize = 240;
pub const MAX_MEMO_LEN: usize = 240;
const REVIEW_TTL: Duration = Duration::from_secs(300);
const MONEY_SCALE: i64 = 8;
const MAX_STORABLE_WHOLE: i64 = 1_000_000_000_000;

pub fn assistant_draft_writes_enabled() -> bool {
    laravel::config().section::<Assistant>().draft_writes_enabled
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DraftJournalPreviewLineInput {
    pub account_id: Uuid,
    pub debit: Decimal,
    pub credit: Decimal,
    #[serde(default)]
    pub memo: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DraftJournalPreviewRequest {
    pub entry_date: Date,
    pub description: String,
    pub lines: Vec<DraftJournalPreviewLineInput>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApproveDraftWriteRequest {
    pub nonce: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct DraftJournalPreviewLineDto {
    pub account_id: Uuid,
    pub account_number: String,
    pub account_name: String,
    pub account_type: String,
    pub debit: String,
    pub credit: String,
    pub memo: Option<String>,
    pub href: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct DraftReversibilityDto {
    pub kind: &'static str,
    pub requires_fresh_approval: bool,
    pub summary: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct DraftWriteReviewDto {
    pub review_id: Uuid,
    pub nonce: String,
    pub expires_at: Timestamp,
}

#[derive(Clone, Debug, Serialize)]
pub struct DraftJournalPreviewDto {
    pub kind: &'static str,
    pub operation: &'static str,
    pub mode: &'static str,
    pub writes_enabled: bool,
    pub execution_status: &'static str,
    pub posted_impact: &'static str,
    pub currency: String,
    pub entry_date: Date,
    pub description: String,
    pub balanced: bool,
    pub total_debit: String,
    pub total_credit: String,
    pub lines: Vec<DraftJournalPreviewLineDto>,
    pub reversibility: DraftReversibilityDto,
    pub binding_hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<DraftWriteReviewDto>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DraftJournalReceiptDto {
    pub kind: &'static str,
    pub operation: String,
    pub status: String,
    pub receipt_id: Uuid,
    pub review_id: Uuid,
    pub journal_id: Uuid,
    pub entry_number: String,
    pub posted_impact: String,
    pub currency: String,
    pub replayed: bool,
    pub can_discard: bool,
    pub href: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct DraftJournalDiscardPreviewDto {
    pub kind: &'static str,
    pub operation: &'static str,
    pub writes_enabled: bool,
    pub execution_status: &'static str,
    pub receipt_id: Uuid,
    pub journal_id: Uuid,
    pub entry_number: String,
    pub entry_date: Date,
    pub description: String,
    pub posted_impact: &'static str,
    pub currency: String,
    pub binding_hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<DraftWriteReviewDto>,
}

#[derive(db::FromRow)]
struct AccountPreviewRow {
    id: Uuid,
    account_number: String,
    name: String,
    account_type: String,
    is_active: bool,
}

#[derive(db::FromRow)]
struct PendingWriteReviewRow {
    review_id: Uuid,
    operation: String,
    target_journal_id: Option<Uuid>,
    binding_hash: String,
    payload: Value,
    expires_at: Timestamp,
}

#[derive(db::FromRow)]
struct WriteReceiptRow {
    receipt_id: Uuid,
    review_id: Uuid,
    operation: String,
    journal_id: Uuid,
    entry_number: String,
    status: String,
    posted_impact: String,
    snapshot_hash: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct StoredDraftLinePayload {
    account_id: Uuid,
    debit: String,
    credit: String,
    memo: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct StoredCreateDraftPayload {
    entry_date: Date,
    description: String,
    currency: String,
    lines: Vec<StoredDraftLinePayload>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct StoredDiscardDraftPayload {
    receipt_id: Uuid,
    journal_id: Uuid,
    entry_number: String,
    snapshot_hash: String,
}

pub(crate) fn decimal_string(d: &Decimal) -> String {
    let raw = d.to_string();
    if let Some((whole, frac)) = raw.split_once('.') {
        let trimmed = frac.trim_end_matches('0');
        if trimmed.len() <= 2 {
            format!("{whole}.{:0<2}", trimmed)
        } else {
            format!("{whole}.{trimmed}")
        }
    } else {
        format!("{raw}.00")
    }
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub(crate) async fn fetch_member_for_share(
    workspace_id: Uuid,
    actor_id: i64,
) -> laravel::Result<Option<WorkspaceMember>> {
    db::query!(
        "SELECT * FROM workspace_members
         WHERE workspace_id = {workspace_id} AND user_id = {actor_id}
         FOR SHARE"
    )
    .select_one_as()
    .await
}

pub(crate) async fn fetch_workspace_fresh(workspace_id: Uuid) -> laravel::Result<Workspace> {
    let ws: Option<Workspace> = db::query!("SELECT * FROM workspaces WHERE id = {workspace_id}")
        .select_one_as()
        .await?;
    ws.ok_or_else(|| laravel::Error::msg("Workspace not found"))
}

pub(crate) async fn audit_write(
    workspace_id: Uuid,
    actor_id: i64,
    entity_id: Uuid,
    operation: &str,
    outcome: &str,
    extra: Value,
) -> laravel::Result<()> {
    let id = str::uuid();
    let meta = json!({
        "operation": operation,
        "outcome": outcome,
        "details": extra,
    });
    db::query!(
        "INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type, entity_id, metadata)
         VALUES ({id}, {workspace_id}, {actor_id}, 'assistant.write', 'assistant_action', {entity_id}, {meta})"
    )
    .insert()
    .await?;
    Ok(())
}

fn compute_create_binding_hash(
    workspace: &Workspace,
    actor_id: i64,
    member: &WorkspaceMember,
    payload: &StoredCreateDraftPayload,
) -> laravel::Result<String> {
    let canonical = json!({
        "operation": CREATE_DRAFT_OP,
        "workspace_id": workspace.id,
        "actor_id": actor_id,
        "member_id": member.id,
        "role": member.role,
        "member_updated_at": member.updated_at,
        "books_closed_through": workspace.books_closed_through,
        "entry_date": payload.entry_date,
        "description": payload.description,
        "currency": workspace.functional_currency,
        "payload_currency": payload.currency,
        "posted_impact": "0.00",
        "lines": payload.lines,
    });
    Ok(sha256_hex(&serde_json::to_vec(&canonical)?))
}

fn compute_discard_binding_hash(
    workspace: &Workspace,
    actor_id: i64,
    member: &WorkspaceMember,
    payload: &StoredDiscardDraftPayload,
) -> laravel::Result<String> {
    let canonical = json!({
        "operation": DISCARD_DRAFT_OP,
        "workspace_id": workspace.id,
        "actor_id": actor_id,
        "member_id": member.id,
        "role": member.role,
        "member_updated_at": member.updated_at,
        "books_closed_through": workspace.books_closed_through,
        "receipt_id": payload.receipt_id,
        "journal_id": payload.journal_id,
        "entry_number": payload.entry_number,
        "snapshot_hash": payload.snapshot_hash,
    });
    Ok(sha256_hex(&serde_json::to_vec(&canonical)?))
}

fn compute_journal_snapshot_hash(header: &JournalHeader, lines: &[JournalLine]) -> laravel::Result<String> {
    let mut sorted: Vec<&JournalLine> = lines.iter().collect();
    sorted.sort_by_key(|l| (l.line_number, l.id));
    let canonical = json!({
        "id": header.id,
        "entry_number": header.entry_number,
        "entry_date": header.entry_date,
        "transaction_type": header.transaction_type,
        "status": header.status,
        "description": header.description,
        "reference": header.reference,
        "currency_code": header.currency_code,
        "party_id": header.party_id,
        "updated_at": header.updated_at,
        "lines": sorted.into_iter().map(|l| json!({
            "id": l.id,
            "line_number": l.line_number,
            "account_id": l.account_id,
            "description": l.description,
            "debit": decimal_string(&l.debit),
            "credit": decimal_string(&l.credit),
            "currency_code": l.currency_code,
            "exchange_rate": decimal_string(&l.exchange_rate),
            "foreign_debit": decimal_string(&l.foreign_debit),
            "foreign_credit": decimal_string(&l.foreign_credit),
            "party_id": l.party_id,
            "tax_code_id": l.tax_code_id,
            "dimension_id": l.dimension_id,
            "updated_at": l.updated_at,
        })).collect::<Vec<_>>(),
    });
    Ok(sha256_hex(&serde_json::to_vec(&canonical)?))
}

async fn validate_accounts_in_context(
    workspace_id: Uuid,
    account_ids: &[Uuid],
) -> laravel::Result<HashMap<Uuid, AccountPreviewRow>> {
    let mut unique = Vec::new();
    for id in account_ids {
        if !unique.contains(id) {
            unique.push(*id);
        }
    }
    let mut map = HashMap::new();
    for acct_id in unique {
        let row: Option<AccountPreviewRow> = db::query!(
            "SELECT id, account_number, name, account_type, is_active
             FROM accounts
             WHERE id = {acct_id} AND workspace_id = {workspace_id}"
        )
        .select_one_as()
        .await?;
        let Some(row) = row else {
            laravel::abort!(422, format!("Account {acct_id} does not belong to this workspace"));
        };
        if !row.is_active {
            laravel::abort!(422, format!("Account {} is inactive", row.account_number));
        }
        map.insert(row.id, row);
    }
    Ok(map)
}

/// Validates and constructs a preview for `journals.create_draft`.
/// When `BOOKS_ASSISTANT_DRAFT_WRITES=false` (default), performs zero database writes.
/// When `BOOKS_ASSISTANT_DRAFT_WRITES=true`, persists a single-use approval review bound to
/// the exact previewed payload, membership snapshot, and period-close state.
pub async fn preview_draft_journal(
    workspace: &Workspace,
    actor_id: i64,
    role: WorkspaceRole,
    input: &DraftJournalPreviewRequest,
) -> laravel::Result<DraftJournalPreviewDto> {
    if !role.can_draft_journals() {
        laravel::abort!(403, "Role is not permitted to preview draft journals");
    }

    let description = input.description.trim();
    if description.is_empty() || description.chars().count() > MAX_DESCRIPTION_LEN {
        laravel::abort!(422, "Description must be between 1 and 240 characters");
    }

    if input.lines.len() < 2 || input.lines.len() > MAX_PREVIEW_LINES {
        laravel::abort!(422, "Draft journal preview requires between 2 and 50 lines");
    }

    if let Some(closed_through) = workspace.books_closed_through
        && input.entry_date <= closed_through
    {
        laravel::abort!(
            422,
            format!(
                "Period locked: entry date {} is on or before books_closed_through ({})",
                input.entry_date, closed_through
            )
        );
    }

    let zero = Decimal::from(0_i64);
    let max_storable = Decimal::from(MAX_STORABLE_WHOLE);
    let mut total_debit = zero.clone();
    let mut total_credit = zero.clone();

    for line in &input.lines {
        if line.debit < zero || line.credit < zero {
            laravel::abort!(422, "Debit and credit amounts must be non-negative");
        }
        let rounded_debit = line.debit.round(MONEY_SCALE);
        let rounded_credit = line.credit.round(MONEY_SCALE);
        if line.debit != rounded_debit || line.credit != rounded_credit {
            laravel::abort!(422, "Amounts must have at most 8 decimal places");
        }
        if rounded_debit >= max_storable || rounded_credit >= max_storable {
            laravel::abort!(422, "Amount exceeds storable ledger range");
        }
        let has_debit = rounded_debit > zero;
        let has_credit = rounded_credit > zero;
        if has_debit == has_credit {
            laravel::abort!(422, "Each journal line must have strictly one positive debit or credit");
        }
        if let Some(memo) = &line.memo
            && memo.trim().chars().count() > MAX_MEMO_LEN
        {
            laravel::abort!(422, "Line memo must be at most 240 characters");
        }
        total_debit += rounded_debit;
        total_credit += rounded_credit;
        if total_debit >= max_storable || total_credit >= max_storable {
            laravel::abort!(422, "Total amount exceeds storable ledger range");
        }
    }

    if total_debit != total_credit {
        laravel::abort!(
            422,
            format!(
                "Draft journal is unbalanced: total debits ({}) != total credits ({})",
                decimal_string(&total_debit),
                decimal_string(&total_credit)
            )
        );
    }

    let account_ids: Vec<Uuid> = input.lines.iter().map(|l| l.account_id).collect();
    let writes_enabled = assistant_draft_writes_enabled();
    let workspace_id = workspace.id;
    let workspace_slug = workspace.slug.clone();
    let entry_date = input.entry_date;
    let description_owned = description.to_string();
    let input_lines = input.lines.clone();

    let (preview_lines, binding_hash, currency, review) =
        with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
            let member = fetch_member_for_share(workspace_id, actor_id)
                .await?
                .ok_or_else(|| laravel::Error::msg("Workspace membership not found"))?;
            if member.role != role.as_str() {
                laravel::abort!(403, "Workspace role changed; reload and retry");
            }
            let ws_fresh = fetch_workspace_fresh(workspace_id).await?;
            if let Some(closed_through) = ws_fresh.books_closed_through
                && entry_date <= closed_through
            {
                laravel::abort!(
                    422,
                    format!(
                        "Period locked: entry date {} is on or before books_closed_through ({})",
                        entry_date, closed_through
                    )
                );
            }

            let accounts = validate_accounts_in_context(workspace_id, &account_ids).await?;
            let mut preview_lines = Vec::with_capacity(input_lines.len());
            let mut stored_lines = Vec::with_capacity(input_lines.len());
            for line in &input_lines {
                let acct = accounts
                    .get(&line.account_id)
                    .ok_or_else(|| laravel::Error::msg("Missing resolved account"))?;
                let memo = line
                    .memo
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .map(str::to_string);
                let debit_str = decimal_string(&line.debit);
                let credit_str = decimal_string(&line.credit);
                stored_lines.push(StoredDraftLinePayload {
                    account_id: acct.id,
                    debit: debit_str.clone(),
                    credit: credit_str.clone(),
                    memo: memo.clone(),
                });
                preview_lines.push(DraftJournalPreviewLineDto {
                    account_id: acct.id,
                    account_number: acct.account_number.clone(),
                    account_name: acct.name.clone(),
                    account_type: acct.account_type.clone(),
                    debit: debit_str,
                    credit: credit_str,
                    memo,
                    href: format!("/w/{}/transactions?account_id={}", workspace_slug, acct.id),
                });
            }

            let stored_payload = StoredCreateDraftPayload {
                entry_date,
                description: description_owned,
                currency: ws_fresh.functional_currency.clone(),
                lines: stored_lines,
            };
            let binding_hash = compute_create_binding_hash(&ws_fresh, actor_id, &member, &stored_payload)?;

            let review = if writes_enabled {
                let now = laravel::now().timestamp();
                db::query!(
                    "DELETE FROM assistant_write_reviews
                     WHERE workspace_id = {workspace_id} AND actor_id = {actor_id} AND expires_at <= {now}"
                )
                .delete()
                .await?;

                let review_id = str::uuid();
                let nonce = str::random(48);
                let nonce_hash = sha256_hex(nonce.as_bytes());
                let expires_at = now + REVIEW_TTL;
                let payload_json = serde_json::to_value(&stored_payload)?;
                let operation = CREATE_DRAFT_OP;
                db::query!(
                    "INSERT INTO assistant_write_reviews
                     (review_id, workspace_id, actor_id, operation, target_journal_id, nonce_hash, binding_hash, payload, expires_at)
                     VALUES ({review_id}, {workspace_id}, {actor_id}, {operation}, NULL, {nonce_hash}, {binding_hash}, {payload_json}, {expires_at})"
                )
                .insert()
                .await?;
                audit_write(
                    workspace_id,
                    actor_id,
                    review_id,
                    CREATE_DRAFT_OP,
                    "requested",
                    json!({ "review_id": review_id }),
                )
                .await?;
                Some(DraftWriteReviewDto {
                    review_id,
                    nonce,
                    expires_at,
                })
            } else {
                None
            };

            Ok((preview_lines, binding_hash, ws_fresh.functional_currency, review))
        })
        .await?;

    let mut dto = DraftJournalPreviewDto {
        kind: "draft_journal_preview",
        operation: CREATE_DRAFT_OP,
        mode: if writes_enabled {
            "approval_gated_write"
        } else {
            "preview_only"
        },
        writes_enabled,
        execution_status: if writes_enabled {
            "approval_required"
        } else {
            "disabled_pending_write_authorization"
        },
        posted_impact: "0.00",
        currency,
        entry_date: input.entry_date,
        description: description.to_string(),
        balanced: true,
        total_debit: decimal_string(&total_debit),
        total_credit: decimal_string(&total_credit),
        lines: preview_lines,
        reversibility: DraftReversibilityDto {
            kind: "discard_unchanged_draft",
            requires_fresh_approval: true,
            summary: "Draft journals have zero posted impact and can be discarded before posting with fresh approval.",
        },
        binding_hash,
        review: None,
    };

    assert_no_sensitive_keys(&serde_json::to_value(&dto)?)?;
    dto.review = review;
    Ok(dto)
}

/// Executes a previously previewed `journals.create_draft` action after explicit human approval.
/// Enforces:
/// - independent write kill-switch (`BOOKS_ASSISTANT_DRAFT_WRITES=true`); disabling invalidates pending reviews
/// - exact-once execution with lost-response receipt replay for the same `(review_id, nonce)`
/// - live re-check of membership/role, period close, active workspace accounts, migration freeze, and `binding_hash`
/// - never posts (`post_immediately = false`)
pub async fn approve_create_draft(
    workspace: &Workspace,
    actor_id: i64,
    role: WorkspaceRole,
    review_id: Uuid,
    nonce: &str,
) -> laravel::Result<DraftJournalReceiptDto> {
    if !role.can_draft_journals() {
        laravel::abort!(403, "Role is not permitted to create draft journals");
    }

    let workspace_id = workspace.id;
    let workspace_slug = workspace.slug.clone();
    let nonce_hash = sha256_hex(nonce.as_bytes());

    if !assistant_draft_writes_enabled() {
        with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
            let deleted: Option<PendingWriteReviewRow> = db::query!(
                "DELETE FROM assistant_write_reviews
                 WHERE review_id = {review_id} AND workspace_id = {workspace_id} AND actor_id = {actor_id}
                 RETURNING review_id, operation, target_journal_id, binding_hash, payload, expires_at"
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
        .await?;
        laravel::abort!(403, "Assistant draft writes are disabled");
    }

    let outcome: Result<DraftJournalReceiptDto, (u16, String)> =
        with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
            let Some(member) = fetch_member_for_share(workspace_id, actor_id).await? else {
                laravel::abort!(403, "Workspace membership not found");
            };
            if member.role != role.as_str() {
                laravel::abort!(403, "Workspace role changed; request a fresh preview");
            }
            let ws_fresh = fetch_workspace_fresh(workspace_id).await?;

            // Lost-response / double-click idempotency: return existing authorized receipt if already committed.
            let existing: Option<WriteReceiptRow> = db::query!(
                "SELECT receipt_id, review_id, operation, journal_id, entry_number, status, posted_impact, snapshot_hash
                 FROM assistant_write_receipts
                 WHERE workspace_id = {workspace_id}
                   AND actor_id = {actor_id}
                   AND review_id = {review_id}
                   AND operation = 'journals.create_draft'
                   AND nonce_hash = {nonce_hash}"
            )
            .select_one_as()
            .await?;
            if let Some(existing) = existing {
                return Ok(Ok(DraftJournalReceiptDto {
                    kind: "draft_journal_receipt",
                    operation: existing.operation,
                    status: existing.status,
                    receipt_id: existing.receipt_id,
                    review_id: existing.review_id,
                    journal_id: existing.journal_id,
                    entry_number: existing.entry_number,
                    posted_impact: existing.posted_impact,
                    currency: ws_fresh.functional_currency,
                    replayed: true,
                    can_discard: true,
                    href: format!("/w/{}/transactions/{}", workspace_slug, existing.journal_id),
                }));
            }

        // Consume single-use review atomically before attempting domain mutation.
        let pending: Option<PendingWriteReviewRow> = db::query!(
            "DELETE FROM assistant_write_reviews
             WHERE review_id = {review_id}
               AND workspace_id = {workspace_id}
               AND actor_id = {actor_id}
               AND operation = 'journals.create_draft'
               AND nonce_hash = {nonce_hash}
             RETURNING review_id, operation, target_journal_id, binding_hash, payload, expires_at"
        )
        .delete_returning_as()
        .await?;
        let Some(pending) = pending else {
            audit_write(
                workspace_id,
                actor_id,
                review_id,
                CREATE_DRAFT_OP,
                "rejected",
                json!({ "review_id": review_id }),
            )
            .await?;
            laravel::abort!(409, "Approval review is invalid, already used, or belongs to another actor");
        };

        let tx_result: laravel::Result<Result<DraftJournalReceiptDto, (&'static str, u16, String)>> = db::transaction(
            async move |_| {
                if pending.expires_at <= laravel::now().timestamp() {
                    return Ok(Err((
                        "expired",
                        409,
                        "Approval review has expired; request a fresh preview".to_string(),
                    )));
                }

                let payload: StoredCreateDraftPayload = serde_json::from_value(pending.payload)?;
                let recomputed = compute_create_binding_hash(&ws_fresh, actor_id, &member, &payload)?;
                if recomputed != pending.binding_hash {
                    return Ok(Err((
                        "stale",
                        409,
                        "Preview is stale (membership or period state changed); request a fresh preview".to_string(),
                    )));
                }

                if let Some(closed_through) = ws_fresh.books_closed_through
                    && payload.entry_date <= closed_through
                {
                    return Ok(Err((
                        "period_locked",
                        409,
                        format!(
                            "Period locked: entry date {} is on or before books_closed_through ({})",
                            payload.entry_date, closed_through
                        ),
                    )));
                }

                let acct_ids: Vec<Uuid> = payload.lines.iter().map(|l| l.account_id).collect();
                if validate_accounts_in_context(workspace_id, &acct_ids).await.is_err() {
                    return Ok(Err((
                        "stale_account",
                        409,
                        "One or more accounts are inactive or unavailable; request a fresh preview".to_string(),
                    )));
                }

                let mut journal_lines = Vec::with_capacity(payload.lines.len());
                for line in &payload.lines {
                    let debit: Decimal = line
                        .debit
                        .parse()
                        .map_err(|_| laravel::Error::msg("Invalid stored debit"))?;
                    let credit: Decimal = line
                        .credit
                        .parse()
                        .map_err(|_| laravel::Error::msg("Invalid stored credit"))?;
                    journal_lines.push(JournalLineInput {
                        account_id: line.account_id,
                        description: line.memo.clone(),
                        debit,
                        credit,
                        party_id: None,
                        tax_code_id: None,
                        dimension_id: None,
                    });
                }

                let create_input = CreateJournalInput {
                    entry_date: payload.entry_date,
                    transaction_type: TransactionKind::Journal,
                    description: payload.description.clone(),
                    reference: None,
                    currency_code: ws_fresh.functional_currency.clone(),
                    exchange_rate: None,
                    party_id: None,
                    idempotency_key: Some(format!("assistant_draft:{review_id}")),
                    lines: journal_lines,
                };

                let created = JournalService::create_journal(
                    workspace_id,
                    &ws_fresh.functional_currency,
                    actor_id,
                    create_input,
                    false,
                )
                .await?;

                let snapshot_hash = compute_journal_snapshot_hash(&created.header, &created.lines)?;
                let receipt_id = str::uuid();
                let operation = CREATE_DRAFT_OP;
                let status = "created_draft";
                let posted_impact = "0.00";
                let journal_id = created.header.id;
                let entry_number = created.header.entry_number.clone();

                db::query!(
                    "INSERT INTO assistant_write_receipts
                     (receipt_id, review_id, workspace_id, actor_id, operation, nonce_hash, binding_hash, journal_id, entry_number, status, posted_impact, snapshot_hash)
                     VALUES ({receipt_id}, {review_id}, {workspace_id}, {actor_id}, {operation}, {nonce_hash}, {recomputed}, {journal_id}, {entry_number}, {status}, {posted_impact}, {snapshot_hash})"
                )
                .insert()
                .await?;

                Ok(Ok(DraftJournalReceiptDto {
                    kind: "draft_journal_receipt",
                    operation: operation.to_string(),
                    status: status.to_string(),
                    receipt_id,
                    review_id,
                    journal_id,
                    entry_number: created.header.entry_number,
                    posted_impact: posted_impact.to_string(),
                    currency: ws_fresh.functional_currency,
                    replayed: false,
                    can_discard: true,
                    href: format!("/w/{}/transactions/{}", workspace_slug, journal_id),
                }))
            },
        )
        .await;

        match tx_result {
            Ok(Ok(dto)) => {
                audit_write(
                    workspace_id,
                    actor_id,
                    dto.review_id,
                    CREATE_DRAFT_OP,
                    "invoked",
                    json!({
                        "receipt_id": dto.receipt_id,
                        "journal_id": dto.journal_id,
                        "entry_number": dto.entry_number,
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
                    CREATE_DRAFT_OP,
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
                    CREATE_DRAFT_OP,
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

async fn load_journal_for_discard(
    workspace_id: Uuid,
    journal_id: Uuid,
    for_update: bool,
) -> laravel::Result<Option<(JournalHeader, Vec<JournalLine>)>> {
    let header: Option<JournalHeader> = if for_update {
        db::query!(
            "SELECT * FROM journal_headers
             WHERE id = {journal_id} AND workspace_id = {workspace_id}
             FOR UPDATE"
        )
        .select_one_as()
        .await?
    } else {
        db::query!(
            "SELECT * FROM journal_headers
             WHERE id = {journal_id} AND workspace_id = {workspace_id}"
        )
        .select_one_as()
        .await?
    };
    let Some(header) = header else {
        return Ok(None);
    };
    let lines: Vec<JournalLine> = db::query!(
        "SELECT * FROM journal_lines
         WHERE journal_header_id = {journal_id} AND workspace_id = {workspace_id}
         ORDER BY line_number ASC, id ASC"
    )
    .select_as()
    .await?;
    Ok(Some((header, lines)))
}

/// Creates a fresh-approval preview to discard an unchanged draft journal previously created via
/// `journals.create_draft`. Refuses if the draft was posted, edited, period-locked, or already deleted.
pub async fn preview_discard_draft(
    workspace: &Workspace,
    actor_id: i64,
    role: WorkspaceRole,
    receipt_id: Uuid,
) -> laravel::Result<DraftJournalDiscardPreviewDto> {
    if !role.can_draft_journals() {
        laravel::abort!(403, "Role is not permitted to discard draft journals");
    }

    let workspace_id = workspace.id;
    let writes_enabled = assistant_draft_writes_enabled();

    let (mut dto, review_out) = with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
        let Some(member) = fetch_member_for_share(workspace_id, actor_id).await? else {
            laravel::abort!(403, "Workspace membership not found");
        };
        if member.role != role.as_str() {
            laravel::abort!(403, "Workspace role changed; reload and retry");
        }
        let ws_fresh = fetch_workspace_fresh(workspace_id).await?;

        let receipt: Option<WriteReceiptRow> = db::query!(
            "SELECT receipt_id, review_id, operation, journal_id, entry_number, status, posted_impact, snapshot_hash
             FROM assistant_write_receipts
             WHERE receipt_id = {receipt_id}
               AND workspace_id = {workspace_id}
               AND actor_id = {actor_id}
               AND operation = 'journals.create_draft'"
        )
        .select_one_as()
        .await?;
        let Some(receipt) = receipt else {
            laravel::abort!(404, "Draft creation receipt not found");
        };

        let Some((header, lines)) = load_journal_for_discard(workspace_id, receipt.journal_id, false).await? else {
            laravel::abort!(409, "Draft journal was already discarded or deleted");
        };
        if header.status != "draft" {
            laravel::abort!(
                409,
                "Cannot discard: journal is no longer a draft (use a reversing journal for posted entries)"
            );
        }
        if let Some(closed_through) = ws_fresh.books_closed_through
            && header.entry_date <= closed_through
        {
            laravel::abort!(
                409,
                format!(
                    "Cannot discard: entry date {} is on or before books_closed_through ({})",
                    header.entry_date, closed_through
                )
            );
        }

        let live_snapshot_hash = compute_journal_snapshot_hash(&header, &lines)?;
        if live_snapshot_hash != receipt.snapshot_hash {
            laravel::abort!(
                409,
                "Cannot discard via assistant: draft journal was modified after creation"
            );
        }

        let stored_payload = StoredDiscardDraftPayload {
            receipt_id: receipt.receipt_id,
            journal_id: header.id,
            entry_number: header.entry_number.clone(),
            snapshot_hash: live_snapshot_hash,
        };
        let binding_hash = compute_discard_binding_hash(&ws_fresh, actor_id, &member, &stored_payload)?;

        let review = if writes_enabled {
            let now = laravel::now().timestamp();
            let review_id = str::uuid();
            let nonce = str::random(48);
            let nonce_hash = sha256_hex(nonce.as_bytes());
            let expires_at = now + REVIEW_TTL;
            let payload_json = serde_json::to_value(&stored_payload)?;
            let operation = DISCARD_DRAFT_OP;
            let target_journal_id = header.id;
            db::query!(
                "INSERT INTO assistant_write_reviews
                 (review_id, workspace_id, actor_id, operation, target_journal_id, nonce_hash, binding_hash, payload, expires_at)
                 VALUES ({review_id}, {workspace_id}, {actor_id}, {operation}, {target_journal_id}, {nonce_hash}, {binding_hash}, {payload_json}, {expires_at})"
            )
            .insert()
            .await?;
            audit_write(
                workspace_id,
                actor_id,
                review_id,
                DISCARD_DRAFT_OP,
                "requested",
                json!({ "review_id": review_id, "journal_id": header.id }),
            )
            .await?;
            Some(DraftWriteReviewDto {
                review_id,
                nonce,
                expires_at,
            })
        } else {
            None
        };

        Ok((
            DraftJournalDiscardPreviewDto {
                kind: "draft_journal_discard_preview",
                operation: DISCARD_DRAFT_OP,
                writes_enabled,
                execution_status: if writes_enabled {
                    "approval_required"
                } else {
                    "disabled_pending_write_authorization"
                },
                receipt_id: receipt.receipt_id,
                journal_id: header.id,
                entry_number: header.entry_number,
                entry_date: header.entry_date,
                description: header.description,
                posted_impact: "0.00",
                currency: ws_fresh.functional_currency,
                binding_hash,
                review: None,
            },
            review,
        ))
    })
    .await?;

    assert_no_sensitive_keys(&serde_json::to_value(&dto)?)?;
    dto.review = review_out;
    Ok(dto)
}

/// Executes a fresh-approval `journals.discard_draft` action after re-locking and re-verifying
/// that the draft is still unchanged, unposted, and in an open period. Retains an independent
/// durable assistant receipt even though `JournalService::delete_draft` retires its creation replay key.
pub async fn approve_discard_draft(
    workspace: &Workspace,
    actor_id: i64,
    role: WorkspaceRole,
    review_id: Uuid,
    nonce: &str,
) -> laravel::Result<DraftJournalReceiptDto> {
    if !role.can_draft_journals() {
        laravel::abort!(403, "Role is not permitted to discard draft journals");
    }

    let workspace_id = workspace.id;
    let workspace_slug = workspace.slug.clone();
    let nonce_hash = sha256_hex(nonce.as_bytes());

    if !assistant_draft_writes_enabled() {
        with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
            let deleted: Option<PendingWriteReviewRow> = db::query!(
                "DELETE FROM assistant_write_reviews
                 WHERE review_id = {review_id} AND workspace_id = {workspace_id} AND actor_id = {actor_id}
                 RETURNING review_id, operation, target_journal_id, binding_hash, payload, expires_at"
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
        .await?;
        laravel::abort!(403, "Assistant draft writes are disabled");
    }

    let outcome: Result<DraftJournalReceiptDto, String> =
        with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
            let Some(member) = fetch_member_for_share(workspace_id, actor_id).await? else {
                laravel::abort!(403, "Workspace membership not found");
            };
            if member.role != role.as_str() {
                laravel::abort!(403, "Workspace role changed; request a fresh discard preview");
            }
            let ws_fresh = fetch_workspace_fresh(workspace_id).await?;

            let existing: Option<WriteReceiptRow> = db::query!(
                "SELECT receipt_id, review_id, operation, journal_id, entry_number, status, posted_impact, snapshot_hash
                 FROM assistant_write_receipts
                 WHERE workspace_id = {workspace_id}
                   AND actor_id = {actor_id}
                   AND review_id = {review_id}
                   AND operation = 'journals.discard_draft'
                   AND nonce_hash = {nonce_hash}"
            )
            .select_one_as()
            .await?;
            if let Some(existing) = existing {
                return Ok(Ok(DraftJournalReceiptDto {
                    kind: "draft_journal_receipt",
                    operation: existing.operation,
                    status: existing.status,
                    receipt_id: existing.receipt_id,
                    review_id: existing.review_id,
                    journal_id: existing.journal_id,
                    entry_number: existing.entry_number,
                    posted_impact: existing.posted_impact,
                    currency: ws_fresh.functional_currency,
                    replayed: true,
                    can_discard: false,
                    href: format!("/w/{}/transactions", workspace_slug),
                }));
            }

        let pending: Option<PendingWriteReviewRow> = db::query!(
            "DELETE FROM assistant_write_reviews
             WHERE review_id = {review_id}
               AND workspace_id = {workspace_id}
               AND actor_id = {actor_id}
               AND operation = 'journals.discard_draft'
               AND nonce_hash = {nonce_hash}
             RETURNING review_id, operation, target_journal_id, binding_hash, payload, expires_at"
        )
        .delete_returning_as()
        .await?;
        let Some(pending) = pending else {
            audit_write(
                workspace_id,
                actor_id,
                review_id,
                DISCARD_DRAFT_OP,
                "rejected",
                json!({ "review_id": review_id }),
            )
            .await?;
            laravel::abort!(409, "Discard review is invalid, already used, or belongs to another actor");
        };

        let tx_result: laravel::Result<Result<DraftJournalReceiptDto, (&'static str, String)>> = db::transaction(
            async move |_| {
                if pending.expires_at <= laravel::now().timestamp() {
                    return Ok(Err((
                        "expired",
                        "Discard review has expired; request a fresh discard preview".to_string(),
                    )));
                }

                let payload: StoredDiscardDraftPayload = serde_json::from_value(pending.payload)?;
                if pending.target_journal_id != Some(payload.journal_id) {
                    return Ok(Err(("stale", "Discard target mismatch".to_string())));
                }
                let recomputed = compute_discard_binding_hash(&ws_fresh, actor_id, &member, &payload)?;
                if recomputed != pending.binding_hash {
                    return Ok(Err((
                        "stale",
                        "Discard preview is stale (membership or period state changed)".to_string(),
                    )));
                }

                let Some((header, lines)) = load_journal_for_discard(workspace_id, payload.journal_id, true).await?
                else {
                    return Ok(Err(("missing", "Draft journal was already discarded or deleted".to_string())));
                };
                if header.status != "draft" {
                    return Ok(Err((
                        "not_draft",
                        "Cannot discard: journal is no longer a draft".to_string(),
                    )));
                }
                if let Some(closed_through) = ws_fresh.books_closed_through
                    && header.entry_date <= closed_through
                {
                    return Ok(Err((
                        "period_locked",
                        format!(
                            "Cannot discard: entry date {} is on or before books_closed_through ({})",
                            header.entry_date, closed_through
                        ),
                    )));
                }

                let live_snapshot_hash = compute_journal_snapshot_hash(&header, &lines)?;
                if live_snapshot_hash != payload.snapshot_hash {
                    return Ok(Err((
                        "modified",
                        "Cannot discard via assistant: draft journal was modified after preview".to_string(),
                    )));
                }

                JournalService::delete_draft(workspace_id, actor_id, header.id).await?;

                let receipt_id = str::uuid();
                let operation = DISCARD_DRAFT_OP;
                let status = "discarded_draft";
                let posted_impact = "0.00";
                let journal_id = header.id;
                let entry_number = header.entry_number.clone();

                db::query!(
                    "INSERT INTO assistant_write_receipts
                     (receipt_id, review_id, workspace_id, actor_id, operation, nonce_hash, binding_hash, journal_id, entry_number, status, posted_impact, snapshot_hash)
                     VALUES ({receipt_id}, {review_id}, {workspace_id}, {actor_id}, {operation}, {nonce_hash}, {recomputed}, {journal_id}, {entry_number}, {status}, {posted_impact}, {live_snapshot_hash})"
                )
                .insert()
                .await?;

                Ok(Ok(DraftJournalReceiptDto {
                    kind: "draft_journal_receipt",
                    operation: operation.to_string(),
                    status: status.to_string(),
                    receipt_id,
                    review_id,
                    journal_id,
                    entry_number: header.entry_number,
                    posted_impact: posted_impact.to_string(),
                    currency: ws_fresh.functional_currency,
                    replayed: false,
                    can_discard: false,
                    href: format!("/w/{}/transactions", workspace_slug),
                }))
            },
        )
        .await;

        match tx_result {
            Ok(Ok(dto)) => {
                audit_write(
                    workspace_id,
                    actor_id,
                    dto.review_id,
                    DISCARD_DRAFT_OP,
                    "invoked",
                    json!({
                        "receipt_id": dto.receipt_id,
                        "journal_id": dto.journal_id,
                        "entry_number": dto.entry_number,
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
                    DISCARD_DRAFT_OP,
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
                    DISCARD_DRAFT_OP,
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
