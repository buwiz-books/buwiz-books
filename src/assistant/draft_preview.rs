use std::collections::HashMap;

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::assistant::codemode_query::assert_no_sensitive_keys;
use crate::models::{Workspace, WorkspaceRole};
use crate::tenancy::with_workspace_context;

pub const CREATE_DRAFT_OP: &str = "journals.create_draft";
pub const MAX_PREVIEW_LINES: usize = 50;
pub const MAX_DESCRIPTION_LEN: usize = 240;
pub const MAX_MEMO_LEN: usize = 240;
const MONEY_SCALE: i64 = 8;
const MAX_STORABLE_WHOLE: i64 = 1_000_000_000_000;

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
}

#[derive(db::FromRow)]
struct AccountPreviewRow {
    id: Uuid,
    account_number: String,
    name: String,
    account_type: String,
    is_active: bool,
}

fn decimal_string(d: &Decimal) -> String {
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

/// Validates and constructs a zero-write preview for `journals.create_draft`.
/// Performs read-only workspace account checks only and never inserts or mutates rows.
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

    let unique_account_ids: Vec<Uuid> = {
        let mut ids = Vec::new();
        for l in &input.lines {
            if !ids.contains(&l.account_id) {
                ids.push(l.account_id);
            }
        }
        ids
    };

    let workspace_id = workspace.id;
    let accounts: HashMap<Uuid, AccountPreviewRow> =
        with_workspace_context(workspace_id, Some(actor_id), role, async move |_| {
            let mut map = HashMap::new();
            for acct_id in unique_account_ids {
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
        })
        .await?;

    let mut preview_lines = Vec::with_capacity(input.lines.len());
    for line in &input.lines {
        let acct = accounts
            .get(&line.account_id)
            .ok_or_else(|| laravel::Error::msg("Missing resolved account"))?;
        preview_lines.push(DraftJournalPreviewLineDto {
            account_id: acct.id,
            account_number: acct.account_number.clone(),
            account_name: acct.name.clone(),
            account_type: acct.account_type.clone(),
            debit: decimal_string(&line.debit),
            credit: decimal_string(&line.credit),
            memo: line
                .memo
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map(str::to_string),
            href: format!("/w/{}/transactions?account_id={}", workspace.slug, acct.id),
        });
    }

    let canonical = json!({
        "operation": CREATE_DRAFT_OP,
        "workspace_id": workspace.id,
        "actor_id": actor_id,
        "role": role.as_str(),
        "entry_date": input.entry_date,
        "description": description,
        "currency": workspace.functional_currency,
        "lines": preview_lines.iter().map(|l| json!({
            "account_id": l.account_id,
            "debit": l.debit,
            "credit": l.credit,
            "memo": l.memo,
        })).collect::<Vec<_>>(),
    });
    let binding_hash = hex::encode(Sha256::digest(serde_json::to_vec(&canonical)?));

    let dto = DraftJournalPreviewDto {
        kind: "draft_journal_preview",
        operation: CREATE_DRAFT_OP,
        mode: "preview_only",
        writes_enabled: false,
        execution_status: "disabled_pending_write_authorization",
        posted_impact: "0.00",
        currency: workspace.functional_currency.clone(),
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
    };

    assert_no_sensitive_keys(&serde_json::to_value(&dto)?)?;
    Ok(dto)
}
